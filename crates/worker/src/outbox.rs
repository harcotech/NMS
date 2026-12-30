//! Antrean pesan di `notification_outbox`, ditulis dalam transaksi yang sama dengan alert-nya.
//! Yang mengirimnya adalah `notify`.

use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// Untuk semua kanal utama yang menerima alert ini. `key` yang sama tidak masuk dua kali.
pub async fn queue(
    tx: &mut PgConnection,
    alert: Uuid,
    key: &str,
    severity: &str,
    text: &str,
) -> Result<(), sqlx::Error> {
    insert(tx, alert, key, severity, text, false).await
}

/// Untuk gangguan yang baru sekarang bisa dikabarkan, mis. setelah maintenance. Sirine yang dipasang atau
/// diubah sesudah gangguannya mulai tidak ikut berbunyi.
pub async fn queue_late(
    tx: &mut PgConnection,
    alert: Uuid,
    key: &str,
    severity: &str,
    text: &str,
) -> Result<(), sqlx::Error> {
    insert(tx, alert, key, severity, text, true).await
}

async fn insert(
    tx: &mut PgConnection,
    alert: Uuid,
    key: &str,
    severity: &str,
    text: &str,
    late: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO notification_outbox (channel_id, alert_id, dedup_key, payload_json)
         SELECT c.id, a.id, $2, jsonb_build_object('text', $4::text)
         FROM alerts a CROSS JOIN notification_channels c
         LEFT JOIN notification_sirens s ON s.channel_id = c.id
         WHERE a.id = $1 AND c.enabled AND NOT c.is_fallback
           AND notification_wanted(c.min_severity, s.triggers, $3, a.rule_type)
           AND (s.channel_id IS NULL OR NOT $5 OR a.triggered_at > c.updated_at)
         ON CONFLICT (channel_id, dedup_key) DO NOTHING",
    )
    .bind(alert)
    .bind(key)
    .bind(severity)
    .bind(text)
    .bind(late)
    .execute(tx)
    .await
    .map(drop)
}

/// Kabar lanjutan, hanya untuk kanal yang sudah menerima kabar pertama alert ini. Selama maintenance
/// pengirimannya ditunda, bukan dibuang, supaya grup tidak mengira gangguannya masih berlangsung.
/// Sirine tidak berbunyi saat pulih.
pub async fn queue_followup(
    tx: &mut PgConnection,
    alert: Uuid,
    key: &str,
    text: &str,
    not_before: Option<OffsetDateTime>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO notification_outbox (channel_id, alert_id, dedup_key, payload_json,
                                          next_retry_at)
         SELECT DISTINCT o.channel_id, $1, $2, jsonb_build_object('text', $3::text),
                coalesce($4, now())
         FROM notification_outbox o
         JOIN notification_channels c ON c.id = o.channel_id AND c.provider <> 'shelly'
         WHERE o.alert_id = $1
         ON CONFLICT (channel_id, dedup_key) DO NOTHING",
    )
    .bind(alert)
    .bind(key)
    .bind(text)
    .bind(not_before)
    .execute(tx)
    .await
    .map(drop)
}

/// Alert ini sudah pernah masuk antrean.
pub async fn has(tx: &mut PgConnection, alert: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT FROM notification_outbox WHERE alert_id = $1)")
        .bind(alert)
        .fetch_one(tx)
        .await
}
