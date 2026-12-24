//! Agen SNMP uji di atas `async_snmp::agent`, berjalan di runtime/thread sendiri
//! supaya pengukuran blocking pada sisi klien tidak tercampur kerja agen.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use async_snmp::agent::Agent;
use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, OidTable, RequestContext,
};
use async_snmp::v3::{AuthoritativeEngine, PersistedAuthoritativeEngine};
use async_snmp::{ListenerSource, Oid, UsmConfig, UsmUserEntry, Value, VarBind, oid};

use crate::client::V3Cred;
use crate::{BoxError, Row, Val};

pub const COMMUNITY: &str = "public";
pub const INTERFACES: u32 = 200;
/// Gauge32 di tengah dua INTEGER; `net::legacy_type_proxy` mengubahnya jadi UInteger32.
pub const LEGACY_SUBTREE: [u32; 8] = [1, 3, 6, 1, 4, 1, 99999, 9];
const ENGINE_ID: &[u8] = b"nms-spike-engine";

struct TableHandler(OidTable<Value>);

impl MibHandler for TableHandler {
    fn get<'a>(
        &'a self,
        _ctx: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            Ok(self
                .0
                .get(oid)
                .cloned()
                .map_or(GetResult::NoSuchObject, GetResult::Value))
        })
    }

    fn get_next<'a>(
        &'a self,
        _ctx: &'a RequestContext,
        prefix: &'a Oid,
        after: &'a Oid,
        before: Option<&'a Oid>,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            let cursor = if after < prefix { prefix } else { after };
            Ok(self
                .0
                .get_next(cursor)
                .filter(|(o, _)| o.starts_with(prefix) && before.is_none_or(|b| *o < b))
                .map_or(GetNextResult::EndOfMibView, |(o, v)| {
                    GetNextResult::Value(VarBind::new(o.clone(), v.clone()))
                }))
        })
    }
}

fn table() -> OidTable<Value> {
    let mut rows: Vec<(Vec<u32>, Value)> = vec![
        (vec![1, 1, 0], Value::OctetString("NMS spike switch".into())),
        (
            vec![1, 2, 0],
            Value::ObjectIdentifier(oid!(1, 3, 6, 1, 4, 1, 99999)),
        ),
        (vec![1, 3, 0], Value::TimeTicks(123_456)),
        (vec![1, 4, 0], Value::OctetString("noc".into())),
        (vec![1, 5, 0], Value::OctetString("SW-01".into())),
        (vec![1, 6, 0], Value::OctetString("rack 1".into())),
    ];
    for i in 1..=INTERFACES {
        let int = |v: u32| Value::Integer(i32::try_from(v).unwrap_or(i32::MAX));
        for (col, value) in [
            (1, int(i)),
            (2, Value::OctetString(format!("port{i}").into())),
            (3, int(6)),
            (5, Value::Gauge32(u32::MAX)),
            (7, int(1)),
            (8, int(1 + i % 2)),
            (10, Value::Counter32(i * 1000)),
            (14, Value::Counter32(i)),
        ] {
            rows.push((vec![2, 2, 1, col, i], value));
        }
        // Counter64 sengaja melewati batas 32-bit.
        let big = (1u64 << 40) + u64::from(i);
        for (col, value) in [
            (1, Value::OctetString(format!("Gi0/{i}").into())),
            (6, Value::Counter64(big)),
            (10, Value::Counter64(u64::MAX - u64::from(i))),
            (15, Value::Gauge32(10_000)),
            (18, Value::OctetString(format!("uplink {i}").into())),
        ] {
            rows.push((vec![31, 1, 1, 1, col, i], value));
        }
    }
    let mib2 = rows.into_iter().map(|(suffix, value)| {
        let mut full = vec![1, 3, 6, 1, 2, 1];
        full.extend(suffix);
        (Oid::from(full.as_slice()), value)
    });
    let legacy = [Value::Integer(1), Value::Gauge32(2), Value::Integer(3)]
        .into_iter()
        .zip(1u32..)
        .map(|(value, n)| {
            let mut full = LEGACY_SUBTREE.to_vec();
            full.extend([n, 0]);
            (Oid::from(full.as_slice()), value)
        });
    mib2.chain(legacy).collect()
}

