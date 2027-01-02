//! Agen SNMP tiruan dan perangkat uji.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_snmp::agent::Agent;
use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, RequestContext,
};
use async_snmp::{ListenerSource, Oid, Value, VarBind, oid};
use nms_shared::credentials;
use nms_shared::crypto::SecretCipher;
use nms_shared::snmp::{Credentials, Policy};
use nms_shared::timezone::AppTimezone;
use nms_worker::poll::Poller;
use sqlx::PgPool;
use uuid::Uuid;

pub type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

/// Awalan OID yang dijawab lambat, dan lamanya per nilai.
type Slow = (Vec<u32>, Duration);

#[derive(Clone, Default)]
pub struct Mib(
    Arc<Mutex<BTreeMap<Vec<u32>, Value>>>,
    /// Tabel interface hanya dijawab lewat GETNEXT dan GETBULK, seperti sebagian OLT.
    pub Arc<AtomicBool>,
    /// Tabel yang dijawab lambat.
    Arc<Mutex<Option<Slow>>>,
);

impl Mib {
    /// Dua interface 1 Gbps; yang pertama punya counter 64-bit, yang kedua hanya 32-bit.
    pub fn switch() -> Self {
        let mib = Self::default();
        mib.set(&[1, 1, 0], Value::OctetString("Switch uji".into()));
        mib.set(&[1, 3, 0], Value::TimeTicks(1000));
        mib.set(&[1, 5, 0], Value::OctetString("SW-01".into()));
        for i in 1..=2 {
            mib.set(
                &[2, 2, 1, 2, i],
                Value::OctetString(format!("port {i}").into()),
            );
            mib.set(&[2, 2, 1, 5, i], Value::Gauge32(1_000_000_000));
            mib.set(
                &[2, 2, 1, 6, i],
                Value::OctetString(vec![0, 1, 2, 3, 4, 5].into()),
            );
            mib.set(&[2, 2, 1, 7, i], Value::Integer(1));
            mib.set(&[2, 2, 1, 8, i], Value::Integer(1));
            mib.set(&[2, 2, 1, 10, i], Value::Counter32(1000));
            mib.set(&[2, 2, 1, 16, i], Value::Counter32(1000));
            mib.set(&[2, 2, 1, 14, i], Value::Counter32(0));
        }
        mib.set(&[31, 1, 1, 1, 1, 1], Value::OctetString("Gi0/1".into()));
        mib.set(
            &[31, 1, 1, 1, 6, 1],
            Value::Counter64(u64::MAX - 1_000_000_000_000),
        );
        mib.set(&[31, 1, 1, 1, 10, 1], Value::Counter64(0));
        mib
    }

    /// OID di bawah mib-2.
    pub fn set(&self, suffix: &[u32], value: Value) {
        self.put(&[&[2, 1], suffix].concat(), value);
    }

    /// Hapus semua kolom IF-MIB untuk satu ifIndex, seperti interface yang dibuang perangkat.
    pub fn remove_port(&self, index: u32) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|oid, _| {
                let table = oid.starts_with(&[1, 3, 6, 1, 2, 1, 2, 2])
                    || oid.starts_with(&[1, 3, 6, 1, 2, 1, 31]);
                !(table && oid.last() == Some(&index))
            });
    }

    /// Perangkat yang mengambil tiap nilai di tabel ini dari modulnya, seperti SFP di sebagian switch.
    pub fn slow_down(&self, suffix: &[u32], per_value: Duration) {
        let root = [&[1, 3, 6, 1], suffix].concat();
        *self.2.lock().unwrap_or_else(PoisonError::into_inner) = Some((root, per_value));
    }

    fn delay(&self, oid: &[u32]) -> Duration {
        let slow = self.2.lock().unwrap_or_else(PoisonError::into_inner);
        slow.as_ref()
            .filter(|(root, _)| oid.starts_with(root))
            .map_or(Duration::ZERO, |(_, delay)| *delay)
    }

    /// OID di bawah 1.3.6.1.
    pub fn put(&self, suffix: &[u32], value: Value) {
        let key = [&[1, 3, 6, 1], suffix].concat();
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, value);
    }
}

