//! Penerima SNMP trap dan inform. Trap hanya diterima dari alamat perangkat yang terdaftar, dengan
//! kredensial SNMP milik perangkat itu.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, PoisonError, RwLock};

use async_snmp::notification::{
    NotificationAdmissionDecision, NotificationAdmissionInfo, NotificationControl,
    RunningNotificationReceiver, oids,
};
use async_snmp::v3::PersistedAuthoritativeEngine;
use async_snmp::{
    AuthoritativeEngine, ListenerSource, Notification, NotificationReceiver,
    NotificationRoleConfig, SecurityLevel as WireLevel, UsmSecurityContext, UsmUser, UsmUserEntry,
    Value, VarBind, oid,
};
use secrecy::ExposeSecret;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{Credentials, SnmpError, V3Security, clean_text};
use crate::AppError;

const MAX_ENGINES: usize = 1024;
const MAX_SUMMARY: usize = 2000;

/// Perangkat yang boleh mengirim trap dari satu alamat IP.
#[derive(Clone)]
pub struct Sender {
    pub device_id: Uuid,
    pub credentials: Credentials,
}

pub type Senders = HashMap<IpAddr, Vec<Sender>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapKind {
    LinkDown,
    LinkUp,
    Other,
}

#[derive(Debug, Clone)]
pub struct Trap {
    pub device_id: Uuid,
    pub source: IpAddr,
    pub kind: TrapKind,
    pub if_index: Option<i32>,
    /// OID trap dan isinya, untuk log.
    pub summary: String,
    pub received_at: OffsetDateTime,
}

/// Identitas mesin SNMPv3 yang boots-nya sudah dinaikkan di database.
pub struct Engine {
    id: Vec<u8>,
    boots: i32,
}

impl Engine {
    pub async fn start(db: &PgPool) -> Result<Self, AppError> {
        let fresh = async_snmp::generate_engine_id()
            .map_err(|_| AppError::Inconsistent("identitas SNMPv3 gagal dibuat"))?;
        let (id, boots) = sqlx::query_as(
            "INSERT INTO snmp_engine (engine_id, boots) VALUES ($1, 1)
             ON CONFLICT (singleton) DO UPDATE SET boots = snmp_engine.boots + 1
             RETURNING engine_id, boots",
        )
        .bind(fresh.to_vec())
        .fetch_one(db)
        .await?;
        Ok(Self { id, boots })
    }

    fn open(self) -> Result<AuthoritativeEngine, Box<async_snmp::Error>> {
        let boots = u32::try_from(self.boots).unwrap_or(u32::MAX);
        // Nilai awal sudah tersimpan. Pustaka baru meminta nilai lain setelah 68 tahun tanpa restart.
        let saved = move |state: &PersistedAuthoritativeEngine| {
            if state.engine_boots() == boots {
                Ok(())
            } else {
                Err("boots berubah; mulai ulang collector")
            }
        };
        if boots <= 1 {
            AuthoritativeEngine::install(self.id, saved)
        } else {
            AuthoritativeEngine::restart(
                PersistedAuthoritativeEngine::new(self.id, boots - 1)?,
                saved,
            )
        }
    }
}

/// Mengganti daftar pengirim tanpa menghentikan penerima.
#[derive(Clone)]
pub struct Registry {
    senders: Arc<RwLock<Arc<Senders>>>,
    users: UsmSecurityContext,
    rejected: Arc<AtomicU64>,
}

