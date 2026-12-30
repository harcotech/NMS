//! Pengirim `notification_outbox`. Pesan tetap di antrean sampai gateway menerimanya, jadi tidak hilang
//! saat worker atau gateway mati.
//!
//! Pengiriman bersifat minimal sekali: bila jawaban gateway hilang di jalan, pesan bisa terkirim dobel.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use nms_shared::crypto::SecretCipher;
use nms_shared::events::{CHANNEL, Event, publish};
use nms_shared::timezone::AppTimezone;
use nms_shared::{AppError, channels};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use time::OffsetDateTime;
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::{MissedTickBehavior, interval, sleep};
use uuid::Uuid;

use crate::correlate::duration;
use crate::gateway::{self, Provider, SendError};
use crate::rules::INTERFACE_DOWN;
use crate::siren::{REST_SECONDS, Relay};

/// Jaring pengaman. Biasanya pengiriman dipicu langsung oleh event.
const EVERY: Duration = Duration::from_secs(5);
/// Jeda antarpesan di satu grup. Yang masuk selama jeda digabung, jadi pesan pertama tidak pernah menunggu.
const GAP: Duration = Duration::from_secs(3);
const HEALTH_EVERY: Duration = Duration::from_secs(60);
const MAX_BATCH: i64 = 20;
/// Telegram menolak pesan di atas 4096 karakter.
const MAX_CHARS: usize = 3500;
const MAX_BACKOFF: i32 = 60;
/// Dengan jeda paling lama satu menit, kira-kira sehari penuh.
const MAX_ATTEMPTS: i32 = 1440;
/// Setelah sekian kegagalan, pesan juga dikirim lewat kanal cadangan.
const FALLBACK_AFTER: i32 = 2;

#[derive(Clone)]
pub struct Dispatcher {
    pub db: PgPool,
    pub cipher: SecretCipher,
    pub zone: AppTimezone,
    pub http: reqwest::Client,
    pub relay: Relay,
}

#[derive(sqlx::FromRow)]
struct Item {
    channel_id: Uuid,
    alert_id: Uuid,
    rule_type: String,
    severity: String,
    message: String,
    triggered_at: OffsetDateTime,
    resolved_at: Option<OffsetDateTime>,
    /// Interface ini, atau penggantinya yang bernama sama, sekarang up.
    is_up: bool,
}

#[derive(sqlx::FromRow)]
struct Message {
    id: i64,
    text: String,
    attempts: i32,
}

/// Berjalan sampai dibatalkan. Gateway yang lambat atau mati tidak menahan kanal lain.
pub async fn run(dispatcher: Dispatcher) {
    let wake = Arc::new(Notify::new());
    let mut listener = JoinSet::new();
    listener.spawn(listen(dispatcher.db.clone(), Arc::clone(&wake)));
    let mut tick = interval(EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut jobs = JoinSet::new();
    let mut busy: HashMap<tokio::task::Id, Uuid> = HashMap::new();
    loop {
        tokio::select! {
            () = wake.notified() => {}
            _ = tick.tick() => {}
            Some(done) = jobs.join_next_with_id() => {
                let id = match done {
                    Ok((id, ())) => id,
                    Err(error) => {
                        tracing::error!(%error, "pengiriman berhenti tidak wajar");
                        error.id()
                    }
                };
                busy.remove(&id);
            }
        }
        let due = match dispatcher.due().await {
            Ok(due) => due,
            Err(error) => {
                tracing::error!(%error, "antrean notifikasi gagal dibaca");
                continue;
            }
        };
        for channel in due {
            if busy.values().any(|id| *id == channel) {
                continue;
            }
            let dispatcher = dispatcher.clone();
            let job = jobs.spawn(async move {
                match dispatcher.deliver(channel).await {
                    Ok(0) => {}
                    Ok(count) => tracing::info!(%channel, count, "notifikasi terkirim"),
                    Err(error) => tracing::error!(%channel, %error, "notifikasi gagal terkirim"),
                }
                sleep(GAP).await;
            });
            busy.insert(job.id(), channel);
        }
    }
}

async fn listen(db: PgPool, wake: Arc<Notify>) {
    loop {
        if let Err(error) = forward(&db, &wake).await {
            tracing::warn!(%error, "LISTEN terputus; mencoba lagi");
        }
        sleep(Duration::from_secs(1)).await;
    }
}

async fn forward(db: &PgPool, wake: &Notify) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(db).await?;
    listener.listen(CHANNEL).await?;
    loop {
        let message = listener.recv().await?;
        if let Ok(Event::Alerts { .. } | Event::ServiceAlerts { .. } | Event::Notifications) =
            serde_json::from_str(message.payload())
        {
            wake.notify_one();
        }
    }
}

