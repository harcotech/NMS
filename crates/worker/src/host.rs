//! Keadaan server NMS sendiri: sisa disk dan backup database. Disk yang penuh menghentikan semua aplikasi di server
//! itu, jadi harus dikabarkan sebelum terjadi.

use std::time::Duration;

use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::timezone::AppTimezone;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tokio::time::{MissedTickBehavior, interval};
use uuid::Uuid;

use crate::outbox;

/// Lebih sering dari satu menit, batas API untuk menganggap angkanya masih berlaku.
const EVERY: Duration = Duration::from_secs(30);
/// Backup berjalan sekali sehari; ditambah kelonggaran untuk backup yang lama.
const BACKUP_LATE: time::Duration = time::Duration::hours(26);
const GIB: u64 = 1 << 30;

const DISK: &str = "disk_space";
const BACKUP: &str = "backup";

#[derive(Debug, Clone, Copy)]
pub struct Disk {
    pub total: u64,
    pub free: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    Ample,
    /// Hanya terlihat di dashboard.
    Low,
    /// Alert dan pesan.
    Critical,
}

impl Disk {
    /// Disk besar tidak perlu menyisakan persentase yang sama besarnya.
    fn critical(self) -> u64 {
        (self.total / 100 * 15).min(8 * GIB)
    }

    fn room(self, alerting: bool) -> Room {
        // Batas selesainya sedikit lebih tinggi, supaya alert tidak hilang timbul di sekitar batas.
        let critical = self.critical() / 10 * if alerting { 11 } else { 10 };
        if self.free < critical {
            Room::Critical
        } else if self.free < (self.total / 4).min(15 * GIB) {
            Room::Low
        } else {
            Room::Ample
        }
    }

    fn left(self) -> String {
        format!(
            "Sisa: {} dari {}",
            gigabytes(self.free),
            gigabytes(self.total)
        )
    }
}

/// Satuan yang sama dengan `df -h`, dengan koma desimal seperti di web.
#[allow(clippy::cast_precision_loss)]
fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GIB as f64).replace('.', ",")
}

/// Berjalan sampai dibatalkan.
pub async fn run(db: PgPool, zone: AppTimezone) {
    let mut tick = interval(EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let Err(error) = check(&db, &zone, disk()).await {
            tracing::error!(%error, "keadaan server gagal diperiksa");
        }
    }
}

/// Disk tempat Docker menyimpan container dan database: sistem berkas container ini berada di sana.
#[cfg(unix)]
fn disk() -> Option<Disk> {
    match rustix::fs::statvfs("/") {
        Ok(stat) => Some(Disk {
            total: stat.f_blocks.saturating_mul(stat.f_frsize),
            free: stat.f_bavail.saturating_mul(stat.f_frsize),
        }),
        Err(error) => {
            tracing::error!(%error, "sisa disk gagal dibaca");
            None
        }
    }
}

/// Windows hanya dipakai untuk pengembangan; di sana barisnya tidak muncul di dashboard.
#[cfg(not(unix))]
fn disk() -> Option<Disk> {
    None
}

