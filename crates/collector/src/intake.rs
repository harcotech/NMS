//! Pintu masuk semua kiriman. Tidak pernah menunggu: bila antrean penuh, kiriman dibuang dan dihitung.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Instant;

use ipnet::IpNet;
use nms_shared::events::{LinkSource, LinkState};
use nms_shared::snmp::trap::{Trap, TrapKind};
use nms_shared::timezone::AppTimezone;
use time::OffsetDateTime;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::directory::Directory;
use crate::limit::{ERROR, Limiter};
use crate::{link, syslog};

/// Sama dengan batas kolom `device_logs.message`; di sini dihitung dalam byte, jadi selalu lebih ketat.
const MAX_MESSAGE: usize = 8192;

pub struct LogRow {
    pub device_id: Option<Uuid>,
    pub source_ip: IpAddr,
    pub facility: Option<i16>,
    pub severity: Option<i16>,
    pub hostname: Option<String>,
    pub app_name: Option<String>,
    pub message: String,
    pub source_timestamp: Option<OffsetDateTime>,
    pub received_at: OffsetDateTime,
    pub event: Option<&'static str>,
}

/// Port menurut perangkat: ifIndex dari trap, nama dari syslog.
pub enum Port {
    Index(i32),
    Name(String),
}

pub struct LinkReport {
    pub device_id: Uuid,
    pub port: Option<Port>,
    pub state: LinkState,
    pub source: LinkSource,
    pub at: OffsetDateTime,
}

#[derive(Default)]
pub struct Stats {
    pub traps: AtomicU64,
    pub syslogs: AtomicU64,
    /// Pengirim di luar jaringan yang diizinkan.
    pub refused: AtomicU64,
    pub rate_limited: AtomicU64,
    /// Tidak disimpan karena ukuran log di database mencapai batas.
    pub over_size: AtomicU64,
    pub stored: AtomicU64,
    /// Hilang karena antrean penuh atau database menolak.
    pub lost: AtomicU64,
}

pub struct Intake {
    allowed: RwLock<Vec<IpNet>>,
    zone: AppTimezone,
    directory: RwLock<Arc<Directory>>,
    limiter: Mutex<Limiter>,
    /// Ukuran log mencapai batas: hanya error dan event port yang masih disimpan.
    full: AtomicBool,
    logs: mpsc::Sender<LogRow>,
    links: mpsc::Sender<LinkReport>,
    pub stats: Arc<Stats>,
}

impl Intake {
    pub fn new(
        allowed: Vec<IpNet>,
        zone: AppTimezone,
        limit: u32,
        logs: mpsc::Sender<LogRow>,
        links: mpsc::Sender<LinkReport>,
        stats: Arc<Stats>,
    ) -> Self {
        Self {
            allowed: RwLock::new(allowed),
            zone,
            directory: RwLock::default(),
            limiter: Mutex::new(Limiter::new(limit)),
            full: AtomicBool::new(false),
            logs,
            links,
            stats,
        }
    }

    pub fn set_allowed(&self, allowed: Vec<IpNet>) {
        *self.allowed.write().unwrap_or_else(PoisonError::into_inner) = allowed;
    }

    /// Mengembalikan keadaan sebelumnya.
    pub fn set_full(&self, full: bool) -> bool {
        self.full.swap(full, Relaxed)
    }

    pub fn is_full(&self) -> bool {
        self.full.load(Relaxed)
    }

    pub fn set_directory(&self, directory: Directory) {
        self.limiter().retain(|id| directory.contains(id));
        *self
            .directory
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(directory);
    }

