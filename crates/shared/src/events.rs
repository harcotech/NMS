//! Event antarproses lewat PostgreSQL `NOTIFY`. Isinya hanya penunjuk apa yang berubah;
//! penerima mengambil datanya lewat API, jadi hak akses tetap berlaku.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppError;

pub const CHANNEL: &str = "nms_events";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Sampel baru tersedia.
    Metrics {
        device_id: Uuid,
    },
    DeviceStatus {
        device_id: Uuid,
        status: String,
    },
    /// Alert perangkat ini dibuat, di-acknowledge, atau selesai.
    Alerts {
        device_id: Uuid,
    },
}

/// Di dalam transaksi, event baru terkirim saat commit.
pub async fn publish(db: impl sqlx::PgExecutor<'_>, event: &Event) -> Result<(), AppError> {
    let payload =
        serde_json::to_string(event).map_err(|_| AppError::Inconsistent("event tidak valid"))?;
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(payload)
        .execute(db)
        .await?;
    Ok(())
}
