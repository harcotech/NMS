//! `snmp::probe` terhadap agen SNMP lokal, terutama pemetaan kegagalan ke `SnmpError`.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use async_snmp::agent::Agent;
use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, RequestContext,
};
use async_snmp::v3::{AuthoritativeEngine, PersistedAuthoritativeEngine};
use async_snmp::{ListenerSource, Oid, UsmConfig, UsmUserEntry, Value, oid};
use nms_shared::snmp::{
    AuthProtocol, Credentials, Key, PrivProtocol, SnmpError, SystemInfo, V3Security, probe,
};

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

const ENGINE: &[u8] = b"nms-test-engine";
const AUTH: &str = "password-auth";
const PRIV: &str = "password-priv";

struct System;

impl MibHandler for System {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        let value = match oid.as_ref().get(7) {
            Some(1) => Value::OctetString("Switch uji\0".into()),
            Some(2) => Value::ObjectIdentifier(oid!(1, 3, 6, 1, 4, 1, 99999)),
            Some(3) => Value::TimeTicks(4_000_000_000),
            Some(5) => Value::OctetString("SW-01".into()),
            // sysContact dan sysLocation sengaja tidak ada.
            _ => return Box::pin(async { Ok(GetResult::NoSuchObject) }),
        };
        Box::pin(async { Ok(GetResult::Value(value)) })
    }

    fn get_next<'a>(
        &'a self,
        _: &'a RequestContext,
        _: &'a Oid,
        _: &'a Oid,
        _: Option<&'a Oid>,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async { Ok(GetNextResult::EndOfMibView) })
    }
}

async fn agent() -> AnyResult<SocketAddr> {
    let persist = |_: &PersistedAuthoritativeEngine| Ok::<(), Infallible>(());
    let keys = UsmConfig::new("monitor")
        .auth_priv(
            async_snmp::AuthProtocol::Sha256,
            AUTH,
            async_snmp::PrivProtocol::Aes128,
            PRIV,
        )?
        .provision_localized_keys(ENGINE.to_vec())?;
    let running = Agent::builder()
        .listener(ListenerSource::udp("127.0.0.1:0"))
        .community(b"public")
        .authoritative_engine(AuthoritativeEngine::install(ENGINE.to_vec(), persist)?)
        .read_handler(oid!(1, 3, 6, 1, 2, 1), Arc::new(System))
        .usm_user(UsmUserEntry::localized("monitor", keys))
        .allow_all_access()
        .spawn()
        .await?;
    let addr = running
        .agent()
        .bound_addresses()
        .first()
        .ok_or("agen tanpa listener")?
        .local_addr;
    tokio::spawn(running.join());
    Ok(addr)
}

fn v3(username: &str, auth: &str, privacy: &str) -> Credentials {
    Credentials::V3 {
        username: username.into(),
        security: V3Security::AuthPriv(
            Key {
                protocol: AuthProtocol::Sha256,
                password: auth.into(),
            },
            Key {
                protocol: PrivProtocol::Aes128,
                password: privacy.into(),
            },
        ),
    }
}

fn v2c(community: &str) -> Credentials {
    Credentials::V2c {
        community: community.into(),
    }
}

async fn run(addr: SocketAddr, credentials: &Credentials) -> Result<SystemInfo, SnmpError> {
    probe(
        "127.0.0.1",
        addr.port(),
        credentials,
        Duration::from_millis(500),
        0,
    )
    .await
}

#[tokio::test]
async fn reads_system_group_over_v2c_and_v3() -> AnyResult<()> {
    let addr = agent().await?;
    for credentials in [v2c("public"), v3("monitor", AUTH, PRIV)] {
        let system = run(addr, &credentials).await?;
        assert_eq!(system.descr.as_deref(), Some("Switch uji"));
        assert_eq!(system.object_id.as_deref(), Some("1.3.6.1.4.1.99999"));
        assert_eq!(system.uptime_cs, Some(4_000_000_000));
        assert_eq!(system.name.as_deref(), Some("SW-01"));
        assert_eq!((system.contact, system.location), (None, None));
    }
    Ok(())
}

#[tokio::test]
async fn failures_are_told_apart() -> AnyResult<()> {
    let addr = agent().await?;
    for (credentials, expected) in [
        (v2c("salah"), SnmpError::Timeout),
        (v3("asing", AUTH, PRIV), SnmpError::UnknownUser),
        (v3("monitor", "password-lain", PRIV), SnmpError::WrongAuth),
        // Perangkat membuang paket yang tidak bisa didekripsi tanpa memberi tahu.
        (v3("monitor", AUTH, "password-lain"), SnmpError::Timeout),
    ] {
        assert_eq!(run(addr, &credentials).await, Err(expected));
    }
    Ok(())
}

#[tokio::test]
async fn bad_destinations_are_rejected_before_sending() {
    let probe = |host| probe(host, 161, &PUBLIC, Duration::from_millis(100), 0);
    static PUBLIC: std::sync::LazyLock<Credentials> = std::sync::LazyLock::new(|| v2c("public"));
    assert_eq!(probe("0.0.0.0").await, Err(SnmpError::ForbiddenAddress));
    assert_eq!(probe("sw.invalid").await, Err(SnmpError::Resolve));
}
