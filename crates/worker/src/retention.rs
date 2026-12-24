//! Hapus metrik mentah yang lebih tua dari masa retensi.

use std::time::Duration;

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