impl Registry {
    fn current(&self) -> Arc<Senders> {
        Arc::clone(&self.senders.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Derivasi kunci v3 berat; panggil dari `spawn_blocking`. Mengembalikan username v3 yang dipakai
    /// beberapa perangkat dengan password berbeda: hanya satu password yang bisa diterima.
    pub fn replace(&self, senders: Senders) -> Result<Vec<String>, SnmpError> {
        let mut chosen: HashMap<&str, &V3Security> = HashMap::new();
        let mut conflicts = HashSet::new();
        for sender in senders.values().flatten() {
            if let Credentials::V3 { username, security } = &sender.credentials {
                let first = *chosen.entry(username).or_insert(security);
                if !same(first, security) {
                    conflicts.insert(username.clone());
                }
            }
        }
        let users = chosen
            .into_iter()
            .map(|(name, security)| user(name, security).map(UsmUserEntry::new))
            .collect::<Result<Vec<_>, _>>()?;
        self.users.replace_users(users)?;
        *self.senders.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(senders);
        Ok(conflicts.into_iter().collect())
    }

    /// Trap yang lolos parsing tetapi pengirim atau kredensialnya tidak cocok.
    pub fn rejected(&self) -> u64 {
        self.rejected.load(Relaxed)
    }

    fn admit(&self, info: &NotificationAdmissionInfo<'_>) -> NotificationAdmissionDecision {
        let claim = match (info.community, info.username, info.security_level) {
            (Some(community), ..) => Claim::Community(community.as_bytes()),
            (None, Some(name), Some(level)) => Claim::User(name, level),
            _ => return NotificationAdmissionDecision::Reject,
        };
        let peer = info.receive_info.peer_addr().ip().to_canonical();
        if identify(&self.current(), peer, &claim).is_some() {
            return NotificationAdmissionDecision::Admit;
        }
        self.rejected.fetch_add(1, Relaxed);
        tracing::debug!(%peer, "trap ditolak: pengirim atau kredensial tidak cocok");
        NotificationAdmissionDecision::Reject
    }
}

enum Claim<'a> {
    Community(&'a [u8]),
    User(&'a [u8], WireLevel),
}

fn identify(senders: &Senders, peer: IpAddr, claim: &Claim<'_>) -> Option<Uuid> {
    senders
        .get(&peer)?
        .iter()
        .find(|sender| match (&sender.credentials, claim) {
            (Credentials::V2c { community }, Claim::Community(given)) => {
                async_snmp::Community::from(community.expose_secret().as_bytes().to_vec())
                    .matches(given)
            }
            (Credentials::V3 { username, security }, Claim::User(name, level)) => {
                // Trap dengan pengamanan lebih rendah dari yang diatur berarti bisa dipalsukan.
                username.as_bytes() == *name && *level >= required(security)
            }
            _ => false,
        })
        .map(|sender| sender.device_id)
}

fn required(security: &V3Security) -> WireLevel {
    match security {
        V3Security::NoAuthNoPriv => WireLevel::NoAuthNoPriv,
        V3Security::AuthNoPriv(_) => WireLevel::AuthNoPriv,
        V3Security::AuthPriv(..) => WireLevel::AuthPriv,
    }
}

fn same(a: &V3Security, b: &V3Security) -> bool {
    fn key<P: PartialEq>(a: &super::Key<P>, b: &super::Key<P>) -> bool {
        a.protocol == b.protocol && a.password.expose_secret() == b.password.expose_secret()
    }
    match (a, b) {
        (V3Security::NoAuthNoPriv, V3Security::NoAuthNoPriv) => true,
        (V3Security::AuthNoPriv(a), V3Security::AuthNoPriv(b)) => key(a, b),
        (V3Security::AuthPriv(a, x), V3Security::AuthPriv(b, y)) => key(a, b) && key(x, y),
        _ => false,
    }
}

fn user(name: &str, security: &V3Security) -> Result<UsmUser, SnmpError> {
    let user = UsmUser::new(name.to_owned());
    match security {
        V3Security::NoAuthNoPriv => return Ok(user),
        V3Security::AuthNoPriv(auth) => {
            user.auth(auth.protocol.into(), auth.password.expose_secret())
        }
        V3Security::AuthPriv(auth, privacy) => user.auth_priv(
            auth.protocol.into(),
            auth.password.expose_secret(),
            privacy.protocol.into(),
            privacy.password.expose_secret(),
        ),
    }
    .map_err(|e| SnmpError::InvalidCredentials(e.to_string()))
}

pub struct TrapReceiver {
    receiver: RunningNotificationReceiver,
    registry: Registry,
}

impl TrapReceiver {
    /// Belum menerima apa pun sampai `registry().replace` dipanggil.
    pub async fn bind(address: SocketAddr, engine: Engine) -> Result<Self, SnmpError> {
        let registry = Registry {
            senders: Arc::default(),
            users: UsmSecurityContext::with_trap_engine_discovery([], MAX_ENGINES)?,
            rejected: Arc::default(),
        };
        let policy = registry.clone();
        let role = NotificationRoleConfig::new()
            .queue_capacity(1024)
            .admission_policy(move |info| policy.admit(info));
        let receiver = NotificationReceiver::builder()
            .listener(ListenerSource::udp(address.to_string()))
            .role(role)
            .security_context(registry.users.clone())
            .authoritative_engine(engine.open()?)
            .spawn()
            .await?;
        Ok(Self { receiver, registry })
    }

    pub fn registry(&self) -> Registry {
        self.registry.clone()
    }

    pub fn control(&self) -> NotificationControl {
        self.receiver.control()
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.receiver
            .bound_addresses()
            .first()
            .map(|b| b.local_addr)
    }

    /// `None` berarti penerima berhenti.
    pub async fn recv(&mut self) -> Option<Trap> {
        loop {
            let received = self.receiver.recv().await?;
            let source = received.receive_info.peer_addr().ip().to_canonical();
            let claim = match &received.notification {
                Notification::TrapV1 { community, .. }
                | Notification::TrapV2c { community, .. }
                | Notification::InformV2c { community, .. } => {
                    Claim::Community(community.as_bytes())
                }
                Notification::TrapV3 {
                    username,
                    security_level,
                    ..
                }
                | Notification::InformV3 {
                    username,
                    security_level,
                    ..
                } => Claim::User(username, *security_level),
            };
            // Kosong bila perangkat dihapus di antara penerimaan dan baris ini.
            let Some(device_id) = identify(&self.registry.current(), source, &claim) else {
                continue;
            };
            let waited = received.receive_info.received_at().elapsed();
            return Some(read(
                &received.notification,
                device_id,
                source,
                OffsetDateTime::now_utc() - waited,
            ));
        }
    }
}

fn read(trap: &Notification, device_id: Uuid, source: IpAddr, received_at: OffsetDateTime) -> Trap {
    let id = trap.trap_oid().ok();
    let kind = match &id {
        Some(id) if *id == oids::link_down() => TrapKind::LinkDown,
        Some(id) if *id == oids::link_up() => TrapKind::LinkUp,
        _ => TrapKind::Other,
    };
    let column = oid!(1, 3, 6, 1, 2, 1, 2, 2, 1, 1);
    let if_index = trap.varbinds().iter().find_map(|vb| match vb.value {
        Value::Integer(index) if index > 0 && vb.oid.starts_with(&column) => Some(index),
        _ => None,
    });
    let label = match kind {
        TrapKind::LinkDown => "linkDown".to_owned(),
        TrapKind::LinkUp => "linkUp".to_owned(),
        TrapKind::Other => id.map_or_else(|| "trap tanpa OID".into(), |id| id.to_string()),
    };
    Trap {
        device_id,
        source,
        kind,
        if_index,
        summary: summarize(label, trap.varbinds()),
        received_at,
    }
}

fn summarize(label: String, varbinds: &[VarBind]) -> String {
    let mut summary = label;
    for vb in varbinds {
        if summary.len() > MAX_SUMMARY {
            break;
        }
        let value = match &vb.value {
            Value::OctetString(bytes) => clean_text(bytes),
            other => other.to_string(),
        };
        let _ = write!(summary, " {}={value}", vb.oid);
    }
    // Satu varbind saja bisa jauh lebih panjang dari batasnya.
    summary.truncate(summary.floor_char_boundary(MAX_SUMMARY));
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_varbind_is_cut_at_a_character_boundary() {
        // Karakter 3 byte, sehingga batasnya jatuh di tengah karakter.
        let text = "€".repeat(3100);
        assert!(text.len() > 9000);
        let id = oid!(1, 3, 6, 1, 4, 1, 9, 1);
        let varbinds = [
            VarBind::new(id.clone(), Value::Integer(7)),
            VarBind::new(id, Value::OctetString(text.into())),
        ];
        let summary = summarize("linkDown".into(), &varbinds);
        assert!(
            summary.starts_with("linkDown 1.3.6.1.4.1.9.1=7 "),
            "{summary}"
        );
        assert!((MAX_SUMMARY - 2..=MAX_SUMMARY).contains(&summary.len()));
        assert!(summary.ends_with('€'));
    }
}