/// Isi agen di bawah `root`, sebagai pembanding hasil WALK.
pub fn expected(root: &[u32]) -> Vec<Row> {
    table()
        .iter()
        .filter(|(oid, _)| oid.as_ref().starts_with(root))
        .map(|(oid, value)| (oid.as_ref().to_vec(), normalize(value)))
        .collect()
}

pub fn normalize(value: &Value) -> Val {
    match value {
        Value::Integer(v) => Val::Int(i64::from(*v)),
        Value::OctetString(v) => Val::Bytes(v.to_vec()),
        Value::ObjectIdentifier(v) => Val::Oid(v.as_ref().to_vec()),
        Value::Counter32(v) => Val::Counter32(*v),
        Value::Gauge32(v) => Val::Gauge32(*v),
        Value::TimeTicks(v) => Val::Ticks(*v),
        Value::Counter64(v) => Val::Counter64(*v),
        Value::NoSuchObject | Value::NoSuchInstance => Val::Missing,
        Value::EndOfMibView => Val::EndOfMib,
        other => Val::Other(format!("{other:?}")),
    }
}

pub struct TestAgent {
    pub addr: SocketAddr,
    runtime: Option<tokio::runtime::Runtime>,
}

impl TestAgent {
    /// Jalankan agen. `port` 0 memilih port bebas; `boots` meniru snmpEngineBoots.
    pub fn start(port: u16, boots: u32) -> Result<Self, BoxError> {
        std::thread::spawn(move || Self::start_blocking(port, boots))
            .join()
            .map_err(|_| "thread agen panic")?
    }

    fn start_blocking(port: u16, boots: u32) -> Result<Self, BoxError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let addr = runtime.block_on(async move {
            let ok = |_: &PersistedAuthoritativeEngine| Ok::<(), Infallible>(());
            let engine = if boots <= 1 {
                AuthoritativeEngine::install(ENGINE_ID.to_vec(), ok)?
            } else {
                let previous = PersistedAuthoritativeEngine::new(ENGINE_ID.to_vec(), boots - 1)?;
                AuthoritativeEngine::restart(previous, ok)?
            };
            let handler = Arc::new(TableHandler(table()));
            let mut builder = Agent::builder()
                .listener(ListenerSource::udp(format!("127.0.0.1:{port}")))
                .community(COMMUNITY.as_bytes())
                .authoritative_engine(engine)
                .read_handler(oid!(1, 3, 6, 1, 2, 1), handler.clone())
                .read_handler(oid!(1, 3, 6, 1, 4, 1, 99999), handler)
                .allow_all_access();
            for cred in V3Cred::ALL {
                let (auth, privacy) = cred.async_snmp();
                let keys = UsmConfig::new(cred.user())
                    .auth_priv(auth, V3Cred::AUTH_PASS, privacy, V3Cred::PRIV_PASS)?
                    .provision_localized_keys(ENGINE_ID.to_vec())?;
                builder = builder.usm_user(UsmUserEntry::localized(cred.user(), keys));
            }
            let running = builder.spawn().await?;
            let addr = running
                .agent()
                .bound_addresses()
                .first()
                .ok_or("agen tidak punya listener")?
                .local_addr;
            // Agen hidup selama task ini hidup, yaitu sampai runtime dimatikan.
            tokio::spawn(running.join());
            Ok::<_, BoxError>(addr)
        })?;
        Ok(Self {
            addr,
            runtime: Some(runtime),
        })
    }
}

impl Drop for TestAgent {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            // Runtime tidak boleh ditutup dari konteks async, jadi lewat thread lain.
            let _ =
                std::thread::spawn(move || runtime.shutdown_timeout(Duration::from_secs(2))).join();
        }
    }
}
