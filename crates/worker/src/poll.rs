//! Satu siklus polling untuk satu perangkat.

use std::future::Future;
use std::time::{Duration, Instant};

use nms_shared::crypto::SecretCipher;
use nms_shared::snmp::addresses::Addresses;
use nms_shared::snmp::health::{Health, Heat};
use nms_shared::snmp::onu::Onu;
use nms_shared::snmp::optics::Optics;
use nms_shared::snmp::{InterfaceSample, Policy, Session, SnmpError, SystemInfo};
use nms_shared::timezone::AppTimezone;
use nms_shared::{AppError, credentials};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;

use crate::rate::Previous;
use crate::rules::Rules;
use crate::{addresses, store};

/// Batas keras agar satu perangkat tidak menahan slot polling selamanya. Untuk interval pendek, batasnya
/// mengikuti interval; lihat `Target::share`.
const SYSTEM_DEADLINE: Duration = Duration::from_secs(30);
const INTERFACES_DEADLINE: Duration = Duration::from_secs(60);
/// Redaman berubah pelan, dan tabel sensornya bisa besar.
const OPTICS_EVERY: Duration = Duration::from_secs(300);
const OPTICS_SLACK: Duration = Duration::from_secs(30);
const ADDRESSES_EVERY: Duration = Duration::from_secs(300);
const ADDRESSES_DEADLINE: Duration = Duration::from_secs(15);
const ONUS_DEADLINE: Duration = Duration::from_secs(15);
const HEALTH_DEADLINE: Duration = Duration::from_secs(10);
/// Perangkat yang tidak menjawab tabel CPU dan RAM tidak ditanya di setiap polling, supaya jatah waktunya tidak habis.
const HEALTH_RETRY: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub struct Poller {
    pub db: PgPool,
    pub cipher: SecretCipher,
    pub policy: Policy,
    pub zone: AppTimezone,
}

/// Tujuan polling. Berubah salah satunya berarti sesi dan pembacaan lama tidak berlaku.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Endpoint {
    pub hostname_or_ip: String,
    pub snmp_port: i32,
    pub credentials_updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Target {
    pub id: Uuid,
    pub name: String,
    pub poll_interval_sec: i32,
    #[sqlx(flatten)]
    pub endpoint: Endpoint,
}

impl Endpoint {
    pub fn port(&self) -> Result<u16, AppError> {
        u16::try_from(self.snmp_port)
            .map_err(|_| AppError::Inconsistent("port SNMP di luar rentang"))
    }
}

macro_rules! select_target {
    ($tail:literal) => {
        concat!(
            "SELECT d.id, d.name, d.poll_interval_sec, d.hostname_or_ip, d.snmp_port,
                    c.updated_at AS credentials_updated_at
             FROM devices d JOIN device_snmp_credentials c ON c.device_id = d.id
             WHERE d.enabled ",
            $tail
        )
    };
}

impl Target {
    pub fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.poll_interval_sec.unsigned_abs().max(1)))
    }

    /// Sekian persen dari interval polling.
    fn share(&self, percent: u32) -> Duration {
        self.interval() * percent / 100
    }

    pub async fn all(db: &PgPool) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as(select_target!("")).fetch_all(db).await
    }

    pub async fn find(db: &PgPool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as(select_target!("AND d.id = $1"))
            .bind(id)
            .fetch_optional(db)
            .await
    }
}

#[derive(Default)]
pub struct DeviceState {
    endpoint: Option<Endpoint>,
    session: Option<Session>,
    pub previous: Option<Previous>,
    optics_due: Option<Instant>,
    /// Dari tabel sensor yang sama dengan redaman, jadi umurnya paling lama `OPTICS_EVERY`.
    heat: Option<Heat>,
    health_retry: Option<Instant>,
    addresses_due: Option<Instant>,
}

pub struct Reading {
    pub at: Instant,
    pub rtt: Duration,
    pub system: SystemInfo,
    /// `None`: perangkat menjawab, tetapi tabel interface-nya gagal dibaca.
    pub interfaces: Option<Vec<InterfaceSample>>,
    /// `None`: gagal dibaca. Kosong: perangkat ini tidak melaporkan ONU.
    pub onus: Option<Vec<Onu>>,
    /// Sebelum tabel interface mulai dibaca.
    pub status_at: OffsetDateTime,
    /// `None`: belum waktunya dibaca, atau gagal.
    pub optics: Option<Vec<Optics>>,
    /// `None`: gagal dibaca.
    pub health: Option<Health>,
    /// `None`: belum waktunya dibaca, tidak ada yang didokumentasikan, atau gagal.
    pub addresses: Option<Addresses>,
}

impl Poller {
    pub async fn poll(&self, target: &Target, state: &mut DeviceState, rules: &Rules) {
        let (start, started) = (Instant::now(), OffsetDateTime::now_utc());
        if state.endpoint.as_ref() != Some(&target.endpoint) {
            *state = DeviceState {
                endpoint: Some(target.endpoint.clone()),
                ..DeviceState::default()
            };
        }
        let reading = match self.read(target, state, start).await {
            Ok(reading) => reading,
            // Masalah di sisi kita, bukan di perangkat: jangan laporkan perangkat down.
            Err(error) => {
                tracing::error!(device = %target.id, %error, "polling dibatalkan");
                return;
            }
        };
        if reading.is_err() {
            state.session = None;
        }
        let reading = reading.ok();
        if let Err(error) =
            store::save(&self.db, target, state, reading, rules, &self.zone, started).await
        {
            tracing::error!(device = %target.id, %error, "hasil polling gagal disimpan");
        }
    }

