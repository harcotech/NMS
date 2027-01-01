//! `nms-worker`: polling SNMP terjadwal dan notifikasi, terpisah dari API.
//! `nms-worker test-notify`: kirim pesan uji ke semua kanal yang aktif lalu keluar.

use std::time::Duration;

use nms_shared::config::{WorkerConfig, load_dotenv};
use nms_shared::services::is_allowed_address;
use nms_shared::{channels, db, shutdown, telemetry};
use nms_worker::checks::Checker;
use nms_worker::notify::{self, Dispatcher};
use nms_worker::poll::Poller;
use nms_worker::ports::{self, OpenSsh};
use nms_worker::siren::Relay;
use nms_worker::{
    gateway, host, netwatch, probes, retention, scheduler, services, ssh, totals, verify,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if ssh::askpass() {
        return Ok(());
    }
    load_dotenv()?;
    telemetry::init()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let test = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["test-notify"] => true,
        _ => return Err("argumen: (kosong) | test-notify".into()),
    };
    let config = WorkerConfig::load()?;
    let pool = db::pool(config.common.database);
    db::ping(&pool, Duration::from_secs(5)).await?;
    let poller = Poller {
        db: pool,
        cipher: config.common.cipher,
        policy: config.snmp,
        zone: config.common.timezone,
    };
    let channels = channels::sync_env(&poller.db, &poller.cipher, &config.notify).await?;
    tracing::info!(channels, "kanal notifikasi dari .env");
    let dispatcher = Dispatcher {
        db: poller.db.clone(),
        cipher: poller.cipher.clone(),
        zone: poller.zone.clone(),
        http: gateway::client()?,
        relay: Relay::new(is_allowed_address)?,
    };
    if test {
        for name in dispatcher.test_all().await? {
            println!("{name}: pesan uji terkirim.");
        }
        return Ok(());
    }
    let sender = tokio::spawn(notify::run(dispatcher.clone()));
    let watcher = tokio::spawn(notify::watch_health(dispatcher));
    let verifier = tokio::spawn(verify::run(poller.clone()));
    let switcher = tokio::spawn(ports::run(poller.clone(), OpenSsh));
    let prober = tokio::spawn(probes::run(poller.db.clone(), poller.cipher.clone()));
    let checker = Checker::new(is_allowed_address)?;
    let watchman = tokio::spawn(services::run(
        poller.db.clone(),
        poller.zone.clone(),
        checker,
    ));
    let scout = tokio::spawn(netwatch::run(poller.clone()));
    let counter = tokio::spawn(totals::run(poller.db.clone()));
    let guard = tokio::spawn(host::run(poller.db.clone(), poller.zone.clone()));
    let cleaner = tokio::spawn(retention::run(poller.db.clone(), config.retention_days));
    tracing::info!(max_concurrency = config.max_concurrency, "worker berjalan");
    scheduler::run(poller, config.max_concurrency, config.heartbeat, async {
        if let Err(error) = shutdown::signal().await {
            tracing::error!(%error, "gagal memasang sinyal; worker ditutup");
        }
    })
    .await;
    cleaner.abort();
    counter.abort();
    guard.abort();
    scout.abort();
    watchman.abort();
    prober.abort();
    switcher.abort();
    verifier.abort();
    watcher.abort();
    sender.abort();
    tracing::info!("worker berhenti");
    Ok(())
}