/// `sleep` tetap menunggu satu detak jam walau lamanya nol, sehingga semua jawaban ikut lambat.
async fn wait(delay: Duration) {
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
}

impl MibHandler for Mib {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        let walk_only =
            self.1.load(Ordering::Relaxed) && oid.as_ref().starts_with(&[1, 3, 6, 1, 2, 1, 2, 2]);
        let map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = map
            .get(oid.as_ref())
            .filter(|_| !walk_only)
            .cloned()
            .map_or(GetResult::NoSuchObject, GetResult::Value);
        let delay = self.delay(oid.as_ref());
        Box::pin(async move {
            wait(delay).await;
            Ok(found)
        })
    }

    fn get_next<'a>(
        &'a self,
        _: &'a RequestContext,
        prefix: &'a Oid,
        after: &'a Oid,
        before: Option<&'a Oid>,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        let map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let cursor = after.as_ref().max(prefix.as_ref()).to_vec();
        let found = map
            .range((
                std::ops::Bound::Excluded(cursor),
                std::ops::Bound::Unbounded,
            ))
            .next()
            .map(|(k, v)| (Oid::from(k.as_slice()), v.clone()))
            .filter(|(o, _)| o.starts_with(prefix) && before.is_none_or(|b| o < b));
        let delay = found
            .as_ref()
            .map_or(Duration::ZERO, |(o, _)| self.delay(o.as_ref()));
        let found = found.map_or(GetNextResult::EndOfMibView, |(o, v)| {
            GetNextResult::Value(VarBind::new(o, v))
        });
        Box::pin(async move {
            wait(delay).await;
            Ok(found)
        })
    }
}

/// Agen berhenti saat `Running` di-drop.
pub struct Running {
    pub port: u16,
    _runtime: Runtime,
}

struct Runtime(Option<tokio::runtime::Runtime>);

impl Drop for Runtime {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

pub fn agent(mib: &Mib, port: u16) -> AnyResult<Running> {
    let mib = Arc::new(mib.clone());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let (send, receive) = std::sync::mpsc::channel();
    runtime.spawn(async move {
        let running = Agent::builder()
            .listener(ListenerSource::udp(format!("127.0.0.1:{port}")))
            .community(b"public")
            .read_handler(oid!(1, 3, 6, 1), mib)
            .allow_all_access()
            .spawn()
            .await;
        match running {
            Ok(running) => {
                let port = running
                    .agent()
                    .bound_addresses()
                    .first()
                    .map(|a| a.local_addr.port());
                let _ = send.send(port.ok_or_else(|| "agen tanpa listener".to_owned()));
                let _ = running.join().await;
            }
            Err(error) => {
                let _ = send.send(Err(error.to_string()));
            }
        }
    });
    let port = receive.recv_timeout(Duration::from_secs(5))??;
    Ok(Running {
        port,
        _runtime: Runtime(Some(runtime)),
    })
}

pub fn poller(db: &PgPool) -> AnyResult<Poller> {
    Ok(Poller {
        db: db.clone(),
        cipher: SecretCipher::from_base64(&"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWY=".into())?,
        policy: Policy {
            timeout: Duration::from_millis(300),
            retries: 0,
        },
        zone: AppTimezone::parse("Asia/Jakarta")?,
    })
}

pub async fn device(poller: &Poller, name: &str, port: u16) -> AnyResult<Uuid> {
    let mut tx = poller.db.begin().await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, snmp_port)
         VALUES ($1, '127.0.0.1', 'v2c', $2) RETURNING id",
    )
    .bind(name)
    .bind(i32::from(port))
    .fetch_one(&mut *tx)
    .await?;
    let community = Credentials::V2c {
        community: "public".into(),
    };
    credentials::store(&mut tx, &poller.cipher, id, &community).await?;
    tx.commit().await?;
    Ok(id)
}
