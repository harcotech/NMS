//! Menjalankan semua penerima beserta pemeliharaannya.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use nms_shared::config::CollectorConfig;
use nms_shared::crypto::SecretCipher;
use nms_shared::events::{Event, publish};
use nms_shared::snmp::trap::{Engine, Registry, TrapReceiver};
use nms_shared::{AppError, db, vpn};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use uuid::Uuid;

use crate::directory::{self, Row};
use crate::frame::Frames;
use crate::intake::{Intake, Stats};
use crate::writer;

type AnyError = Box<dyn std::error::Error + Send + Sync>;

/// Paling buruk sekitar 40 MB bila semua pesan berukuran maksimal.
const LOG_QUEUE: usize = 5000;
const LINK_QUEUE: usize = 1000;
const TICK: Duration = Duration::from_secs(5);
/// Nama host diterjemahkan ulang selama ini walaupun daftar perangkat tidak berubah.
const REFRESH: Duration = Duration::from_secs(300);
const MAINTAIN: Duration = Duration::from_secs(6 * 3600);
/// Seberapa sering ukuran log diperiksa. Dalam selang ini satu perangkat menambah paling banyak belasan MB.
const MEASURE: Duration = Duration::from_secs(60);
const DRAIN: Duration = Duration::from_secs(8);
const TCP_IDLE: Duration = Duration::from_secs(3600);
const TCP_TOTAL: usize = 256;
const TCP_PER_SENDER: usize = 8;

pub struct Service {
    db: PgPool,
    cipher: SecretCipher,
    intake: Arc<Intake>,
    stats: Arc<Stats>,
    traps: TrapReceiver,
    udp: UdpSocket,
    tcp: TcpListener,
    writers: JoinSet<()>,
    retention_days: u16,
    max_log_bytes: i64,
    heartbeat: Option<PathBuf>,
    allowed: Vec<ipnet::IpNet>,
    allow_vpn: bool,
}

pub struct Addresses {
    pub trap: Option<SocketAddr>,
    pub syslog_udp: SocketAddr,
    pub syslog_tcp: SocketAddr,
}

impl Service {
    /// Port sudah menerima setelah ini, tetapi belum diproses sampai `run`.
    pub async fn start(pool: PgPool, config: CollectorConfig) -> Result<Self, AnyError> {
        let dropped = db::maintain_device_logs(&pool, config.retention_days).await?;
        tracing::info!(dropped, "partisi log siap");
        let engine = Engine::start(&pool).await?;
        let stats = Arc::<Stats>::default();
        let (logs, log_queue) = mpsc::channel(LOG_QUEUE);
        let (links, link_queue) = mpsc::channel(LINK_QUEUE);
        let intake = Arc::new(Intake::new(
            config.allowed.clone(),
            config.common.timezone,
            config.max_logs_per_device,
            logs,
            links,
            Arc::clone(&stats),
        ));
        let bound = |name: &'static str| move |e: io::Error| format!("{name} gagal dibuka: {e}");
        let traps = TrapReceiver::bind(config.trap_bind, engine)
            .await
            .map_err(|e| format!("port trap gagal dibuka: {e}"))?;
        let udp = UdpSocket::bind(config.syslog_udp_bind)
            .await
            .map_err(bound("port syslog UDP"))?;
        let tcp = TcpListener::bind(config.syslog_tcp_bind)
            .await
            .map_err(bound("port syslog TCP"))?;
        let mut writers = JoinSet::new();
        writers.spawn(writer::logs(
            pool.clone(),
            log_queue,
            Arc::clone(&stats),
            config.retention_days,
        ));
        writers.spawn(writer::links(pool.clone(), link_queue));
        Ok(Self {
            db: pool,
            cipher: config.common.cipher,
            intake,
            stats,
            traps,
            udp,
            tcp,
            writers,
            retention_days: config.retention_days,
            max_log_bytes: i64::from(config.max_log_mb) * 1_000_000,
            heartbeat: config.heartbeat,
            allowed: config.allowed,
            allow_vpn: config.allow_vpn,
        })
    }