    async fn read(
        &self,
        target: &Target,
        state: &mut DeviceState,
        start: Instant,
    ) -> Result<Result<Reading, SnmpError>, AppError> {
        let credentials = match state.session {
            Some(_) => None,
            None => Some(credentials::load(&self.db, &self.cipher, target.id).await?),
        };
        let port = target.endpoint.port()?;
        // Selesai sebelum jadwal berikutnya, dengan sisa waktu untuk menyimpan hasilnya.
        let left = |percent| target.share(percent).saturating_sub(start.elapsed());
        let limit = SYSTEM_DEADLINE.min(left(80));
        let system = bounded(target.id, "sistem", limit, async {
            let session = match (state.session.take(), credentials) {
                (None, Some(credentials)) => {
                    let host = &target.endpoint.hostname_or_ip;
                    Session::connect(host, port, &credentials, self.policy).await?
                }
                (Some(session), _) => session,
                (None, None) => return Err(SnmpError::Protocol("sesi tidak ada".into())),
            };
            let start = Instant::now();
            let system = session.system().await?;
            Ok((session, system, start.elapsed()))
        })
        .await;
        let (session, system, rtt) = match system {
            Ok(done) => done,
            Err(error) => return Ok(Err(error)),
        };
        let at = Instant::now();
        let status_at = OffsetDateTime::now_utc();
        let limit = INTERFACES_DEADLINE.min(left(80));
        let interfaces = bounded(target.id, "tabel interface", limit, session.interfaces())
            .await
            .ok();
        let object_id = system.object_id.as_deref();
        let (interfaces, onus) = match interfaces {
            Some(read) if read.onus.is_empty() => {
                let limit = ONUS_DEADLINE.min(left(85));
                let work = session.vendor_onus(object_id, &read.ports);
                let onus = bounded(target.id, "data ONU", limit, work).await.ok();
                (Some(read.ports), onus)
            }
            Some(read) => (Some(read.ports), Some(read.onus)),
            None => (None, None),
        };
        let mut health = None;
        if state.health_retry.is_none_or(|retry| retry <= at) {
            let limit = HEALTH_DEADLINE.min(left(90));
            let work = session.health(object_id);
            health = bounded(target.id, "CPU, RAM, dan suhu", limit, work)
                .await
                .ok();
            state.health_retry = health.is_none().then(|| at + HEALTH_RETRY);
        }
        let mut addresses = None;
        let mut optics = None;
        if let Some(ports) = &interfaces
            // Tanpa kelonggaran, selisih sepersekian detik menundanya satu interval penuh.
            && state
                .optics_due
                .is_none_or(|due| due <= at + OPTICS_SLACK.min(target.interval() / 2))
        {
            state.optics_due = Some(at + OPTICS_EVERY);
            let limit = INTERFACES_DEADLINE.min(left(95));
            let work = session.sensors(object_id, ports);
            // Gagal dibaca: suhu lama tidak dipakai lagi.
            state.heat = None;
            if let Ok(sensors) = bounded(target.id, "data SFP", limit, work).await {
                state.heat = sensors.heat;
                optics = Some(sensors.optics);
            }
        // Tidak di polling yang sama dengan redaman, yang bisa menghabiskan jatah waktunya.
        } else if state
            .addresses_due
            .is_none_or(|due| due <= at + OPTICS_SLACK.min(target.interval() / 2))
        {
            state.addresses_due = Some(at + ADDRESSES_EVERY);
            let networks = addresses::networks(&self.db).await?;
            if !networks.is_empty() {
                let limit = ADDRESSES_DEADLINE.min(left(95));
                let work = session.addresses(&networks);
                addresses = bounded(target.id, "alamat IP", limit, work).await.ok();
            }
        }
        if let Some(health) = &mut health
            && health.temperature.is_none()
        {
            health.temperature.clone_from(&state.heat);
        }
        state.session = Some(session);
        Ok(Ok(Reading {
            at,
            rtt,
            system,
            interfaces,
            onus,
            status_at,
            optics,
            health,
            addresses,
        }))
    }
}

/// Kegagalan dicatat beserta lama dan sebabnya: `deadline` berarti jatah waktu polling habis, mis. karena
/// tabelnya besar atau jawabannya lambat; `snmp` berarti galat atau timeout dari permintaan SNMP itu sendiri.
async fn bounded<T>(
    device: Uuid,
    step: &'static str,
    limit: Duration,
    work: impl Future<Output = Result<T, SnmpError>>,
) -> Result<T, SnmpError> {
    let start = Instant::now();
    let done = timeout(limit, work).await;
    let cause = if done.is_err() { "deadline" } else { "snmp" };
    done.unwrap_or(Err(SnmpError::Timeout)).inspect_err(|error| {
        let (elapsed_ms, limit_ms) = (start.elapsed().as_millis(), limit.as_millis());
        tracing::warn!(%device, step, cause, elapsed_ms, limit_ms, %error, "pembacaan SNMP gagal");
    })
}