    fn directory(&self) -> Arc<Directory> {
        Arc::clone(
            &self
                .directory
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    fn limiter(&self) -> MutexGuard<'_, Limiter> {
        self.limiter.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn storms(&self) -> Vec<Uuid> {
        self.limiter().storms(Instant::now())
    }

    pub fn is_allowed(&self, ip: IpAddr) -> bool {
        let allowed = self
            .allowed
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|net| net.contains(&ip));
        if !allowed {
            self.stats.refused.fetch_add(1, Relaxed);
        }
        allowed
    }

    /// `source` harus sudah lolos `is_allowed`.
    pub fn syslog(&self, source: IpAddr, raw: &[u8], received_at: OffsetDateTime) {
        self.stats.syslogs.fetch_add(1, Relaxed);
        let Some(message) = syslog::parse(raw, &self.zone, received_at) else {
            return;
        };
        let directory = self.directory();
        let device_id = directory.device(source);
        let found = link::detect(&message.text);
        if !self.admit(device_id, message.severity, found.is_some()) {
            return;
        }
        if let (Some(device_id), Some((state, name))) = (device_id, found) {
            let port = Some(Port::Name(name.to_owned()));
            self.link(
                &directory,
                device_id,
                port,
                state,
                LinkSource::Syslog,
                received_at,
            );
        }
        self.log(LogRow {
            device_id,
            source_ip: source,
            facility: message.facility,
            severity: message.severity,
            hostname: message.hostname,
            app_name: message.app_name,
            event: found.map(|(state, _)| event(state)),
            message: message.text,
            source_timestamp: message.timestamp,
            received_at,
        });
    }

    pub fn trap(&self, trap: Trap) {
        self.stats.traps.fetch_add(1, Relaxed);
        let state = match trap.kind {
            TrapKind::LinkDown => Some(LinkState::Down),
            TrapKind::LinkUp => Some(LinkState::Up),
            TrapKind::Other => None,
        };
        // Trap tidak punya tingkat; port putus dicatat sebagai warning, tersambung sebagai notice.
        let severity = state.map(|s| if s == LinkState::Down { 4 } else { 5 });
        if !self.admit(Some(trap.device_id), severity, state.is_some()) {
            return;
        }
        if let Some(state) = state {
            let port = trap.if_index.map(Port::Index);
            let directory = self.directory();
            self.link(
                &directory,
                trap.device_id,
                port,
                state,
                LinkSource::Trap,
                trap.received_at,
            );
        }
        self.log(LogRow {
            device_id: Some(trap.device_id),
            source_ip: trap.source,
            facility: None,
            severity,
            hostname: None,
            app_name: Some("snmptrap".into()),
            message: trap.summary,
            source_timestamp: None,
            received_at: trap.received_at,
            event: state.map(event),
        });
    }

    fn admit(&self, device: Option<Uuid>, severity: Option<i16>, link: bool) -> bool {
        let admitted = self.limiter().admit(device, severity, link, Instant::now());
        if !admitted {
            self.stats.rate_limited.fetch_add(1, Relaxed);
        }
        admitted
    }

    fn link(
        &self,
        directory: &Directory,
        device_id: Uuid,
        port: Option<Port>,
        state: LinkState,
        source: LinkSource,
        at: OffsetDateTime,
    ) {
        // Perangkat yang pemantauannya dimatikan tetap dicatat lognya, tanpa event.
        if !directory.is_enabled(device_id) {
            return;
        }
        let report = LinkReport {
            device_id,
            port,
            state,
            source,
            at,
        };
        if self.links.try_send(report).is_err() {
            self.stats.lost.fetch_add(1, Relaxed);
            tracing::error!(device = %device_id, "antrean event port penuh; event dibuang");
        }
    }

    fn log(&self, mut row: LogRow) {
        let important = row.event.is_some() || row.severity.is_some_and(|s| s <= ERROR);
        if !important && self.is_full() {
            self.stats.over_size.fetch_add(1, Relaxed);
            return;
        }
        // Satu baris yang ditolak database menggagalkan seluruh kelompoknya.
        let end = row.message.floor_char_boundary(MAX_MESSAGE);
        row.message.truncate(end);
        // Dilaporkan lewat heartbeat; mencatat tiap kejadian di sini justru memperparah badai.
        if self.logs.try_send(row).is_err() {
            self.stats.lost.fetch_add(1, Relaxed);
        }
    }
}

fn event(state: LinkState) -> &'static str {
    match state {
        LinkState::Up => "link_up",
        LinkState::Down => "link_down",
    }
}
