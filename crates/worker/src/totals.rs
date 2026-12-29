//! Catat jumlah trafik semua interface sekali per menit, untuk grafik dashboard.

use std::time::Duration;

use nms_shared::events::{Event, publish};
use nms_shared::{AppError, fresh_samples};
use sqlx::PgPool;
use tokio::time::{MissedTickBehavior, interval};

const EVERY: Duration = Duration::from_secs(60);

/// Berjalan sampai dibatalkan.
pub async fn run(db: PgPool) {
    let mut tick = interval(EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let Err(error) = record(&db).await {
            tracing::error!(%error, "jumlah trafik gagal dicatat");
        }
    }
}

/// `false` bila tidak ada sampel segar: jumlahnya tidak diketahui, bukan nol.
pub async fn record(db: &PgPool) -> Result<bool, AppError> {
    const TOTAL: &str = concat!(
        "INSERT INTO traffic_totals (rx_bps, tx_bps) ",
        fresh_samples!(
            "coalesce(sum(m.rx_bps), 0)::bigint, coalesce(sum(m.tx_bps), 0)::bigint",
            "HAVING count(m.rx_bps) + count(m.tx_bps) > 0"
        )
    );
    let mut tx = db.begin().await?;
    let recorded = sqlx::query(TOTAL).execute(&mut *tx).await?.rows_affected() > 0;
    if recorded {
        publish(&mut *tx, &Event::Traffic).await?;
    }
    tx.commit().await?;
    Ok(recorded)
}