/// Periksa tiap gateway berkala, supaya sesi WhatsApp yang keluar ketahuan sebelum ada gangguan.
pub async fn watch_health(dispatcher: Dispatcher) {
    let mut tick = interval(HEALTH_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let Err(error) = dispatcher.check_health().await {
            tracing::error!(%error, "keadaan gateway gagal diperiksa");
        }
    }
}

impl Dispatcher {
    /// Antrekan alert baru, lalu kembalikan kanal yang punya pesan siap kirim. Kanal yang baru gagal ditunggu
    /// dulu, supaya `UP` tidak mendahului `DOWN`. Sirine yang baru berbunyi juga ditunggu, supaya banyak
    /// gangguan beruntun tidak membuatnya berbunyi terus.
    pub async fn due(&self) -> Result<Vec<Uuid>, AppError> {
        self.collect().await?;
        sqlx::query_scalar(
            "SELECT DISTINCT o.channel_id FROM notification_outbox o
             JOIN notification_channels c ON c.id = o.channel_id AND c.enabled
             WHERE o.status IN ('pending', 'failed') AND o.next_retry_at <= now()
               AND NOT EXISTS (SELECT FROM notification_outbox f
                               WHERE f.channel_id = o.channel_id AND f.status = 'failed'
                                 AND f.next_retry_at > now())
               AND NOT EXISTS (SELECT FROM notification_sirens s
                               JOIN notification_outbox r ON r.channel_id = s.channel_id
                               WHERE s.channel_id = o.channel_id AND r.status = 'sent'
                                 AND r.dedup_key NOT LIKE 'test:%'
                                 AND r.sent_at > now() - make_interval(secs => s.seconds + $1))",
        )
        .bind(REST_SECONDS)
        .fetch_all(&self.db)
        .await
        .map_err(Into::into)
    }

