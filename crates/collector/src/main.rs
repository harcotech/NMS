//! `nms-collector`: penerima SNMP trap dan syslog, terpisah dari API dan worker.

use std::time::Duration;

use nms_collector::service::Service;
use nms_shared::config::{CollectorConfig, DatabaseConfig, load_dotenv};
use nms_shared::{db, shutdown, telemetry};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    load_dotenv()?;
    telemetry::init()?;
    let config = CollectorConfig::load()?;
    let pool = db::pool(DatabaseConfig::load()?);
    db::ping(&pool, Duration::from_secs(5)).await?;
    let service = Service::start(pool, config).await?;
    let bound = service.addresses()?;
    tracing::info!(trap = ?bound.trap, syslog_udp = %bound.syslog_udp, syslog_tcp = %bound.syslog_tcp, "collector berjalan");
    service
        .run(async {
            if let Err(error) = shutdown::signal().await {
                tracing::error!(%error, "gagal memasang sinyal; collector ditutup");
            }
        })
        .await?;
    tracing::info!("collector berhenti");
    Ok(())
}
