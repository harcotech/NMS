//! Notifikasi alert ke WhatsApp lewat server WAHA (https://waha.devlike.pro).
//!
//! Sumbernya tabel `alerts`, jadi alert tetap terkirim setelah worker atau WAHA sempat mati.
//! Pengiriman bersifat minimal sekali: bila jawaban WAHA hilang di jalan, pesan bisa terkirim dobel.

use std::time::Duration;

use nms_shared::AppError;
use nms_shared::config::WahaConfig;
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::redirect::Policy;
use secrecy::ExposeSecret;
use serde_json::json;
use sqlx::PgPool;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

/// Alert yang muncul dalam selang ini digabung menjadi satu pesan.
const INTERVAL: Duration = Duration::from_secs(10);
const MAX_BACKOFF: Duration = Duration::from_secs(300);
/// Batas isi satu pesan; sisanya menyusul di pesan berikutnya.
const MAX_LINES: i64 = 30;

#[derive(sqlx::FromRow)]
struct Item {
    alert_id: Uuid,
    kind: String,
    severity: String,
    message: String,
    minutes: Option<i64>,
}

pub struct Notifier {
    http: reqwest::Client,
    endpoint: reqwest::Url,
    config: WahaConfig,
}

impl Notifier {
    pub fn new(config: WahaConfig) -> Result<Self, AppError> {
        let invalid = |name, reason: &str| AppError::Config {
            name,
            reason: reason.into(),
        };
        let base = config.url.trim_end_matches('/');
        let endpoint = reqwest::Url::parse(&format!("{base}/api/sendText"))
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .ok_or_else(|| invalid("WAHA_URL", "harus berupa http://... atau https://..."))?;
        let mut headers = HeaderMap::new();
        if let Some(key) = &config.api_key {
            let mut value = HeaderValue::from_str(key.expose_secret())
                .map_err(|_| invalid("WAHA_API_KEY", "memuat karakter yang tidak sah"))?;
            value.set_sensitive(true);
            headers.insert("X-Api-Key", value);
        }
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(20))
            // Pengalihan bisa membawa API key ke server lain.
            .redirect(Policy::none())
            .build()
            .map_err(|_| invalid("WAHA_URL", "klien HTTP gagal dibuat"))?;
        Ok(Self {
            http,
            endpoint,
            config,
        })
    }

    /// Kirim pesan uji ke semua tujuan.
    pub async fn test(&self) -> Result<(), String> {
        for chat in &self.config.chat_ids {
            self.send(chat, "Uji notifikasi NMS berhasil.")
                .await
                .map_err(|e| format!("{chat}: {e}"))?;
        }
        Ok(())
    }

    async fn send(&self, chat: &str, text: &str) -> Result<(), String> {
        let body = json!({"session": self.config.session, "chatId": chat, "text": text});
        let response = self
            .http
            .post(self.endpoint.clone())
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("WAHA tidak bisa dihubungi: {}", causes(&e.without_url())))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let detail: String = response
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect();
        Err(format!("WAHA menjawab {status}: {detail}"))
    }

    /// Kirim semua yang belum terkirim ke satu tujuan, sebagai satu pesan.
    pub async fn deliver(&self, db: &PgPool, chat: &str) -> Result<usize, String> {
        let items = self.pending(db, chat).await.map_err(|e| e.to_string())?;
        if items.is_empty() {
            return Ok(0);
        }
        self.send(chat, &compose(&items)).await?;
        let (ids, kinds): (Vec<_>, Vec<_>) =
            items.iter().map(|i| (i.alert_id, i.kind.clone())).unzip();
        // Alert bisa terhapus bersama perangkatnya selama pesan dikirim.
        sqlx::query(
            "INSERT INTO alert_notifications (alert_id, chat_id, kind)
             SELECT t.id, $1, t.kind FROM unnest($2::uuid[], $3::text[]) AS t (id, kind)
             WHERE EXISTS (SELECT 1 FROM alerts WHERE id = t.id)
             ON CONFLICT DO NOTHING",
        )
        .bind(chat)
        .bind(ids)
        .bind(kinds)
        .execute(db)
        .await
        .map_err(|e| format!("pesan terkirim tetapi gagal dicatat: {e}"))?;
        Ok(items.len())
    }

    /// Alert yang sudah diakui atau selesai sebelum sempat dikirim tidak perlu dikabarkan lagi.
    async fn pending(&self, db: &PgPool, chat: &str) -> Result<Vec<Item>, sqlx::Error> {
        sqlx::query_as(
            "SELECT alert_id, kind, severity, message, minutes FROM (
                 SELECT a.id AS alert_id, 'raised' AS kind, a.severity, a.message,
                        NULL::bigint AS minutes, a.triggered_at AS at
                 FROM alerts a
                 WHERE a.status = 'open' AND a.severity = ANY($2)
                   AND a.triggered_at > now() - interval '1 day'
                   AND NOT EXISTS (SELECT 1 FROM alert_notifications n
                                   WHERE n.alert_id = a.id AND n.chat_id = $1)
                 UNION ALL
                 SELECT a.id, 'resolved', a.severity, a.message,
                        (extract(epoch FROM a.resolved_at - a.triggered_at) / 60)::bigint,
                        a.resolved_at
                 FROM alerts a JOIN alert_notifications n
                   ON n.alert_id = a.id AND n.chat_id = $1 AND n.kind = 'raised'
                 WHERE a.status = 'resolved' AND a.resolved_at > now() - interval '1 day'
                   AND NOT EXISTS (SELECT 1 FROM alert_notifications d
                                   WHERE d.alert_id = a.id AND d.chat_id = $1
                                     AND d.kind = 'resolved')
             ) items ORDER BY at LIMIT $3",
        )
        .bind(chat)
        .bind(self.config.severities)
        .bind(MAX_LINES)
        .fetch_all(db)
        .await
    }
}

