//! `nms-vpn-gateway`: memasang site VPN ke kernel, memuat ulang saat berubah, dan melaporkan sambungannya.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use nms_shared::config::{VpnConfig, load_dotenv};
use nms_shared::events::{CHANNEL, Event};
use nms_shared::{AppError, db, shutdown, telemetry};
use nms_vpn_gateway::{kernel, store};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval, sleep};

type AnyError = Box<dyn std::error::Error + Send + Sync>;

/// Jaring pengaman bila event hilang, sekaligus jeda statistik.
const TICK: Duration = Duration::from_secs(10);

#[tokio::main]
async fn main() -> Result<(), AnyError> {
    load_dotenv()?;
    telemetry::init()?;
    let config = VpnConfig::load()?;
    let pool = db::pool(config.common.database);
    db::ping(&pool, Duration::from_secs(5)).await?;
    let server = store::server(&pool, &config.common.cipher, config.listen_port).await?;
    kernel::prepare(server.address, server.tunnel, config.listen_port).await?;
    tracing::info!(address = %server.address, port = config.listen_port, "gateway VPN berjalan");

    let (changed, mut changes) = mpsc::channel(1);
    let listener = tokio::spawn(listen(pool.clone(), changed));
    let mut gateway = Gateway {
        db: pool,
        cipher: config.common.cipher,
        server,
        listen_port: config.listen_port,
        heartbeat: config.heartbeat,
        connected: BTreeSet::new(),
        reported: Vec::new(),
    };
    let mut tick = interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let stop = shutdown::signal();
    tokio::pin!(stop);
    // Tidak pernah keluar karena galat: container lain memakai jaringan proses ini.
    loop {
        tokio::select! {
            result = &mut stop => {
                if let Err(error) = result {
                    tracing::error!(%error, "gagal memasang sinyal; gateway ditutup");
                }
                break;
            }
            _ = tick.tick() => {}
            Some(()) = changes.recv() => {}
        }
        if let Err(error) = gateway.sync().await {
            tracing::error!(%error, "VPN gagal diperbarui; konfigurasi terakhir tetap berjalan");
        }
    }
    listener.abort();
    tracing::info!("gateway VPN berhenti");
    Ok(())
}

struct Gateway {
    db: PgPool,
    cipher: nms_shared::crypto::SecretCipher,
    server: store::Server,
    listen_port: u16,
    heartbeat: Option<PathBuf>,
    connected: BTreeSet<String>,
    reported: Vec<String>,
}

impl Gateway {
    async fn sync(&mut self) -> Result<(), AnyError> {
        let result = self.update().await;
        if let Err(error) = &result {
            let details = serde_json::json!({"error": error.to_string()});
            store::beat(&self.db, false, &details).await?;
        }
        result
    }

    async fn update(&mut self) -> Result<(), AnyError> {
        let local = kernel::local_networks().await?;
        let wanted = store::peers(&self.db, &self.cipher, &local).await?;
        kernel::apply(self.listen_port, &self.server.private_key, &wanted.peers).await?;
        if wanted.skipped != self.reported {
            for reason in &wanted.skipped {
                tracing::error!(%reason, "sebagian site VPN tidak dipasang");
            }
            self.reported.clone_from(&wanted.skipped);
        }
        let connected = store::save_usage(&self.db, &kernel::usage().await?).await?;
        if connected != self.connected {
            for name in connected.difference(&self.connected) {
                tracing::info!(site = %name, "site VPN tersambung");
            }
            for name in self.connected.difference(&connected) {
                tracing::warn!(site = %name, "site VPN terputus");
            }
            self.connected = connected;
            store::announce(&self.db).await?;
        }
        let details = serde_json::json!({
            "peers": wanted.peers.len(), "connected": self.connected.len(),
            "networks": local.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "skipped": wanted.skipped,
        });
        store::beat(&self.db, wanted.skipped.is_empty(), &details).await?;
        if let Some(path) = &self.heartbeat {
            tokio::fs::write(path, []).await?;
        }
        Ok(())
    }
}

async fn listen(db: PgPool, changed: mpsc::Sender<()>) {
    loop {
        if let Err(error) = forward(&db, &changed).await {
            tracing::warn!(%error, "LISTEN terputus; mencoba lagi");
        }
        sleep(Duration::from_secs(2)).await;
    }
}

async fn forward(db: &PgPool, changed: &mpsc::Sender<()>) -> Result<(), AppError> {
    let mut listener = PgListener::connect_with(db).await?;
    listener.listen(CHANNEL).await?;
    while let Some(notification) = listener.try_recv().await? {
        if matches!(serde_json::from_str(notification.payload()), Ok(Event::Vpn)) {
            // Antrean penuh berarti pemuatan ulang sudah menunggu.
            let _ = changed.try_send(());
        }
    }
    Ok(())
}