    pub fn addresses(&self) -> io::Result<Addresses> {
        Ok(Addresses {
            trap: self.traps.local_addr(),
            syslog_udp: self.udp.local_addr()?,
            syslog_tcp: self.tcp.local_addr()?,
        })
    }

    /// Berjalan sampai `shutdown`, lalu menghabiskan antrean. Galat bila salah satu penerima berhenti sendiri.
    pub async fn run(self, shutdown: impl Future<Output = ()>) -> Result<(), AnyError> {
        let Self {
            db,
            cipher,
            intake,
            stats,
            mut traps,
            udp,
            tcp,
            mut writers,
            retention_days,
            max_log_bytes,
            heartbeat,
            allowed,
            allow_vpn,
        } = self;
        let mut keeper = Keeper {
            db,
            cipher,
            fixed: allowed,
            allow_vpn,
            allowed: Vec::new(),
            registry: traps.registry(),
            intake: Arc::clone(&intake),
            stats,
            heartbeat,
            retention_days,
            max_log_bytes,
            measured: None,
            known: None,
            refreshed: Instant::now(),
            maintained: Instant::now(),
            lost: 0,
        };
        // Tanpa daftar perangkat, kiriman pertama tidak bisa dikenali.
        keeper.reload().await?;
        keeper.measure().await?;

        let mut receivers = JoinSet::new();
        receivers.spawn(async move { keeper.run().await });
        receivers.spawn(syslog_udp(udp, Arc::clone(&intake)));
        receivers.spawn(syslog_tcp(tcp, Arc::clone(&intake)));
        receivers.spawn(async move {
            while let Some(trap) = traps.recv().await {
                intake.trap(trap);
            }
        });
        let result = tokio::select! {
            () = shutdown => Ok(()),
            _ = receivers.join_next() => Err("salah satu penerima berhenti sendiri".into()),
            _ = writers.join_next() => Err("penulis database berhenti sendiri".into()),
        };
        // Menutup semua pengirim antrean, sehingga penulis selesai setelah antrean habis.
        receivers.shutdown().await;
        let drain = async { while writers.join_next().await.is_some() {} };
        if timeout(DRAIN, drain).await.is_err() {
            tracing::error!("log yang masih mengantre tidak sempat disimpan");
        }
        result
    }
}

async fn syslog_udp(socket: UdpSocket, intake: Arc<Intake>) {
    let mut buffer = vec![0u8; 65_536];
    loop {
        match socket.recv_from(&mut buffer).await {
            Ok((length, peer)) => {
                let received_at = OffsetDateTime::now_utc();
                let source = peer.ip().to_canonical();
                if intake.is_allowed(source) {
                    intake.syslog(
                        source,
                        buffer.get(..length).unwrap_or_default(),
                        received_at,
                    );
                }
            }
            Err(error) => {
                tracing::warn!(%error, "penerimaan syslog UDP gagal");
                sleep(Duration::from_millis(10)).await;
            }
        }
    }
}

/// Jumlah koneksi per pengirim; berkurang sendiri saat koneksi selesai.
type Connections = Arc<Mutex<HashMap<IpAddr, usize>>>;

struct Slot(Connections, IpAddr);

impl Slot {
    fn take(connections: &Connections, source: IpAddr) -> Option<Self> {
        let mut counts = connections.lock().unwrap_or_else(PoisonError::into_inner);
        let used = counts.get(&source).copied().unwrap_or(0);
        if used >= TCP_PER_SENDER || counts.values().sum::<usize>() >= TCP_TOTAL {
            return None;
        }
        counts.insert(source, used + 1);
        Some(Self(Arc::clone(connections), source))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.1);
            }
        }
    }
}

