//! Hapus metrik mentah dan baris interface pengganti yang lebih tua dari masa retensi.

use std::time::Duration;

use nms_shared::superseded;
use sqlx::PgPool;
use tokio::time::{MissedTickBehavior, interval};

const EVERY: Duration = Duration::from_secs(3600);
/// Bertahap, supaya kunci dan WAL tidak menumpuk dalam satu transaksi besar.
const BATCH: i64 = 10_000;

pub async fn run(db: PgPool, days: u16) {
    let mut tick = interval(EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        match prune(&db, days).await {
            Ok(0) => {}
            Ok(rows) => tracing::info!(rows, days, "metrik lama dihapus"),
            Err(error) => tracing::error!(%error, "metrik lama gagal dihapus"),
        }
    }
}

pub async fn prune(db: &PgPool, days: u16) -> Result<u64, sqlx::Error> {
    let mut total = 0;
    for statement in [
        "DELETE FROM interface_metrics WHERE id IN (SELECT id FROM interface_metrics
             WHERE collected_at < now() - make_interval(days => $1) LIMIT $2)",
        "DELETE FROM device_metrics WHERE id IN (SELECT id FROM device_metrics
             WHERE collected_at < now() - make_interval(days => $1) LIMIT $2)",
        "DELETE FROM interface_optics_metrics WHERE id IN (SELECT id FROM interface_optics_metrics
             WHERE collected_at < now() - make_interval(days => $1) LIMIT $2)",
        "DELETE FROM traffic_totals WHERE collected_at IN (SELECT collected_at FROM traffic_totals
             WHERE collected_at < now() - make_interval(days => $1) LIMIT $2)",
        // Yang terakhir di tiap jalur disimpan: itulah keadaannya saat riwayat yang tersisa dimulai.
        "DELETE FROM network_link_events WHERE id IN (SELECT e.id FROM network_link_events e
             WHERE EXISTS (SELECT FROM network_link_events later
                           WHERE later.link_id = e.link_id AND (later.at, later.id) > (e.at, e.id)
                             AND later.at < now() - make_interval(days => $1))
             LIMIT $2)",
        // Tanpa ini, router dengan banyak klien VPN atau PPP bertambah satu baris tiap kali ada yang tersambung ulang,
        // dan tiap polling membaca semuanya. Port yang pernah diatur pengguna disimpan bersama riwayatnya.
        concat!(
            "DELETE FROM interfaces WHERE id IN (SELECT i.id FROM interfaces i
                 WHERE i.last_seen_at < now() - make_interval(days => $1) AND ",
            superseded!(),
            " AND NOT EXISTS (SELECT FROM controlled_ports p WHERE p.interface_id = i.id)
              AND NOT EXISTS (SELECT FROM port_cuts c WHERE c.interface_id = i.id)
             LIMIT $2)"
        ),
        // ONU yang sudah lama tidak dicantumkan OLT-nya, mis. pelanggan yang berhenti.
        "DELETE FROM onus WHERE (device_id, pon, number) IN (SELECT device_id, pon, number FROM onus
             WHERE NOT is_online AND seen_at < now() - make_interval(days => $1) LIMIT $2)",
        "DELETE FROM service_checks WHERE id IN (SELECT id FROM service_checks
             WHERE checked_at < now() - make_interval(days => $1) LIMIT $2)",
        // Ringkasan per jam kecil dan dipakai untuk uptime 30 hari, jadi disimpan minimal setahun lebih.
        "DELETE FROM service_hours WHERE (service_id, hour) IN (SELECT service_id, hour
             FROM service_hours WHERE hour < now() - make_interval(days => greatest($1, 400))
             LIMIT $2)",
        // Catatan milik alert yang masih aktif mencegah pesannya terkirim dua kali.
        "DELETE FROM notification_outbox WHERE id IN (SELECT o.id FROM notification_outbox o
             LEFT JOIN alerts a ON a.id = o.alert_id
             WHERE o.status IN ('sent', 'dead', 'skipped') AND coalesce(a.status, 'resolved') = 'resolved'
               AND o.created_at < now() - make_interval(days => $1)
               AND coalesce(a.resolved_at, '-infinity') < now() - interval '2 days' LIMIT $2)",
    ] {
        loop {
            let deleted = sqlx::query(statement)
                .bind(i32::from(days))
                .bind(BATCH)
                .execute(db)
                .await?
                .rows_affected();
            total += deleted;
            if deleted == 0 {
                break;
            }
        }
    }
    Ok(total)
}