    /// Alert selain jalur dan redaman, yang pesannya sudah ditulis bersama alert-nya. Sumbernya tabel
    /// `alerts`, jadi yang muncul selagi worker mati tetap terambil.
    ///
    /// Alert yang sudah diakui atau selesai sebelum sempat dikirim tidak perlu dikabarkan lagi.
    /// Selama maintenance pesan ditahan; yang masih terbuka dikirim setelahnya.
    async fn collect(&self) -> Result<(), AppError> {
        let items: Vec<Item> = sqlx::query_as(
            "WITH audible AS (
                 SELECT a.*, greatest(d.maintenance_until, l.maintenance_until) AS muted_until,
                        l.id IS NOT NULL AND l.enabled AND l.notify_mode = 'any_side_down'
                            AS on_link
                 FROM alerts a
                 JOIN devices d ON d.id = a.device_id
                 LEFT JOIN network_links l
                   ON a.interface_id IN (l.a_interface_id, l.b_interface_id)
                 WHERE greatest(d.maintenance_until, l.maintenance_until, '-infinity') <= now()
                   AND a.rule_type NOT IN ('link_down', 'link_flapping')
             )
             SELECT c.id AS channel_id, a.id AS alert_id, a.rule_type, a.severity, a.message,
                    a.triggered_at, NULL::timestamptz AS resolved_at, false AS is_up
             FROM audible a CROSS JOIN notification_channels c
             LEFT JOIN notification_sirens s ON s.channel_id = c.id
             WHERE c.enabled AND NOT c.is_fallback AND a.status = 'open'
               AND a.rule_type <> 'optical_power'
               -- Port milik jalur sudah dikabarkan lewat pesan jalurnya.
               AND NOT (a.rule_type = $1 AND a.on_link)
               AND notification_wanted(c.min_severity, s.triggers, a.severity, a.rule_type)
               AND greatest(a.triggered_at, a.muted_until) > now() - interval '1 day'
               -- Memasang atau mengubah sirine tidak membunyikan gangguan yang sudah lama ada.
               AND (s.channel_id IS NULL
                    OR greatest(a.triggered_at, a.muted_until) > c.updated_at)
               AND NOT EXISTS (SELECT FROM notification_outbox o WHERE o.channel_id = c.id
                                 AND o.dedup_key = 'alert:' || a.id || ':raised')
             UNION ALL
             SELECT c.id, a.id, a.rule_type, a.severity, a.message, a.triggered_at, a.resolved_at,
                    EXISTS (SELECT FROM interfaces i JOIN interfaces n ON n.device_id = i.device_id
                              AND (n.id = i.id OR coalesce(n.session_name, n.if_name, n.if_descr)
                                                  = coalesce(i.session_name, i.if_name, i.if_descr))
                            WHERE i.id = a.interface_id AND n.oper_status = 1)
             FROM audible a CROSS JOIN notification_channels c
             WHERE c.enabled AND c.provider <> 'shelly' AND a.status = 'resolved'
               AND greatest(a.resolved_at, a.muted_until) > now() - interval '1 day'
               AND EXISTS (SELECT FROM notification_outbox o
                           WHERE o.channel_id = c.id AND o.alert_id = a.id)
               AND NOT EXISTS (SELECT FROM notification_outbox o WHERE o.channel_id = c.id
                                 AND o.dedup_key = 'alert:' || a.id || ':resolved')
             ORDER BY triggered_at",
        )
        .bind(INTERFACE_DOWN)
        .fetch_all(&self.db)
        .await?;
        for item in items {
            let (kind, text) = self.compose(&item)?;
            // Alert bisa terhapus bersama perangkatnya sejak dibaca.
            sqlx::query(
                "INSERT INTO notification_outbox (channel_id, alert_id, dedup_key, payload_json)
                 SELECT $1, id, 'alert:' || id || ':' || $3, jsonb_build_object('text', $4::text)
                 FROM alerts WHERE id = $2
                 ON CONFLICT (channel_id, dedup_key) DO NOTHING",
            )
            .bind(item.channel_id)
            .bind(item.alert_id)
            .bind(kind)
            .bind(text)
            .execute(&self.db)
            .await?;
        }
        Ok(())
    }

    fn compose(&self, item: &Item) -> Result<(&'static str, String), AppError> {
        // Seperti pesan jalur: `[DOWN]` dan `[UP]`, tanpa "down" di belakang nama.
        let port = (item.rule_type == INTERFACE_DOWN)
            .then(|| item.message.strip_suffix(" down").unwrap_or(&item.message));
        if let Some(resolved) = item.resolved_at {
            let at = self.zone.date_time(resolved)?;
            let lasted = duration(resolved - item.triggered_at);
            // Alert juga selesai saat interface tidak lagi dipantau; itu bukan berarti sudah up.
            if let Some(port) = port.filter(|_| item.is_up) {
                let text = format!("[UP] {port}\nWaktu: {at}\nDurasi Down: {lasted}");
                return Ok(("resolved", text));
            }
            let text = format!("[SELESAI] {}\nWaktu: {at}\nDurasi: {lasted}", item.message);
            return Ok(("resolved", text));
        }
        let label = match item.severity.as_str() {
            "critical" => "KRITIS",
            "warning" => "PERINGATAN",
            _ => "INFO",
        };
        let at = self.zone.date_time(item.triggered_at)?;
        let text = match port {
            Some(port) => format!("[DOWN] {port}\nWaktu: {at}"),
            None => format!("[{label}] {}\nWaktu: {at}", item.message),
        };
        Ok(("raised", text))
    }

    async fn provider(&self, channel: Uuid) -> Result<Option<Box<dyn Provider>>, String> {
        let channel = channels::load(&self.db, &self.cipher, channel)
            .await
            .map_err(|e| e.to_string())?;
        channel.map(|c| gateway::open(&self.http, c)).transpose()
    }

    /// Kirim pesan yang menunggu di satu kanal, digabung menjadi satu. Mengembalikan jumlahnya.
    pub async fn deliver(&self, channel: Uuid) -> Result<usize, String> {
        let database = |e: sqlx::Error| format!("database: {e}");
        if let Some(siren) = self.siren(channel).await.map_err(|e| e.to_string())? {
            return self.ring(channel, &siren).await;
        }
        let mut batch: Vec<Message> = sqlx::query_as(
            "SELECT id, coalesce(payload_json ->> 'text', '') AS text, attempts
             FROM notification_outbox
             WHERE channel_id = $1 AND status IN ('pending', 'failed') AND next_retry_at <= now()
             ORDER BY id LIMIT $2",
        )
        .bind(channel)
        .bind(MAX_BATCH)
        .fetch_all(&self.db)
        .await
        .map_err(database)?;
        let mut length = 0;
        let fits = batch
            .iter()
            .take_while(|m| {
                length += m.text.chars().count() + 2;
                length <= MAX_CHARS
            })
            .count();
        batch.truncate(fits.max(1));
        if batch.is_empty() {
            return Ok(0);
        }
        let result = match self.provider(channel).await {
            Ok(Some(provider)) => attempt(provider.as_ref(), &mut batch).await,
            // Dimatikan atau dihapus sejak dibaca.
            Ok(None) => return Ok(0),
            Err(error) => Err(SendError::Unavailable(error)),
        };
        let ids: Vec<i64> = batch.iter().map(|m| m.id).collect();
        match result {
            Ok(()) => {
                self.sent(&ids).await?;
                Ok(ids.len())
            }
            Err(error) => {
                let attempts = batch.iter().map(|m| m.attempts).max().unwrap_or(0) + 1;
                let rejected = matches!(error, SendError::Rejected(_));
                let error = error.into_message();
                self.fail(&ids, &error, rejected, backoff(attempts))
                    .await
                    .map_err(database)?;
                self.changed().await?;
                Err(error)
            }
        }
    }

    pub(crate) async fn sent(&self, ids: &[i64]) -> Result<(), String> {
        sqlx::query(
            "UPDATE notification_outbox SET status = 'sent', sent_at = now(),
                 attempts = attempts + 1, last_error = NULL WHERE id = ANY($1)",
        )
        .bind(ids)
        .execute(&self.db)
        .await
        .map_err(|e| format!("pesan terkirim tetapi gagal dicatat: {e}"))?;
        self.changed().await
    }

    pub(crate) async fn changed(&self) -> Result<(), String> {
        publish(&self.db, &Event::Notifications)
            .await
            .map_err(|e| e.to_string())
    }

    /// `rejected`: pesan ini tidak akan diterima, jadi jangan menahan pesan berikutnya.
    pub(crate) async fn fail(
        &self,
        ids: &[i64],
        error: &str,
        rejected: bool,
        delay: i32,
    ) -> Result<(), sqlx::Error> {
        let mut tx = self.db.begin().await?;
        sqlx::query(
            "UPDATE notification_outbox SET attempts = attempts + 1, last_error = $2,
                 status = CASE WHEN $5 OR attempts + 1 >= $4 THEN 'dead' ELSE 'failed' END,
                 next_retry_at = now() + make_interval(secs => $3)
             WHERE id = ANY($1)",
        )
        .bind(ids)
        .bind(error)
        .bind(f64::from(delay))
        .bind(MAX_ATTEMPTS)
        .bind(rejected)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO notification_outbox (channel_id, alert_id, dedup_key, payload_json)
             SELECT c.id, o.alert_id, o.dedup_key, o.payload_json
             FROM notification_outbox o
             JOIN notification_channels p ON p.id = o.channel_id AND NOT p.is_fallback
              AND p.provider <> 'shelly'
             JOIN alerts a ON a.id = o.alert_id
             JOIN notification_channels c ON c.enabled AND c.is_fallback
              AND array_position(ARRAY['info', 'warning', 'critical'], c.min_severity)
                  <= array_position(ARRAY['info', 'warning', 'critical'], a.severity)
             WHERE o.id = ANY($1) AND (o.attempts >= $2 OR o.status = 'dead')
             ORDER BY o.id
             ON CONFLICT (channel_id, dedup_key) DO NOTHING",
        )
        .bind(ids)
        .bind(FALLBACK_AFTER)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    async fn enabled(&self) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
        sqlx::query_as("SELECT id, name FROM notification_channels WHERE enabled ORDER BY name")
            .fetch_all(&self.db)
            .await
    }

    pub async fn check_health(&self) -> Result<(), AppError> {
        for (channel, name) in self.enabled().await? {
            let result = if let Some(siren) = self.siren(channel).await? {
                siren.health(&self.relay).await
            } else {
                match self.provider(channel).await {
                    Ok(Some(provider)) => provider.health().await.map_err(SendError::into_message),
                    Ok(None) => continue,
                    Err(error) => Err(error),
                }
            };
            // Hanya perubahan yang dikabarkan dan dicatat di log.
            let before: Option<bool> = sqlx::query_scalar(
                "SELECT ok FROM notification_channel_health WHERE channel_id = $1",
            )
            .bind(channel)
            .fetch_optional(&self.db)
            .await?;
            sqlx::query(
                "INSERT INTO notification_channel_health (channel_id, ok, detail)
                 SELECT id, $2, $3 FROM notification_channels WHERE id = $1
                 ON CONFLICT (channel_id) DO UPDATE SET ok = excluded.ok, detail = excluded.detail,
                     checked_at = excluded.checked_at",
            )
            .bind(channel)
            .bind(result.is_ok())
            .bind(result.as_ref().err())
            .execute(&self.db)
            .await?;
            if before != Some(result.is_ok()) {
                match &result {
                    Ok(()) => tracing::info!(%name, "gateway notifikasi siap"),
                    Err(error) => tracing::warn!(%name, %error, "gateway notifikasi tidak siap"),
                }
                publish(&self.db, &Event::Notifications).await?;
            }
        }
        Ok(())
    }

    /// Kirim langsung, tanpa antrean, supaya hasilnya terlihat saat itu juga.
    pub async fn test_all(&self) -> Result<Vec<String>, String> {
        let channels = self.enabled().await.map_err(|e| e.to_string())?;
        if channels.is_empty() {
            return Err("belum ada kanal notifikasi yang aktif; isi WA_BASE_URL di .env".into());
        }
        let mut sent = Vec::new();
        for (channel, name) in channels {
            let result =
                if let Some(siren) = self.siren(channel).await.map_err(|e| e.to_string())? {
                    siren.test(&self.relay).await
                } else if let Some(provider) = self.provider(channel).await? {
                    provider.send("Uji notifikasi NMS berhasil.").await
                } else {
                    continue;
                };
            result.map_err(|e| format!("{name}: {}", e.into_message()))?;
            sent.push(name);
        }
        Ok(sent)
    }
}

