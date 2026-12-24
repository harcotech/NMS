//! Satu siklus polling untuk satu perangkat.

use std::time::{Duration, Instant};

use nms_shared::crypto::SecretCipher;
use nms_shared::snmp::{InterfaceSample, Policy, Session, SnmpError, SystemInfo};
use nms_shared::{AppError, credentials};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;

use crate::rate::Previous;
use crate::rules::Rules;
use crate::store;

/// Batas keras agar satu perangkat tidak menahan slot polling selamanya.
const SYSTEM_DEADLINE: Duration = Duration::from_secs(30);
const INTERFACES_DEADLINE: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Poller {
    pub db: PgPool,
    pub cipher: SecretCipher,
    pub policy: Policy,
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

#[derive(Default)]
pub struct DeviceState {
    endpoint: Option<Endpoint>,
    session: Option<Session>,
    pub previous: Option<Previous>,
}

pub struct Reading {
    pub at: Instant,
    pub rtt: Duration,
    pub system: SystemInfo,
    /// `None`: perangkat menjawab, tetapi tabel interface-nya gagal dibaca.
    pub interfaces: Option<Vec<InterfaceSample>>,
}

impl Poller {
    pub async fn poll(&self, target: &Target, state: &mut DeviceState, rules: &Rules) {
        if state.endpoint.as_ref() != Some(&target.endpoint) {
            *state = DeviceState {
                endpoint: Some(target.endpoint.clone()),
                ..DeviceState::default()
            };
        }
        let reading = match self.read(target, state).await {
            Ok(reading) => reading,
            // Masalah di sisi kita, bukan di perangkat: jangan laporkan perangkat down.
            Err(error) => {
                tracing::error!(device = %target.id, %error, "polling dibatalkan");
                return;
            }
        };
        if let Err(error) = &reading {
            tracing::warn!(device = %target.id, %error, "perangkat tidak terbaca");
            state.session = None;
        }
        if let Err(error) = store::save(&self.db, target, state, reading.ok(), rules).await {
            tracing::error!(device = %target.id, %error, "hasil polling gagal disimpan");
        }
    }

    async fn read(
        &self,
        target: &Target,
        state: &mut DeviceState,
    ) -> Result<Result<Reading, SnmpError>, AppError> {
        let credentials = match state.session {
            Some(_) => None,
            None => Some(credentials::load(&self.db, &self.cipher, target.id).await?),
        };
        let port = u16::try_from(target.endpoint.snmp_port)
            .map_err(|_| AppError::Inconsistent("port SNMP di luar rentang"))?;
        let system = timeout(SYSTEM_DEADLINE, async {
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
        .await
        .unwrap_or(Err(SnmpError::Timeout));
        let (session, system, rtt) = match system {
            Ok(done) => done,
            Err(error) => return Ok(Err(error)),
        };
        let at = Instant::now();
        let interfaces = timeout(INTERFACES_DEADLINE, session.interfaces())
            .await
            .unwrap_or(Err(SnmpError::Timeout))
            .inspect_err(|error| {
                tracing::warn!(device = %target.id, %error, "tabel interface gagal dibaca");
            })
            .ok();
        state.session = Some(session);
        Ok(Ok(Reading {
            at,
            rtt,
            system,
            interfaces,
        }))
    }
}
