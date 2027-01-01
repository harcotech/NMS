//! Event antarproses lewat PostgreSQL `NOTIFY`. Isinya hanya penunjuk apa yang berubah;
//! penerima mengambil datanya lewat API, jadi hak akses tetap berlaku.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::AppError;

pub const CHANNEL: &str = "nms_events";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkSource {
    Trap,
    Syslog,
}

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
    /// Port dilaporkan putus atau tersambung oleh perangkatnya sendiri. Belum diverifikasi lewat polling.
    LinkEvent {
        device_id: Uuid,
        /// Kosong bila portnya belum ada di inventaris.
        interface_id: Option<Uuid>,
        state: LinkState,
        source: LinkSource,
        /// Waktu diterima NMS.
        #[serde(with = "time::serde::rfc3339")]
        at: OffsetDateTime,
    },
    /// Status jalur antar-switch berubah, sudah diverifikasi ke kedua sisinya.
    LinkStatus {
        link_id: Uuid,
        status: String,
    },
    /// Port perangkat ini dimatikan atau dinyalakan untuk OTDR, atau izinnya berubah.
    Otdr {
        device_id: Uuid,
    },
    /// Ada log perangkat baru; dikirim paling sering sekali per detik.
    Logs,
    /// Antrean notifikasi atau keadaan gateway berubah.
    Notifications,
    /// Pengaturan VPN atau status sambungan site berubah.
    Vpn,
    /// Alert tentang server NMS sendiri (disk atau backup) dibuat, di-acknowledge, atau selesai.
    System,
    /// Alert perangkat ini dibuat, di-acknowledge, atau selesai.
    Alerts {
        device_id: Uuid,
    },
    /// Jumlah trafik semua interface baru dicatat, sekali per menit.
    Traffic,
    /// Layanan ini baru diperiksa, atau pengaturannya berubah.
    Service {
        service_id: Uuid,
    },
    /// Alert layanan ini dibuat, di-acknowledge, atau selesai.
    ServiceAlerts {
        service_id: Uuid,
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