/// `disk` kosong berarti tidak diketahui: alert yang ada tidak diubah.
pub async fn check(db: &PgPool, zone: &AppTimezone, disk: Option<Disk>) -> Result<(), AppError> {
    let now = OffsetDateTime::now_utc();
    let mut tx = db.begin().await?;
    let mut changed = false;
    if let Some(disk) = disk {
        let alerting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM alerts WHERE rule_type = $1 AND status <> 'resolved')",
        )
        .bind(DISK)
        .fetch_one(&mut *tx)
        .await?;
        let room = disk.room(alerting);
        let status = match room {
            Room::Ample => "ok",
            Room::Low => "degraded",
            Room::Critical => "down",
        };
        let details = serde_json::json!({"free_bytes": disk.free, "total_bytes": disk.total});
        sqlx::query(
            "INSERT INTO system_heartbeats (component, status, details_json)
             VALUES ('disk', $1, $2::jsonb)
             ON CONFLICT (component) DO UPDATE SET status = excluded.status,
                 last_heartbeat_at = now(), details_json = excluded.details_json",
        )
        .bind(status)
        .bind(details.to_string())
        .execute(&mut *tx)
        .await?;
        let left = disk.left();
        let at = zone.date_time(now)?;
        // Sisanya berubah terus, jadi yang ditulis di alert adalah batasnya.
        let fault = (room == Room::Critical).then(|| {
            (
                format!(
                    "Disk server NMS hampir penuh: sisa di bawah {}",
                    gigabytes(disk.critical())
                ),
                format!("[DISK] Server NMS hampir penuh\n{left}\nWaktu: {at}"),
            )
        });
        let recovery = format!("[SELESAI] Disk server NMS\n{left}\nWaktu: {at}");
        changed |= sync(&mut tx, DISK, fault, &recovery).await?;
    }

    // Ditulis `deploy.sh backup`. Tanpa baris ini, server ini memang tidak memakai backup harian.
    let backup: Option<(String, OffsetDateTime)> = sqlx::query_as(
        "SELECT status, last_heartbeat_at FROM system_heartbeats WHERE component = 'backup'",
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((status, last)) = backup {
        let problem = if status != "ok" {
            Some("gagal")
        } else if now - last > BACKUP_LATE {
            Some("tidak berjalan sejak kemarin")
        } else {
            None
        };
        let success = if last == OffsetDateTime::UNIX_EPOCH {
            "belum pernah".to_owned()
        } else {
            zone.date_time(last)?
        };
        let fault = problem.map(|problem| {
            (
                format!("Backup database NMS {problem}"),
                format!("[BACKUP] Backup database NMS {problem}\nTerakhir berhasil: {success}"),
            )
        });
        let recovery =
            format!("[SELESAI] Backup database NMS berhasil lagi\nTerakhir berhasil: {success}");
        changed |= sync(&mut tx, BACKUP, fault, &recovery).await?;
    }
    if changed {
        publish(&mut *tx, &Event::System).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Samakan alert `rule` dengan keadaannya. `fault` berisi teks alert dan teks pesannya.
async fn sync(
    tx: &mut PgConnection,
    rule: &str,
    fault: Option<(String, String)>,
    recovery: &str,
) -> Result<bool, AppError> {
    let Some((message, text)) = fault else {
        let resolved: Option<Uuid> = sqlx::query_scalar(
            "UPDATE alerts SET status = 'resolved', resolved_at = now()
             WHERE dedup_key = 'system:' || $1 AND status <> 'resolved' RETURNING id",
        )
        .bind(rule)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(alert) = resolved {
            outbox::queue_followup(tx, alert, &format!("alert:{alert}:up"), recovery, None).await?;
        }
        return Ok(resolved.is_some());
    };
    // Yang diselesaikan pengguna sebelum masalahnya beres diingatkan lagi setelah enam jam.
    let raised: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO alerts (rule_type, severity, message, dedup_key)
         SELECT $1, 'critical', $2, 'system:' || $1
         WHERE NOT EXISTS (SELECT FROM alerts
                           WHERE dedup_key = 'system:' || $1 AND acknowledged_at IS NOT NULL
                             AND resolved_at > now() - interval '6 hours')
         ON CONFLICT (dedup_key) WHERE status <> 'resolved' DO NOTHING RETURNING id",
    )
    .bind(rule)
    .bind(message)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(alert) = raised {
        let key = format!("alert:{alert}:critical");
        outbox::queue(tx, alert, &key, "critical", &text).await?;
    }
    Ok(raised.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_limits_follow_its_size() {
        let room = |total, free, alerting| {
            Disk {
                total: total * GIB,
                free: free * GIB,
            }
            .room(alerting)
        };
        assert_eq!(room(40, 23, false), Room::Ample);
        assert_eq!(room(40, 9, false), Room::Low);
        assert_eq!(room(40, 5, false), Room::Critical);
        // Batasnya 6 GB; yang sudah menjadi alert baru selesai di atas 6,6 GB.
        assert_eq!(room(40, 6, false), Room::Low);
        assert_eq!(room(40, 6, true), Room::Critical);
        assert_eq!(room(40, 7, true), Room::Low);
        assert_eq!(room(1000, 20, false), Room::Ample);
        assert_eq!(room(1000, 7, false), Room::Critical);
    }
}