async fn syslog_tcp(listener: TcpListener, intake: Arc<Intake>) {
    let connections = Connections::default();
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    let source = peer.ip().to_canonical();
                    if !intake.is_allowed(source) {
                        continue;
                    }
                    match Slot::take(&connections, source) {
                        Some(slot) => {
                            tasks.spawn(read_stream(stream, source, Arc::clone(&intake), slot));
                        }
                        None => tracing::warn!(%source, "terlalu banyak koneksi syslog TCP; ditolak"),
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "koneksi syslog TCP gagal diterima");
                    sleep(Duration::from_millis(100)).await;
                }
            },
            Some(_) = tasks.join_next() => {}
        }
    }
}

async fn read_stream(mut stream: TcpStream, source: IpAddr, intake: Arc<Intake>, _slot: Slot) {
    let mut frames = Frames::default();
    let mut buffer = vec![0u8; 8192];
    // Selesai saat ditutup, galat, atau terlalu lama diam.
    while let Ok(Ok(length @ 1..)) = timeout(TCP_IDLE, stream.read(&mut buffer)).await {
        let received_at = OffsetDateTime::now_utc();
        frames.push(buffer.get(..length).unwrap_or_default());
        loop {
            match frames.take() {
                Ok(Some(message)) => intake.syslog(source, &message, received_at),
                Ok(None) => break,
                Err(_) => {
                    tracing::warn!(%source, "format syslog TCP tidak valid; koneksi ditutup");
                    return;
                }
            }
        }
    }
    if let Some(message) = frames.finish() {
        intake.syslog(source, &message, OffsetDateTime::now_utc());
    }
}

/// Pekerjaan berkala: daftar perangkat, alert badai log, partisi, dan tanda hidup.
struct Keeper {
    db: PgPool,
    cipher: SecretCipher,
    /// Dari `COLLECTOR_ALLOWED_CIDRS`.
    fixed: Vec<ipnet::IpNet>,
    allow_vpn: bool,
    /// Yang sedang berlaku: `fixed` ditambah jaringan site VPN.
    allowed: Vec<ipnet::IpNet>,
    registry: Registry,
    intake: Arc<Intake>,
    stats: Arc<Stats>,
    heartbeat: Option<PathBuf>,
    retention_days: u16,
    max_log_bytes: i64,
    measured: Option<Instant>,
    known: Option<Vec<Row>>,
    refreshed: Instant,
    maintained: Instant,
    lost: u64,
}