/// Jalan terus sampai dibatalkan. Kegagalan satu tujuan tidak menahan tujuan lain.
pub async fn run(db: PgPool, notifier: Notifier) {
    let mut retry = vec![(Instant::now(), INTERVAL); notifier.config.chat_ids.len()];
    loop {
        for (chat, (due, delay)) in notifier.config.chat_ids.iter().zip(&mut retry) {
            if Instant::now() < *due {
                continue;
            }
            match notifier.deliver(&db, chat).await {
                Ok(count) => {
                    *delay = INTERVAL;
                    if count > 0 {
                        tracing::info!(count, "notifikasi WhatsApp terkirim");
                    }
                }
                Err(error) => {
                    tracing::error!(%error, retry_in = ?*delay, "notifikasi WhatsApp gagal");
                    *due = Instant::now() + *delay;
                    *delay = (*delay * 2).min(MAX_BACKOFF);
                }
            }
        }
        sleep(INTERVAL).await;
    }
}

fn compose(items: &[Item]) -> String {
    let mut text = String::from("*NMS*");
    for item in items {
        let line = match (item.kind.as_str(), item.severity.as_str()) {
            ("resolved", _) => format!(
                "✅ Selesai: {} ({})",
                item.message,
                duration(item.minutes.unwrap_or_default())
            ),
            (_, "critical") => format!("🔴 Kritis: {}", item.message),
            (_, "warning") => format!("🟠 Peringatan: {}", item.message),
            _ => format!("🔵 Info: {}", item.message),
        };
        text.push('\n');
        text.push_str(&line);
    }
    text
}

fn duration(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, 0) => "kurang dari 1 menit".into(),
        (0, m) => format!("{m} menit"),
        (h, m) => format!("{h} jam {m} menit"),
    }
}

/// Pesan `reqwest` paling luar tidak menyebut sebabnya.
fn causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text = format!("{text}: {cause}");
        source = cause.source();
    }
    text
}
