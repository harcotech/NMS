//! `nms-worker`: polling SNMP terjadwal dan notifikasi, terpisah dari API.
//! `nms-worker test-notify`: kirim pesan uji ke semua tujuan WhatsApp lalu keluar.

use std::time::Duration;

use nms_shared::config::{WahaConfig, WorkerConfig, load_dotenv};
use nms_shared::{db, shutdown, telemetry};
use nms_worker::notify::{self, Notifier};
use nms_worker::poll::Poller;
use nms_worker::{retention, scheduler};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    load_dotenv()?;
    telemetry::init()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {}
        ["test-notify"] => {
            let config = WahaConfig::load()?.ok_or("WAHA_URL belum diisi")?;
            Notifier::new(config)?.test().await?;
            println!("Pesan uji terkirim.");
            return Ok(());
        }
        _ => return Err("argumen: (kosong) | test-notify".into()),
    }
    let config = WorkerConfig::load()?;
    let pool = db::pool(config.common.database);
    db::ping(&pool, Duration::from_secs(5)).await?;
    let poller = Poller {
        db: pool,
        cipher: config.common.cipher,
        policy: config.snmp,
    };
    let sender = match config.waha {
        Some(waha) => {
            tracing::info!(chats = waha.chat_ids.len(), "notifikasi WhatsApp aktif");
            let notifier = Notifier::new(waha)?;
            Some(tokio::spawn(notify::run(poller.db.clone(), notifier)))
        }
        None => {
            tracing::info!("notifikasi WhatsApp tidak aktif: WAHA_URL kosong");
            None
        }
    };
    let cleaner = tokio::spawn(retention::run(poller.db.clone(), config.retention_days));
    tracing::info!(max_concurrency = config.max_concurrency, "worker berjalan");
    scheduler::run(poller, config.max_concurrency, config.heartbeat, async {
        if let Err(error) = shutdown::signal().await {
            tracing::error!(%error, "gagal memasang sinyal; worker ditutup");
        }
    })
    .await;
    cleaner.abort();
    if let Some(sender) = sender {
        sender.abort();
    }
    tracing::info!("worker berhenti");
    Ok(())
}