/// Kirim `batch` sebagai satu pesan. Bila gateway menolaknya, `batch` dipotong menjadi pesan pertama saja,
/// supaya satu pesan yang bermasalah tidak ikut menggagalkan yang lain.
///
/// `Rejected` hanya dikembalikan bila gateway sendiri siap. Sesi yang keluar (WAHA: 422) atau API key yang
/// salah (401) juga dijawab 4xx, tetapi pesannya tidak salah dan harus tetap menunggu.
async fn attempt(provider: &dyn Provider, batch: &mut Vec<Message>) -> Result<(), SendError> {
    let first = match provider.send(&join(batch)).await {
        Err(SendError::Rejected(message)) => message,
        other => return other,
    };
    if provider.health().await.is_err() {
        return Err(SendError::Unavailable(first));
    }
    batch.truncate(1);
    provider.send(&join(batch)).await
}

fn join(batch: &[Message]) -> String {
    let texts: Vec<&str> = batch.iter().map(|m| m.text.as_str()).collect();
    texts.join("\n\n").chars().take(MAX_CHARS).collect()
}

/// 5, 10, 20, 40, lalu 60 detik.
pub(crate) fn backoff(attempts: i32) -> i32 {
    let doubled = 5_i32.saturating_mul(1 << (attempts - 1).clamp(0, 8));
    doubled.min(MAX_BACKOFF)
}

#[cfg(test)]
mod tests {
    use super::backoff;

    #[test]
    fn waits_longer_each_time_up_to_a_minute() {
        assert_eq!([1, 2, 3, 4, 5, 1439].map(backoff), [5, 10, 20, 40, 60, 60]);
    }
}
