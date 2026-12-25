//! PoC Phase 0 v2.1. Hanya membaca: GET, GETBULK, WALK, dan menerima trap. Lihat README.md.

use std::env;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_snmp::notification::{NotificationAdmissionDecision, NotificationAdmissionInfo, oids};
use async_snmp::{
    Auth, AuthProtocol, AuthoritativeEngine, Client, ErrorKind, ListenerSource,
    NotificationReceiver, NotificationRoleConfig, Oid, PrivProtocol, Retry, SecurityLevel, UsmUser,
    UsmUserEntry, Value, oid,
};

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

const TIMEOUT: Duration = Duration::from_millis(1000);

#[tokio::main(flavor = "current_thread")]
async fn main() -> Outcome {
    match env::args().nth(1).as_deref() {
        Some("poll") => poll().await,
        Some("optics") => optics().await,
        Some("trap") => trap().await,
        _ => Err("argumen: poll | optics | trap".into()),
    }
}

fn required(name: &str) -> Outcome<String> {
    env::var(name).map_err(|_| format!("isi {name}").into())
}

async fn connect(target: &str, timeout: Duration, retries: u32) -> Outcome<Client> {
    let address = tokio::net::lookup_host(target)
        .await?
        .next()
        .ok_or("alamat tidak ditemukan")?;
    let retry = Retry::fixed(retries, Duration::ZERO)?;
    Ok(
        Client::builder(address, Auth::v2c(required("SNMP_COMMUNITY")?))
            .request_timeout(timeout)
            .retry(retry)
            .connect()
            .await?,
    )
}

async fn poll() -> Outcome {
    let client = connect(&required("SNMP_TARGET")?, TIMEOUT, 1).await?;

    let started = Instant::now();
    let names = [oid!(1, 3, 6, 1, 2, 1, 1, 5, 0)];
    let response = client.get_many(&names).await?;
    let name = response.varbinds.first().and_then(|vb| vb.value.as_bytes());
    let name = name.map(String::from_utf8_lossy).ok_or("sysName kosong")?;
    println!("PASS GET sysName = {name} ({:?})", started.elapsed());

    let started = Instant::now();
    let bulk = client
        .get_bulk(&[oid!(1, 3, 6, 1, 2, 1, 2, 2, 1)], 0, 10)
        .await?;
    if bulk.varbinds.len() < 2 {
        return Err("GETBULK tidak mengembalikan banyak baris".into());
    }
    println!(
        "PASS GETBULK {} baris ({:?})",
        bulk.varbinds.len(),
        started.elapsed()
    );

    for (label, root) in [
        ("ifTable", oid!(1, 3, 6, 1, 2, 1, 2, 2, 1)),
        ("ifXTable", oid!(1, 3, 6, 1, 2, 1, 31, 1, 1, 1)),
    ] {
        let started = Instant::now();
        let rows = client.bulk_walk_default(root)?.collect().await?;
        if rows.is_empty() {
            return Err(format!("WALK {label} kosong").into());
        }
        println!(
            "PASS WALK {label} {} baris ({:?})",
            rows.len(),
            started.elapsed()
        );
    }

    // Soket ini diikat tetapi tidak pernah menjawab, seperti perangkat mati.
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let dead = connect(
        &silent.local_addr()?.to_string(),
        Duration::from_millis(300),
        1,
    )
    .await?;
    let started = Instant::now();
    let result = dead.get_many(&names).await;
    let elapsed = started.elapsed();
    let timed_out = matches!(&result, Err(e) if e.kind() == ErrorKind::Timeout);
    let expected = Duration::from_millis(550)..Duration::from_millis(1000);
    if !timed_out || !expected.contains(&elapsed) {
        return Err(format!("timeout tidak sesuai setelah {elapsed:?}: {result:?}").into());
    }
    println!("PASS TIMEOUT 2 x 300 ms ({elapsed:?})");
    Ok(())
}

