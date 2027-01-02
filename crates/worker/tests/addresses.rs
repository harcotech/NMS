//! Alamat IP perangkat dan tabel ARP-nya, terhadap agen SNMP lokal dan database sungguhan.

mod common;

use async_snmp::Value;
use common::{AnyResult, Mib, agent, device, poller};
use nms_worker::poll::{DeviceState, Target};
use nms_worker::rules::Rules;
use sqlx::PgPool;

fn own(mib: &Mib, address: [u32; 4], port: i32) {
    mib.set(
        &[&[4, 20, 1, 2], &address[..]].concat(),
        Value::Integer(port),
    );
}

fn arp(mib: &Mib, port: u32, address: [u32; 4], mac: Vec<u8>) {
    let index = |column| [&[4, 22, 1, column, port], &address[..]].concat();
    mib.set(&index(1), Value::Integer(port as i32));
    mib.set(&index(2), Value::OctetString(mac.into()));
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_documented_networks_are_read(db: PgPool) -> AnyResult<()> {
    let mib = Mib::switch();
    own(&mib, [10, 20, 0, 1], 1);
    own(&mib, [192, 0, 2, 1], 2);
    // Pelanggan di interface lain, dan jaringan kedua di interface yang sama.
    for host in 1..=250 {
        arp(&mib, 1, [10, 20, 0, host], vec![2, 0, 0, 0, 1, 0]);
        arp(&mib, 2, [203, 0, 113, host], vec![2, 0, 0, 0, 2, 0]);
    }
    for host in 2..=60 {
        arp(&mib, 2, [192, 0, 2, host], vec![2, 0, 0, 0, 0, host as u8]);
    }
    // Ditanya router, tetapi tidak ada yang menjawab.
    arp(&mib, 2, [192, 0, 2, 200], Vec::new());
    arp(&mib, 2, [192, 0, 2, 201], vec![0; 6]);
    // Bila tabel pelanggan ikut dibaca, polling ini tidak akan selesai tepat waktu.
    mib.slow_down(
        &[2, 1, 4, 22, 1, 2, 1],
        std::time::Duration::from_millis(100),
    );
    let agent = agent(&mib, 0)?;
    let poller = poller(&db)?;
    let id = device(&poller, "Router", agent.port).await?;
    let rules = Rules::load(&db).await?;
    let target = Target::find(&db, id).await?.ok_or("perangkat tidak ada")?;
    let count = async |table: &str| -> AnyResult<i64> {
        let count = format!("SELECT count(*) FROM {table}");
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(count))
            .fetch_one(&db)
            .await?)
    };

    // Redaman dibaca di polling pertama, alamat di polling kedua. Tanpa jaringan, tidak ada yang disimpan.
    let mut state = DeviceState::default();
    for _ in 0..2 {
        poller.poll(&target, &mut state, &rules).await;
    }
    assert_eq!(count("device_addresses").await?, 0);
    assert_eq!(count("ip_sightings").await?, 0);

    sqlx::query("INSERT INTO ip_networks (cidr, name) VALUES ('192.0.2.0/24', 'Manajemen')")
        .execute(&db)
        .await?;
    // Alamat yang sudah bukan milik perangkat ini, dan yang sudah lama tidak terlihat.
    sqlx::query("INSERT INTO device_addresses VALUES ($1, '192.0.2.99')")
        .bind(id)
        .execute(&db)
        .await?;
    sqlx::query(
        "INSERT INTO ip_sightings VALUES ($1, '192.0.2.98', '02:00:00:00:00:98', now() - interval '8 days'),
                                         ($1, '192.0.2.5', '02:00:00:00:00:ff', now() - interval '1 day')",
    )
    .bind(id)
    .execute(&db)
    .await?;
    let mut state = DeviceState::default();
    for _ in 0..2 {
        poller.poll(&target, &mut state, &rules).await;
    }
    let own: Vec<String> = sqlx::query_scalar("SELECT host(address) FROM device_addresses")
        .fetch_all(&db)
        .await?;
    assert_eq!(own, ["192.0.2.1"]);
    let seen: Vec<(String, String)> = sqlx::query_as(
        "SELECT host(address), mac::text FROM ip_sightings
         WHERE seen_at > now() - interval '1 minute' ORDER BY address",
    )
    .fetch_all(&db)
    .await?;
    let expected: Vec<_> = (2..=60)
        .map(|host| {
            (
                format!("192.0.2.{host}"),
                format!("02:00:00:00:00:{host:02x}"),
            )
        })
        .collect();
    assert_eq!(seen, expected);
    assert_eq!(count("ip_sightings").await?, 59);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_device_without_these_tables_stays_up(db: PgPool) -> AnyResult<()> {
    let agent = agent(&Mib::switch(), 0)?;
    let poller = poller(&db)?;
    let id = device(&poller, "Switch", agent.port).await?;
    sqlx::query("INSERT INTO ip_networks (cidr, name) VALUES ('192.0.2.0/24', 'Manajemen')")
        .execute(&db)
        .await?;
    let rules = Rules::load(&db).await?;
    let target = Target::find(&db, id).await?.ok_or("perangkat tidak ada")?;
    let mut state = DeviceState::default();
    for _ in 0..3 {
        poller.poll(&target, &mut state, &rules).await;
    }
    let (status, seen): (String, i64) = sqlx::query_as(
        "SELECT status, (SELECT count(*) FROM ip_sightings) FROM devices WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await?;
    assert_eq!((status.as_str(), seen), ("up", 0));
    Ok(())
}
