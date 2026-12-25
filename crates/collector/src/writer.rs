//! Menulis ke database: log secara berkelompok, event port satu per satu dan segera.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use nms_shared::events::{Event, publish};
use nms_shared::snmp::NOT_PRESENT;
use nms_shared::{AppError, db};
use sqlx::PgPool;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until, timeout_at};
use uuid::Uuid;

use crate::intake::{LinkReport, LogRow, Port, Stats};

const BATCH: usize = 500;
const LINGER: Duration = Duration::from_millis(200);
const NOTIFY_EVERY: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(1);
/// Untuk kelompok yang ditolak database, bukan untuk database yang sedang mati.
const MAX_REJECTIONS: u32 = 3;

/// Selesai setelah semua pengirim ditutup dan antrean habis.
pub async fn logs(
    pool: PgPool,
    mut queue: mpsc::Receiver<LogRow>,
    stats: Arc<Stats>,
    retention_days: u16,
) {
    let mut batch = Vec::with_capacity(BATCH);
    let mut announced = Instant::now();
    let mut unannounced = false;
    loop {
        let first = tokio::select! {
            row = queue.recv() => row,
            () = sleep_until(announced + NOTIFY_EVERY), if unannounced => {
                announce(&pool).await;
                (announced, unannounced) = (Instant::now(), false);
                continue;
            }
        };
        let Some(first) = first else { break };
        batch.push(first);
        let deadline = Instant::now() + LINGER;
        while batch.len() < BATCH {
            match timeout_at(deadline, queue.recv()).await {
                Ok(Some(row)) => batch.push(row),
                Ok(None) | Err(_) => break,
            }
        }
        if store(&pool, &batch, retention_days).await {
            stats.stored.fetch_add(batch.len() as u64, Relaxed);
            unannounced = true;
        } else {
            stats.lost.fetch_add(batch.len() as u64, Relaxed);
        }
        batch.clear();
    }
    if unannounced {
        announce(&pool).await;
    }
}

async fn announce(pool: &PgPool) {
    if let Err(error) = publish(pool, &Event::Logs).await {
        tracing::warn!(%error, "pemberitahuan log baru gagal dikirim");
    }
}

/// Selama database tidak bisa dihubungi, tunggu; antrean yang terbatas menjaga memori.
async fn store(pool: &PgPool, batch: &[LogRow], retention_days: u16) -> bool {
    let mut rejections = 0;
    loop {
        let Err(error) = insert(pool, batch).await else {
            return true;
        };
        let code = error.as_database_error().and_then(|e| e.code());
        if code.is_some_and(|code| !unavailable(&code)) {
            rejections += 1;
            if rejections == MAX_REJECTIONS {
                tracing::error!(%error, count = batch.len(), "log ditolak database dan dibuang");
                return false;
            }
            // Penyebab yang paling mungkin: partisi hari ini belum ada.
            if let Err(error) = db::maintain_device_logs(pool, retention_days).await {
                tracing::error!(%error, "partisi log gagal disiapkan");
            }
        }
        tracing::warn!(%error, count = batch.len(), "log gagal disimpan; mencoba lagi");
        sleep(RETRY).await;
    }
}

/// Database sedang berhenti, menyala, atau kehabisan sumber daya: datanya tidak salah, jadi patut ditunggu.
fn unavailable(sqlstate: &str) -> bool {
    ["08", "53", "57", "58"]
        .iter()
        .any(|class| sqlstate.starts_with(class))
}

async fn insert(pool: &PgPool, batch: &[LogRow]) -> Result<(), sqlx::Error> {
    fn column<T>(batch: &[LogRow], pick: impl Fn(&LogRow) -> T) -> Vec<T> {
        batch.iter().map(pick).collect()
    }
    // Perangkat bisa terhapus selama log-nya mengantre.
    sqlx::query(
        "INSERT INTO device_logs (device_id, source_ip, facility, severity, hostname, app_name,
                                  message, source_timestamp, received_at, parsed_event_type)
         SELECT d.id, t.ip::inet, t.facility, t.severity, t.hostname, t.app, t.message,
                t.source_at, t.received_at, t.event
         FROM unnest($1::uuid[], $2::text[], $3::smallint[], $4::smallint[], $5::text[],
                     $6::text[], $7::text[], $8::timestamptz[], $9::timestamptz[], $10::text[])
              WITH ORDINALITY AS t (device, ip, facility, severity, hostname, app, message,
                                    source_at, received_at, event, position)
         LEFT JOIN devices d ON d.id = t.device
         ORDER BY t.position",
    )
    .bind(column(batch, |r| r.device_id))
    .bind(column(batch, |r| r.source_ip.to_string()))
    .bind(column(batch, |r| r.facility))
    .bind(column(batch, |r| r.severity))
    .bind(column(batch, |r| r.hostname.clone()))
    .bind(column(batch, |r| r.app_name.clone()))
    .bind(column(batch, |r| r.message.clone()))
    .bind(column(batch, |r| r.source_timestamp))
    .bind(column(batch, |r| r.received_at))
    .bind(column(batch, |r| r.event))
    .execute(pool)
    .await
    .map(drop)
}

/// Event yang gagal dikirim tidak diulang: polling terjadwal akan menemukan keadaan port yang sebenarnya.
pub async fn links(pool: PgPool, mut queue: mpsc::Receiver<LinkReport>) {
    while let Some(report) = queue.recv().await {
        let device = report.device_id;
        match forward(&pool, report).await {
            Ok(found) => tracing::info!(%device, port_known = found, "event port diteruskan"),
            Err(error) => tracing::error!(%device, %error, "event port gagal diteruskan"),
        }
    }
}

async fn forward(pool: &PgPool, report: LinkReport) -> Result<bool, AppError> {
    let (index, name) = match report.port {
        Some(Port::Index(index)) => (Some(index), None),
        Some(Port::Name(name)) => (None, Some(name)),
        None => (None, None),
    };
    // PPP dan VPN di MikroTik mendapat ifIndex baru tiap tersambung, jadi satu nama bisa punya beberapa
    // baris; yang berlaku adalah yang masih ada dan paling akhir terlihat.
    let interface_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM interfaces
         WHERE device_id = $1
           AND (if_index = $2 OR lower(if_name) = lower($3) OR lower(if_descr) = lower($3))
         ORDER BY oper_status IS NOT DISTINCT FROM $4, last_seen_at DESC NULLS LAST, if_index DESC
         LIMIT 1",
    )
    .bind(report.device_id)
    .bind(index)
    .bind(name)
    .bind(NOT_PRESENT)
    .fetch_optional(pool)
    .await?;
    let event = Event::LinkEvent {
        device_id: report.device_id,
        interface_id,
        state: report.state,
        source: report.source,
        at: report.at,
    };
    publish(pool, &event).await?;
    Ok(interface_id.is_some())
}

#[cfg(test)]
mod tests {
    use super::unavailable;

    #[test]
    fn a_restarting_database_is_not_a_rejection() {
        // Berhenti, menyala, koneksi penuh, disk penuh.
        for code in ["57P01", "57P03", "53300", "53100"] {
            assert!(unavailable(code), "{code}");
        }
        // Partisi tidak ada, nilai tidak sah.
        for code in ["23514", "22021"] {
            assert!(!unavailable(code), "{code}");
        }
    }
}
