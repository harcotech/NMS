//! Sirine lewat relay di jaringan lokal, dengan API lokal Shelly (`/relay/{n}`, sama di semua generasinya).
//!
//! Relay menghitung waktunya sendiri, jadi sirine tetap berhenti walau VPN, worker, atau server mati di
//! tengah bunyi.

use nms_shared::AppError;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::checks::{Guard, GuardedDns, is_allowed_url};
use crate::gateway::{SendError, build, clip, exchange, join};
use crate::notify::{Dispatcher, backoff};

/// Jeda setelah sirine berhenti. Gangguan yang muncul selama bunyi dan jeda ini dibunyikan sekali sesudahnya.
pub const REST_SECONDS: i32 = 60;
const TEST_SECONDS: i16 = 3;
/// Sekitar 10 menit. Sirine yang terlambat lebih lama dari itu hanya membingungkan.
const MAX_ATTEMPTS: i32 = 15;

/// Klien untuk relay. Alamatnya diperiksa lagi di sini, termasuk yang didapat dari DNS.
#[derive(Clone)]
pub struct Relay {
    http: Client,
    guard: Guard,
}

impl Relay {
    pub fn new(guard: Guard) -> Result<Self, AppError> {
        let http = build(Client::builder().dns_resolver(GuardedDns(guard)).no_proxy())?;
        Ok(Self { http, guard })
    }
}

#[derive(sqlx::FromRow)]
pub struct Siren {
    target: String,
    output: i16,
    seconds: i16,
    /// Sekarang jam tenang.
    quiet: bool,
}

#[derive(sqlx::FromRow)]
struct Ring {
    id: i64,
    attempts: i32,
    is_test: bool,
}

/// Kosong bila kanal ini bukan sirine, atau sudah dihapus atau dimatikan.
pub async fn load(db: &PgPool, zone: &str, channel: Uuid) -> Result<Option<Siren>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.target, s.output, s.seconds,
                coalesce(CASE WHEN s.quiet_from < s.quiet_to
                              THEN clock.t >= s.quiet_from AND clock.t < s.quiet_to
                              ELSE clock.t >= s.quiet_from OR clock.t < s.quiet_to END,
                         false) AS quiet
         FROM notification_sirens s
         JOIN notification_channels c ON c.id = s.channel_id AND c.enabled
         CROSS JOIN (SELECT (now() AT TIME ZONE $2)::time AS t) clock
         WHERE s.channel_id = $1",
    )
    .bind(channel)
    .bind(zone)
    .fetch_optional(db)
    .await
}

impl Siren {
    /// Relay hidup dan bisa diperintah.
    pub async fn health(&self, relay: &Relay) -> Result<(), String> {
        self.request(relay, None)
            .await
            .map_err(SendError::into_message)
    }

    pub async fn test(&self, relay: &Relay) -> Result<(), SendError> {
        self.request(relay, Some(TEST_SECONDS)).await
    }

    /// `seconds`: nyalakan selama itu. `None`: hanya baca keadaannya.
    async fn request(&self, relay: &Relay, seconds: Option<i16>) -> Result<(), SendError> {
        let base = format!("http://{}", self.target);
        let mut url =
            join(&base, &["relay", &self.output.to_string()]).ok_or("alamat relay tidak sah")?;
        if !is_allowed_url(&url, relay.guard) {
            return Err("alamat relay tidak diizinkan".into());
        }
        if let Some(seconds) = seconds {
            url.query_pairs_mut()
                .append_pair("turn", "on")
                .append_pair("timer", &seconds.to_string());
        }
        let (status, body) = exchange("relay", relay.http.get(url), None).await?;
        // Perangkat lain di alamat itu, mis. halaman router, juga bisa menjawab 200.
        let reply: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        match status {
            _ if status.is_success() && reply["ison"].is_boolean() => Ok(()),
            StatusCode::UNAUTHORIZED => {
                Err("relay memakai password; matikan password di pengaturan relay".into())
            }
            _ if status.is_success() || status == StatusCode::NOT_FOUND => {
                Err("bukan relay Shelly, atau nomor keluarannya tidak ada".into())
            }
            _ => Err(SendError::Unavailable(format!(
                "relay menjawab {status}: {}",
                clip(&body)
            ))),
        }
    }
}

impl Dispatcher {
    /// Bunyikan sirine sekali untuk semua gangguan yang menunggu. Mengembalikan jumlahnya.
    pub(crate) async fn ring(&self, channel: Uuid, siren: &Siren) -> Result<usize, String> {
        let database = |e: sqlx::Error| format!("database: {e}");
        let skipped = self.skip(channel, siren.quiet).await.map_err(database)?;
        if skipped > 0 {
            self.changed().await?;
        }
        let rings: Vec<Ring> = sqlx::query_as(
            "SELECT id, attempts, dedup_key LIKE 'test:%' AS is_test FROM notification_outbox
             WHERE channel_id = $1 AND status IN ('pending', 'failed') AND next_retry_at <= now()",
        )
        .bind(channel)
        .fetch_all(&self.db)
        .await
        .map_err(database)?;
        if rings.is_empty() {
            return Ok(0);
        }
        let result = if rings.iter().all(|r| r.is_test) {
            siren.test(&self.relay).await
        } else {
            siren.request(&self.relay, Some(siren.seconds)).await
        };
        let ids: Vec<i64> = rings.iter().map(|r| r.id).collect();
        if let Err(error) = result {
            let attempts = rings.iter().map(|r| r.attempts).max().unwrap_or(0) + 1;
            let error = error.into_message();
            self.fail(&ids, &error, attempts >= MAX_ATTEMPTS, backoff(attempts))
                .await
                .map_err(database)?;
            self.changed().await?;
            return Err(error);
        }
        self.sent(&ids).await?;
        Ok(ids.len())
    }

    /// Yang tidak perlu dibunyikan (lagi). Pesan uji selalu berbunyi.
    async fn skip(&self, channel: Uuid, quiet: bool) -> Result<u64, sqlx::Error> {
        sqlx::query(
            "UPDATE notification_outbox o SET status = 'skipped', last_error = w.reason
             FROM (SELECT m.id, CASE
                       WHEN a.id IS NULL THEN 'alert sudah dihapus'
                       WHEN a.status <> 'open' THEN 'sudah selesai atau diakui sebelum sirine berbunyi'
                       WHEN $2 THEN 'jam tenang'
                       WHEN EXISTS (SELECT FROM notification_outbox p
                                    WHERE p.channel_id = m.channel_id AND p.alert_id = m.alert_id
                                      AND p.status = 'sent')
                           THEN 'sirine sudah berbunyi untuk alert ini'
                   END AS reason
                   FROM notification_outbox m LEFT JOIN alerts a ON a.id = m.alert_id
                   WHERE m.channel_id = $1 AND m.status IN ('pending', 'failed')
                     AND m.next_retry_at <= now() AND m.dedup_key NOT LIKE 'test:%') w
             WHERE o.id = w.id AND w.reason IS NOT NULL",
        )
        .bind(channel)
        .bind(quiet)
        .execute(&self.db)
        .await
        .map(|done| done.rows_affected())
    }

    pub(crate) async fn siren(&self, channel: Uuid) -> Result<Option<Siren>, AppError> {
        Ok(load(&self.db, self.zone.name(), channel).await?)
    }
}