impl Keeper {
    async fn run(&mut self) {
        let mut tick = interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Err(error) = self.reload().await {
                tracing::error!(%error, "daftar perangkat gagal dimuat");
            }
            if let Err(error) = storm_alerts(&self.db, &self.intake.storms()).await {
                tracing::error!(%error, "alert badai log gagal diperbarui");
            }
            if self.maintained.elapsed() >= MAINTAIN {
                match db::maintain_device_logs(&self.db, self.retention_days).await {
                    Ok(dropped) => {
                        tracing::info!(dropped, "partisi log dirawat");
                        self.maintained = Instant::now();
                    }
                    Err(error) => tracing::error!(%error, "partisi log gagal dirawat"),
                }
            }
            if self.measured.is_none_or(|at| at.elapsed() >= MEASURE)
                && let Err(error) = self.measure().await
            {
                tracing::error!(%error, "ukuran log gagal dibatasi");
            }
            if let Err(error) = self.beat().await {
                tracing::error!(%error, "tanda hidup gagal disimpan");
            }
        }
    }

    async fn reload(&mut self) -> Result<(), AnyError> {
        let mut allowed = self.fixed.clone();
        if self.allow_vpn {
            allowed.extend(vpn::networks(&self.db).await?);
        }
        if allowed != self.allowed {
            tracing::info!(networks = allowed.len(), "jaringan pengirim diperbarui");
            self.intake.set_allowed(allowed.clone());
            self.allowed = allowed;
            // Perangkat yang tadinya di luar jaringan harus dikenali ulang.
            self.known = None;
        }
        let rows = directory::rows(&self.db).await?;
        if self.known.as_ref() == Some(&rows) && self.refreshed.elapsed() < REFRESH {
            return Ok(());
        }
        let (directory, senders) =
            directory::build(&self.db, &self.cipher, &self.allowed, &rows).await;
        self.intake.set_directory(directory);
        let registry = self.registry.clone();
        let conflicts = tokio::task::spawn_blocking(move || registry.replace(senders)).await??;
        for username in conflicts {
            tracing::error!(%username, "username SNMPv3 dipakai dengan password berbeda; trap sebagian perangkat ditolak");
        }
        self.known = Some(rows);
        self.refreshed = Instant::now();
        Ok(())
    }

    /// Jaga ukuran log di bawah batas, supaya tidak memenuhi disk yang dipakai bersama aplikasi lain.
    async fn measure(&mut self) -> Result<(), AnyError> {
        let (dropped, used) = db::limit_device_logs(&self.db, self.max_log_bytes).await?;
        self.measured = Some(Instant::now());
        if dropped > 0 {
            tracing::warn!(
                days = dropped,
                used,
                "log tertua dibuang sebelum masa retensinya: ukurannya mencapai SYSLOG_MAX_MB"
            );
        }
        let full = used > self.max_log_bytes;
        if self.intake.set_full(full) != full {
            tracing::warn!(full, used, "pembatasan log karena ukuran berubah");
        }
        Ok(())
    }

    async fn beat(&mut self) -> Result<(), AnyError> {
        let read = |counter: &std::sync::atomic::AtomicU64| counter.load(Relaxed);
        let s = &self.stats;
        let lost = read(&s.lost);
        let status = if lost > self.lost { "degraded" } else { "ok" };
        let full = self.intake.is_full();
        let trap = json!({"received": read(&s.traps), "rejected": self.registry.rejected()});
        let syslog = json!({
            "received": read(&s.syslogs), "refused": read(&s.refused),
            "rate_limited": read(&s.rate_limited), "over_size": read(&s.over_size), "full": full,
            "stored": read(&s.stored), "lost": lost,
        });
        sqlx::query(
            "INSERT INTO system_heartbeats (component, status, details_json)
             VALUES ('trap_receiver', $1, $2::jsonb), ('syslog_collector', $4, $3::jsonb)
             ON CONFLICT (component) DO UPDATE SET status = excluded.status,
                 last_heartbeat_at = now(), details_json = excluded.details_json",
        )
        .bind(status)
        .bind(trap.to_string())
        .bind(syslog.to_string())
        .bind(if full { "degraded" } else { status })
        .execute(&self.db)
        .await?;
        if lost > self.lost {
            tracing::warn!(
                count = lost - self.lost,
                "log hilang karena database tertinggal"
            );
            self.lost = lost;
        }
        if let Some(path) = &self.heartbeat {
            tokio::fs::write(path, []).await?;
        }
        Ok(())
    }
}

/// Samakan alert dengan daftar perangkat yang sedang membanjiri log. Aman diulang, juga setelah restart.
async fn storm_alerts(db: &PgPool, storms: &[Uuid]) -> Result<(), AppError> {
    let mut tx = db.begin().await?;
    let raised: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key)
         SELECT id, 'log_storm', 'warning', name || ' mengirim log berlebihan; sebagian dibuang',
                'device:' || id || ':log_storm'
         FROM devices WHERE id = ANY($1) AND enabled
         ON CONFLICT (dedup_key) WHERE status <> 'resolved' DO NOTHING
         RETURNING device_id",
    )
    .bind(storms)
    .fetch_all(&mut *tx)
    .await?;
    let resolved: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE alerts SET status = 'resolved', resolved_at = now()
         WHERE rule_type = 'log_storm' AND status <> 'resolved' AND NOT device_id = ANY($1)
         RETURNING device_id",
    )
    .bind(storms)
    .fetch_all(&mut *tx)
    .await?;
    for device_id in &raised {
        tracing::warn!(device = %device_id, "badai log terdeteksi");
    }
    for device_id in raised.into_iter().chain(resolved) {
        publish(&mut *tx, &Event::Alerts { device_id }).await?;
    }
    tx.commit().await?;
    Ok(())
}