/// Hanya menunjukkan tabel mana yang didukung perangkat, beserta nilai mentahnya.
async fn optics() -> Outcome {
    let client = connect(&required("SNMP_TARGET")?, TIMEOUT, 1).await?;
    for (label, root) in [
        ("ENTITY-SENSOR-MIB", oid!(1, 3, 6, 1, 2, 1, 99, 1, 1, 1)),
        (
            "MIKROTIK-MIB mtxrOptical",
            oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 19, 1, 1),
        ),
        (
            "CISCO-ENTITY-SENSOR-MIB",
            oid!(1, 3, 6, 1, 4, 1, 9, 9, 91, 1, 1, 1),
        ),
    ] {
        let rows = client.bulk_walk_default(root.clone())?.collect().await?;
        println!("{label}: {} baris", rows.len());
        let mikrotik = root == oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 19, 1, 1);
        for row in rows.iter().take(40) {
            let column = row.oid.as_ref().get(root.as_ref().len());
            match (mikrotik, column, &row.value) {
                // Satuan seperseribu dBm.
                (true, Some(9), Value::Integer(raw)) => {
                    println!("  {} TX {:.2} dBm", row.oid, f64::from(*raw) / 1000.0);
                }
                (true, Some(10), Value::Integer(raw)) => {
                    println!("  {} RX {:.2} dBm", row.oid, f64::from(*raw) / 1000.0);
                }
                _ => println!("  {} = {}", row.oid, row.value),
            }
        }
    }
    Ok(())
}

async fn trap() -> Outcome {
    let bind = env::var("TRAP_BIND").unwrap_or_else(|_| "127.0.0.1:1162".into());
    // v2c disaring lewat community. Trap v3 tanpa authPriv ditolak.
    let role = NotificationRoleConfig::new()
        .communities([required("SNMP_COMMUNITY")?])
        .admission_policy(
            |info: &NotificationAdmissionInfo<'_>| match info.security_level {
                None | Some(SecurityLevel::AuthPriv) => NotificationAdmissionDecision::Admit,
                Some(_) => NotificationAdmissionDecision::Reject,
            },
        );
    let mut builder = NotificationReceiver::builder()
        .listener(ListenerSource::udp(bind.as_str()))
        .role(role);
    if let Ok(user) = env::var("SNMP_V3_USER") {
        // PoC: identitas mesin baru tiap jalan. Collector harus menyimpannya secara permanen.
        let engine = AuthoritativeEngine::install(async_snmp::generate_engine_id()?, |_| {
            Ok::<(), std::convert::Infallible>(())
        })?;
        let user = UsmUser::new(user).auth_priv(
            AuthProtocol::Sha256,
            required("SNMP_V3_AUTH_PASS")?.as_bytes(),
            PrivProtocol::Aes128,
            required("SNMP_V3_PRIV_PASS")?.as_bytes(),
        )?;
        builder = builder
            .discover_trap_engines(true)
            .authoritative_engine(engine)
            .usm_user(UsmUserEntry::new(user));
    }
    let mut receiver = builder.spawn().await?;
    println!("SIAP {}", receiver.bound_addresses()[0].local_addr);

    let if_index = oid!(1, 3, 6, 1, 2, 1, 2, 2, 1, 1);
    while let Some(received) = receiver.recv().await {
        let at = wib()?;
        let trap = &received.notification;
        let id = trap.trap_oid()?;
        let kind = if id == oids::link_down() {
            "linkDown"
        } else if id == oids::link_up() {
            "linkUp"
        } else {
            "lainnya"
        };
        let port = trap.varbinds().iter().find_map(|vb| {
            let is_index = Oid::starts_with(&vb.oid, &if_index);
            match vb.value {
                Value::Integer(index) if is_index => Some(index),
                _ => None,
            }
        });
        println!(
            "TRAP {at} WIB {:?} {kind} ifIndex={port:?} dari {}",
            trap.version(),
            received.receive_info.peer_addr()
        );
    }
    receiver.join().await?;
    Ok(())
}

/// Jam lokal UTC+7 dengan milidetik, tanpa dependensi tambahan.
fn wib() -> Outcome<String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let seconds = (now.as_secs() + 7 * 3600) % 86_400;
    Ok(format!(
        "{:02}:{:02}:{:02}.{:03}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        now.subsec_millis()
    ))
}
