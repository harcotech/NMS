//! Antrean pesan di `notification_outbox`, ditulis dalam transaksi yang sama dengan alert-nya.
//! Yang mengirimnya adalah `notify`.

use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// Untuk semua kanal utama yang menerima tingkat ini. `key` yang sama tidak masuk dua kali.
pub async fn queue(
    tx: &mut PgConnection,
    alert: Uuid,
    key: &str,
    severity: &str,
    text: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO notification_outbox (channel_id, alert_id, dedup_key, payload_json)
         SELECT id, $1, $2, jsonb_build_object('text', $4::text) FROM notification_channels
         WHERE enabled AND NOT is_fallback
           AND array_position(ARRAY['info', 'warning', 'critical'], min_severity)
               <= array_position(ARRAY['info', 'warning', 'critical'], $3)
         ON CONFLICT (channel_id, dedup_key) DO NOTHING",
    )
    .bind(alert)
    .bind(key)
    .bind(severity)
    .bind(text)
    .execute(tx)
    .await
    .map(drop)
}

/// Kabar lanjutan, hanya untuk kanal yang sudah menerima kabar pertama alert ini. Selama maintenance
/// pengirimannya ditunda, bukan dibuang, supaya grup tidak mengira gangguannya masih berlangsung.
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
         SELECT DISTINCT channel_id, $1, $2, jsonb_build_object('text', $3::text),
                coalesce($4, now())
         FROM notification_outbox WHERE alert_id = $1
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
