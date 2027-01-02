//! Worker terhadap agen SNMP lokal dan database sungguhan.

mod common;

use std::time::Duration;

use async_snmp::{Value, oid};
use common::{AnyResult, Mib, agent, device, poller};
use nms_worker::poll::{DeviceState, Poller, Target};
use nms_worker::rules::Rules;
use nms_worker::{retention, scheduler, store, totals};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use time::OffsetDateTime;
use tokio::net::UdpSocket;
use tokio::sync::oneshot;
use uuid::Uuid;

struct Fixture {
    poller: Poller,
    id: Uuid,
    state: DeviceState,
}

impl Fixture {
    async fn new(db: &PgPool, port: u16) -> AnyResult<Self> {
        let poller = poller(db)?;
        let id = device(&poller, "sw", port).await?;
        Ok(Self {
            poller,
            id,
            state: DeviceState::default(),
        })
    }

    async fn target(&self) -> AnyResult<Target> {
        Ok(Target::find(&self.poller.db, self.id)
            .await?
            .ok_or("perangkat tidak ada")?)
    }

    async fn poll(&mut self) -> AnyResult<()> {
        let target = self.target().await?;
        let rules = Rules::load(&self.poller.db).await?;
        self.poller.poll(&target, &mut self.state, &rules).await;
        Ok(())
    }

    async fn status(&self) -> AnyResult<String> {
        Ok(
            sqlx::query_scalar("SELECT status FROM devices WHERE id = $1")
                .bind(self.id)
                .fetch_one(&self.poller.db)
                .await?,
        )
    }

    /// (aturan, status) dari semua alert, terlama dulu.
    async fn alerts(&self) -> AnyResult<Vec<(String, String)>> {
        Ok(
            sqlx::query_as("SELECT rule_type, status FROM alerts ORDER BY triggered_at, rule_type")
                .fetch_all(&self.poller.db)
                .await?,
        )
    }

    /// (rx_octets, rx_bps) terbaru untuk satu ifIndex.
    async fn latest(&self, index: i32) -> AnyResult<(String, Option<i64>)> {
        Ok(sqlx::query_as(
            "SELECT m.rx_octets::text, m.rx_bps FROM interface_metrics m
             JOIN interfaces i ON i.id = m.interface_id
             WHERE i.if_index = $1 ORDER BY m.id DESC LIMIT 1",
        )
        .bind(index)
        .fetch_one(&self.poller.db)
        .await?)
    }
}

fn pair(rule: &str, status: &str) -> (String, String) {
    (rule.into(), status.into())
}

#[sqlx::test(migrations = "../../migrations")]
async fn stores_inventory_and_traffic(db: PgPool) -> AnyResult<()> {
    let mib = Mib::switch();
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    assert_eq!(f.status().await?, "up");
    let inventory: Vec<(i32, Option<String>, String, String, i64)> = sqlx::query_as(
        "SELECT if_index, if_name, if_descr, mac_address::text, speed_bps FROM interfaces ORDER BY 1",
    )
    .fetch_all(&db)
    .await?;
    let mac = "00:01:02:03:04:05".to_owned();
    assert_eq!(
        inventory,
        [
            (
                1,
                Some("Gi0/1".into()),
                "port 1".into(),
                mac.clone(),
                1_000_000_000
            ),
            (2, None, "port 2".into(), mac, 1_000_000_000),
        ]
    );
    // Sampel pertama belum punya pembanding, dan Counter64 besar tersimpan utuh.
    let start = u64::MAX - 1_000_000_000_000;
    assert_eq!(f.latest(1).await?, (start.to_string(), None));

    mib.set(&[1, 3, 0], Value::TimeTicks(2000));
    mib.set(&[31, 1, 1, 1, 6, 1], Value::Counter64(start + 5_000_000));
    mib.set(&[2, 2, 1, 10, 2], Value::Counter32(6000));
    tokio::time::sleep(Duration::from_millis(500)).await;
    f.poll().await?;
    let (_, wide) = f.latest(1).await?;
    let (_, narrow) = f.latest(2).await?;
    let (wide, narrow) = (wide.ok_or("rx 64-bit")?, narrow.ok_or("rx 32-bit")?);
    // 5 MB dalam sedikitnya 0,5 detik: paling banyak 80 Mbps.
    assert!((8_000_000..=80_000_000).contains(&wide), "{wide}");
    assert!((8_000..=80_000).contains(&narrow), "{narrow}");

    // Reboot: counter malah lebih besar, tetapi sysUpTime turun.
    mib.set(&[1, 3, 0], Value::TimeTicks(5));
    mib.set(&[31, 1, 1, 1, 6, 1], Value::Counter64(start + 9_000_000));
    f.poll().await?;
    assert_eq!(f.latest(1).await?.1, None);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn lost_packets_are_judged_by_their_share(db: PgPool) -> AnyResult<()> {
    const VLAN: u32 = 3;
    let mib = Mib::switch();
    mib.set(&[2, 2, 1, 2, VLAN], Value::OctetString("VLAN-IF28".into()));
    for (column, value) in [(7, 1), (8, 1)] {
        mib.set(&[2, 2, 1, column, VLAN], Value::Integer(value));
    }
    let count = |port: u32, discarded: u32, damaged: u32, passed: u32| {
        mib.set(&[2, 2, 1, 17, port], Value::Counter32(passed));
        mib.set(&[2, 2, 1, 11, port], Value::Counter32(passed));
        mib.set(&[2, 2, 1, 19, port], Value::Counter32(discarded));
        mib.set(&[2, 2, 1, 14, port], Value::Counter32(damaged));
    };
    for port in 1..=VLAN {
        count(port, 0, 0, 0);
    }
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    // Alert dari versi yang menjumlahkan error dan discard.
    sqlx::query(
        "INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key)
         SELECT device_id, id, 'interface_errors', 'warning', 'lama', 'iface:' || id || ':errors'
         FROM interfaces WHERE if_index = 1",
    )
    .execute(&db)
    .await?;

    // Port 1 ramai: 1.000 dari 1 juta paket dibuang. Port 2 membuang 5%, dan 0,1% yang masuk rusak. Interface VLAN
    // mengulang hitungan port 2.
    count(1, 1_000, 0, 1_000_000);
    count(2, 50_000, 1_000, 950_000);
    count(VLAN, 50_000, 1_000, 950_000);
    f.poll().await?;
    let open = "SELECT i.if_index, a.rule_type, a.message FROM alerts a
                JOIN interfaces i ON i.id = a.interface_id
                WHERE a.status = 'open' ORDER BY i.if_index, a.rule_type";
    let found: Vec<(i32, String, String)> = sqlx::query_as(open).fetch_all(&db).await?;
    let rules: Vec<_> = found
        .iter()
        .map(|(i, rule, _)| (*i, rule.as_str()))
        .collect();
    assert_eq!(rules, [(2, "interface_discards"), (2, "interface_errors")]);
    assert!(found[0].2.contains("port 2: 5,00% paket keluar dibuang ("));
    assert!(found[1].2.contains("port 2: 0,11% paket masuk rusak ("));

    count(2, 50_000, 1_000, 1_950_000);
    f.poll().await?;
    let found: Vec<(i32, String, String)> = sqlx::query_as(open).fetch_all(&db).await?;
    assert!(found.is_empty(), "{found:?}");
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn outage_raises_one_alert_and_recovery_resolves_it(db: PgPool) -> AnyResult<()> {
    let mib = Mib::switch();
    let running = agent(&mib, 0)?;
    let port = running.port;
    let mut f = Fixture::new(&db, port).await?;
    let mut events = PgListener::connect_with(&db).await?;
    events.listen("nms_events").await?;
    f.poll().await?;
    drop(running);

    f.poll().await?;
    f.poll().await?;
    assert_eq!(f.status().await?, "up");
    assert!(f.alerts().await?.is_empty());
    for _ in 0..3 {
        f.poll().await?;
        assert_eq!(f.status().await?, "down");
        assert_eq!(f.alerts().await?, [pair("device_down", "open")]);
    }

    let mut back = agent(&mib, port);
    for _ in 0..20 {
        if back.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        back = agent(&mib, port);
    }
    let _back = back?;
    f.poll().await?;
    assert_eq!(f.status().await?, "up");
    assert_eq!(f.alerts().await?, [pair("device_down", "resolved")]);

    let mut seen = Vec::new();
    while let Ok(event) = tokio::time::timeout(Duration::from_millis(300), events.recv()).await {
        seen.push(event?.payload().to_owned());
    }
    for expected in [
        r#""status":"down""#,
        r#""status":"up""#,
        r#""type":"alerts""#,
        r#""type":"metrics""#,
    ] {
        assert!(seen.iter().any(|e| e.contains(expected)), "{expected}");
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn interface_alerts(db: PgPool) -> AnyResult<()> {
    let mib = Mib::switch();
    // Port 2 sudah mati sejak awal: tidak boleh menimbulkan alert.
    mib.set(&[2, 2, 1, 8, 2], Value::Integer(2));
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    f.poll().await?;
    assert!(f.alerts().await?.is_empty());

    mib.set(&[2, 2, 1, 8, 1], Value::Integer(2));
    mib.set(&[2, 2, 1, 14, 1], Value::Counter32(100_000));
    f.poll().await?;
    let down_and_errors = [
        pair("interface_down", "open"),
        pair("interface_errors", "open"),
    ];
    assert_eq!(f.alerts().await?, down_and_errors);
    // Kondisi link berlanjut, error berhenti.
    f.poll().await?;
    assert_eq!(
        f.alerts().await?,
        [
            pair("interface_down", "open"),
            pair("interface_errors", "resolved")
        ]
    );
    mib.set(&[2, 2, 1, 8, 1], Value::Integer(1));
    f.poll().await?;
    assert!(
        f.alerts()
            .await?
            .iter()
            .all(|(_, status)| status == "resolved")
    );

    // 1 GB dalam hitungan milidetik melampaui 80% dari 1 Gbps.
    let value = u64::MAX - 1_000_000_000_000 + 100_000_000_000;
    mib.set(&[31, 1, 1, 1, 6, 1], Value::Counter64(value));
    f.poll().await?;
    let alerts = f.alerts().await?;
    assert_eq!(alerts.last(), Some(&pair("high_utilization", "open")));

    // Tidak dipantau: alert selesai dan metrik berhenti.
    sqlx::query("UPDATE interfaces SET is_monitored = false")
        .execute(&db)
        .await?;
    let count = "SELECT count(*) FROM interface_metrics";
    let before: i64 = sqlx::query_scalar(count).fetch_one(&db).await?;
    f.poll().await?;
    let after: i64 = sqlx::query_scalar(count).fetch_one(&db).await?;
    assert_eq!(before, after);
    assert!(
        f.alerts()
            .await?
            .iter()
            .all(|(_, status)| status == "resolved")
    );
    Ok(())
}

/// Sesi `-1` MikroTik adalah sambungan ulang bila muncul saat sesi lamanya hilang, bukan bila memang user lain.
#[sqlx::test(migrations = "../../migrations")]
async fn a_second_session_replaces_the_first(db: PgPool) -> AnyResult<()> {
    let tunnel = |mib: &Mib, index, name: &str| {
        mib.set(
            &[31, 1, 1, 1, 1, index],
            Value::OctetString(name.to_owned().into()),
        );
        mib.set(&[2, 2, 1, 2, index], Value::OctetString("l2tp".into()));
        mib.set(&[2, 2, 1, 7, index], Value::Integer(1));
        mib.set(&[2, 2, 1, 8, index], Value::Integer(1));
    };
    let mib = Mib::switch();
    tunnel(&mib, 20, "<l2tp-kantor>");
    // Dua user yang memang bernama mirip.
    tunnel(&mib, 30, "<l2tp-pop>");
    tunnel(&mib, 31, "<l2tp-pop-1>");
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    let long_ago = "UPDATE interfaces SET appeared_at = now() - interval '1 day'";
    sqlx::query(long_ago).execute(&db).await?;
    let open = async || -> AnyResult<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT i.if_name FROM alerts a JOIN interfaces i ON i.id = a.interface_id
             WHERE a.status = 'open' ORDER BY 1",
        )
        .fetch_all(&db)
        .await?)
    };

    // Sesi kedua muncul lebih dulu, baru sesi lamanya ditutup.
    tunnel(&mib, 21, "<l2tp-kantor-1>");
    f.poll().await?;
    mib.remove_port(20);
    f.poll().await?;
    f.poll().await?;
    assert!(open().await?.is_empty());
    // Benar-benar putus, lalu kembali dengan nama asalnya.
    mib.remove_port(21);
    f.poll().await?;
    assert_eq!(open().await?, ["<l2tp-kantor-1>"]);
    tunnel(&mib, 22, "<l2tp-kantor>");
    f.poll().await?;
    assert!(open().await?.is_empty());
    // Keduanya berganti di antara dua polling, dan alert yang telanjur ada ikut selesai.
    mib.remove_port(22);
    f.poll().await?;
    assert_eq!(open().await?, ["<l2tp-kantor>"]);
    tunnel(&mib, 23, "<l2tp-kantor-1>");
    f.poll().await?;
    assert!(open().await?.is_empty());

    // User lain: putusnya satu tidak ditutupi yang lain, juga setelah router menyala ulang.
    mib.remove_port(30);
    f.poll().await?;
    assert_eq!(open().await?, ["<l2tp-pop>"]);
    tunnel(&mib, 40, "<l2tp-pop>");
    f.poll().await?;
    mib.remove_port(40);
    mib.remove_port(31);
    tunnel(&mib, 41, "<l2tp-pop-1>");
    f.poll().await?;
    assert_eq!(open().await?, ["<l2tp-pop>"]);
    Ok(())
}

/// VPN MikroTik: interface dihapus saat putus, lalu dibuat lagi dengan nama sama dan ifIndex baru.
#[sqlx::test(migrations = "../../migrations")]
async fn a_vanished_interface_alerts_until_it_returns(db: PgPool) -> AnyResult<()> {
    let name = |mib: &Mib, index, text: &str| {
        mib.set(
            &[31, 1, 1, 1, 1, index],
            Value::OctetString(text.to_owned().into()),
        );
    };
    let tunnel = |mib: &Mib, index| {
        name(mib, index, "<ovpn-SERVER300>");
        mib.set(&[2, 2, 1, 2, index], Value::OctetString("ovpn".into()));
        mib.set(&[2, 2, 1, 7, index], Value::Integer(1));
        mib.set(&[2, 2, 1, 8, index], Value::Integer(1));
    };
    let mib = Mib::switch();
    tunnel(&mib, 20);
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    let port = async |index: i32| -> AnyResult<Uuid> {
        Ok(
            sqlx::query_scalar("SELECT id FROM interfaces WHERE if_index = $1")
                .bind(index)
                .fetch_one(&db)
                .await?,
        )
    };
    let gone = async |f: &Fixture, id| -> AnyResult<()> {
        let rules = Rules::load(&db).await?;
        let reading = Some((None, Some(6)));
        let now = OffsetDateTime::now_utc();
        store::save_port(&db, &f.target().await?, &rules, id, reading, now).await?;
        Ok(())
    };

    // Laporan putus sampai sebelum polling: alert saat itu juga, dan tetap aktif selama belum kembali.
    let open = [pair("interface_down", "open")];
    let done = [pair("interface_down", "resolved")];
    gone(&f, port(20).await?).await?;
    assert_eq!(f.alerts().await?, open);
    mib.remove_port(20);
    f.poll().await?;
    f.poll().await?;
    assert_eq!(f.alerts().await?, open);
    let alert: (String, String) = sqlx::query_as("SELECT severity, message FROM alerts")
        .fetch_one(&db)
        .await?;
    assert_eq!(alert, pair("critical", "sw <ovpn-SERVER300> down"));
    tunnel(&mib, 21);
    f.poll().await?;
    assert_eq!(f.alerts().await?, done);
    f.poll().await?;
    assert_eq!(f.alerts().await?, done);

    // Tanpa laporan apa pun, polling sendiri yang menemukannya. Baris 20 yang lebih lama tidak ikut.
    sqlx::query("DELETE FROM alerts").execute(&db).await?;
    mib.remove_port(21);
    f.poll().await?;
    assert_eq!(f.alerts().await?, open);
    // Sudah hilang sebelum versi ini dipasang: tetap dikabarkan.
    sqlx::query("DELETE FROM alerts").execute(&db).await?;
    f.poll().await?;
    assert_eq!(f.alerts().await?, open);
    // Tidak dipantau: selesai, dan pilihan itu terbawa ke ifIndex baru.
    let off = "UPDATE interfaces SET is_monitored = false WHERE if_index = 21";
    sqlx::query(off).execute(&db).await?;
    f.poll().await?;
    assert_eq!(f.alerts().await?, done);
    tunnel(&mib, 22);
    f.poll().await?;
    mib.remove_port(22);
    f.poll().await?;
    assert_eq!(f.alerts().await?, done);
    let on = "UPDATE interfaces SET is_monitored = true";
    sqlx::query(on).execute(&db).await?;
    // Tersambung ulang di antara dua polling: tidak ada yang perlu dikabarkan.
    tunnel(&mib, 23);
    f.poll().await?;
    mib.remove_port(23);
    tunnel(&mib, 24);
    f.poll().await?;
    assert_eq!(f.alerts().await?, done);
    // Baris lama dan riwayatnya tetap ada.
    let rows: Vec<(i32, Option<i16>)> = sqlx::query_as(
        "SELECT if_index, oper_status FROM interfaces WHERE if_name LIKE '<ovpn%' ORDER BY 1",
    )
    .fetch_all(&db)
    .await?;
    let expected = [(20, 6), (21, 6), (22, 6), (23, 6), (24, 1)];
    assert_eq!(rows, expected.map(|(index, oper)| (index, Some(oper))));

    // Perangkat yang tetap mencantumkan baris lamanya sebagai notPresent.
    tunnel(&mib, 20);
    f.poll().await?;
    mib.set(&[2, 2, 1, 8, 20], Value::Integer(6));
    f.poll().await?;
    assert_eq!(f.alerts().await?.len(), 1);

    // Port fisik yang hilang tetap dikabarkan, kecuali sudah digantikan port bernama sama.
    let fixed = port(1).await?;
    gone(&f, fixed).await?;
    assert_eq!(
        f.alerts().await?.last(),
        Some(&pair("interface_down", "open"))
    );
    name(&mib, 2, "Gi0/1");
    mib.remove_port(1);
    f.poll().await?;
    gone(&f, fixed).await?;
    assert!(f.alerts().await?.iter().all(|a| a.1 == "resolved"));
    Ok(())
}

/// Perangkat bisu dengan batas SNMP longgar: polling berhenti sebelum jadwal berikutnya, dan sampelnya dicatat
/// pada awal polling.
#[sqlx::test(migrations = "../../migrations")]
async fn slow_polls_stay_within_their_interval(db: PgPool) -> AnyResult<()> {
    let silent = UdpSocket::bind("127.0.0.1:0").await?;
    let mut f = Fixture::new(&db, silent.local_addr()?.port()).await?;
    f.poller.policy.timeout = Duration::from_secs(30);
    sqlx::query("UPDATE devices SET poll_interval_sec = 10")
        .execute(&db)
        .await?;
    let start = OffsetDateTime::now_utc();
    f.poll().await?;
    let took = (OffsetDateTime::now_utc() - start).as_seconds_f64();
    assert!((7.5..9.5).contains(&took), "{took}");
    let at: OffsetDateTime = sqlx::query_scalar("SELECT collected_at FROM device_metrics")
        .fetch_one(&db)
        .await?;
    let offset = (at - start).as_seconds_f64();
    assert!(offset.abs() < 1.0, "{offset}");
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn result_is_discarded_when_device_changed_meanwhile(db: PgPool) -> AnyResult<()> {
    let agent = agent(&Mib::switch(), 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    let target: Target = sqlx::query_as(
        "SELECT d.id, d.name, d.poll_interval_sec, d.hostname_or_ip, d.snmp_port,
                c.updated_at AS credentials_updated_at
         FROM devices d JOIN device_snmp_credentials c ON c.device_id = d.id",
    )
    .fetch_one(&db)
    .await?;
    sqlx::query("UPDATE devices SET enabled = false")
        .execute(&db)
        .await?;
    f.poller
        .poll(&target, &mut f.state, &Rules::default())
        .await;
    assert_eq!(f.status().await?, "unknown");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM device_metrics")
        .fetch_one(&db)
        .await?;
    assert_eq!(rows, 0);
    Ok(())
}

/// Dua slot dan sepuluh perangkat bisu: perangkat sehat tetap terpoll, lalu worker berhenti rapi.
#[sqlx::test(migrations = "../../migrations")]
async fn silent_devices_do_not_block_others(db: PgPool) -> AnyResult<()> {
    let poller = poller(&db)?;
    let mut silent = Vec::new();
    for n in 0..10 {
        let socket = UdpSocket::bind("127.0.0.1:0").await?;
        device(&poller, &format!("bisu {n}"), socket.local_addr()?.port()).await?;
        silent.push(socket);
    }
    let agent = agent(&Mib::switch(), 0)?;
    let good = device(&poller, "sehat", agent.port).await?;
    // Perangkat mati yang alert-nya masih terbuka harus dibereskan.
    sqlx::query(
        "WITH d AS (INSERT INTO devices (name, hostname_or_ip, snmp_version, enabled, status)
                    VALUES ('mati', '192.0.2.1', 'v2c', false, 'down') RETURNING id)
         INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key)
         SELECT id, 'device_down', 'critical', 'x', 'x' FROM d",
    )
    .execute(&db)
    .await?;
    let (stop, stopped) = oneshot::channel::<()>();
    let worker = tokio::spawn(scheduler::run(poller, 2, None, async {
        let _ = stopped.await;
    }));
    tokio::time::sleep(Duration::from_secs(4)).await;
    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(10), worker).await??;

    let polled: i64 = sqlx::query_scalar("SELECT count(DISTINCT device_id) FROM device_metrics")
        .fetch_one(&db)
        .await?;
    assert_eq!(polled, 11);
    let status: String = sqlx::query_scalar("SELECT status FROM devices WHERE id = $1")
        .bind(good)
        .fetch_one(&db)
        .await?;
    assert_eq!(status, "up");
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM alerts WHERE status <> 'resolved'")
        .fetch_one(&db)
        .await?;
    assert_eq!(open, 0);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn retention_removes_only_old_metrics(db: PgPool) -> AnyResult<()> {
    let id = device(&poller(&db)?, "sw", 161).await?;
    sqlx::query(
        "INSERT INTO device_metrics (device_id, collected_at, is_reachable)
         SELECT $1, now() - make_interval(mins => n * 5), true FROM generate_series(1, 15000) n",
    )
    .bind(id)
    .execute(&db)
    .await?;
    // 30 hari = 8640 sampel; satu di antaranya tepat di batas.
    let deleted = retention::prune(&db, 30).await?;
    assert_eq!(deleted, 15_000 - 8_639);
    assert_eq!(retention::prune(&db, 30).await?, 0);
    Ok(())
}

/// Semua tabel yang terus bertambah, bukan hanya metrik trafik.
#[sqlx::test(migrations = "../../migrations")]
async fn retention_covers_every_growing_table(db: PgPool) -> AnyResult<()> {
    sqlx::raw_sql(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version)
         VALUES ('a', 'a', 'v2c'), ('b', 'b', 'v2c');
         INSERT INTO interfaces (device_id, if_index) SELECT id, 1 FROM devices;
         INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id)
         SELECT 'x', a.device_id, a.id, b.device_id, b.id
         FROM interfaces a JOIN interfaces b ON a.id < b.id;
         INSERT INTO notification_channels (name, provider, target, secret_enc)
         VALUES ('t', 'telegram', '-1', '\\x00');
         CREATE TABLE ages AS SELECT now() - make_interval(days => d) AS at
         FROM unnest(ARRAY[1, 29, 31, 60]) d;
         INSERT INTO interface_metrics (interface_id, collected_at)
         SELECT i.id, at FROM ages, (SELECT id FROM interfaces LIMIT 1) i;
         INSERT INTO device_metrics (device_id, collected_at, is_reachable)
         SELECT d.id, at, true FROM ages, (SELECT id FROM devices LIMIT 1) d;
         INSERT INTO traffic_totals SELECT at, 1, 1 FROM ages;
         INSERT INTO interface_optics_metrics (interface_id, collected_at)
         SELECT i.id, at FROM ages, (SELECT id FROM interfaces LIMIT 1) i;
         INSERT INTO network_link_events (link_id, at, status, a_state, b_state, source, flip)
         SELECT l.id, at, 'up', 'up', 'up', 'polling', false FROM ages, network_links l;
         INSERT INTO notification_outbox (channel_id, dedup_key, payload_json, status, created_at,
                                          sent_at)
         SELECT c.id, status || at, '{}', status, at, CASE WHEN status = 'sent' THEN at END
         FROM ages, notification_channels c, unnest(ARRAY['sent', 'skipped']) status;
         INSERT INTO onus (device_id, pon, number, is_online, was_online, seen_at)
         SELECT d.id, 'EPON0/1', row_number() OVER (), false, false, at
         FROM ages, (SELECT id FROM devices LIMIT 1) d;
         INSERT INTO services (name, kind, target) VALUES ('s', 'ping', 'a');
         INSERT INTO service_checks (service_id, checked_at, ok)
         SELECT s.id, at, true FROM ages, services s;
         INSERT INTO service_hours (service_id, hour, checks, failures)
         SELECT s.id, now() - make_interval(days => d), 1, 0
         FROM unnest(ARRAY[60, 399, 401]) d, services s",
    )
    .execute(&db)
    .await?;
    // Ringkasan per jam layanan disimpan lebih lama: hanya yang lewat 400 hari dihapus. Keadaan terakhir jalur
    // sebelum batas juga disimpan.
    assert_eq!(retention::prune(&db, 30).await?, 8 * 2 + 1 + 1);
    assert_eq!(retention::prune(&db, 30).await?, 0);
    let kept: Vec<i32> = sqlx::query_scalar(
        "SELECT extract(day FROM now() - at)::int FROM network_link_events ORDER BY at DESC",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(kept, [1, 29, 31]);
    Ok(())
}

/// Sesi VPN yang tersambung ulang meninggalkan baris lama. Yang tidak ada penggantinya masih berarti putus.
#[sqlx::test(migrations = "../../migrations")]
async fn retention_removes_replaced_interfaces(db: PgPool) -> AnyResult<()> {
    sqlx::raw_sql(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version)
         VALUES ('router', 'a', 'v2c'), ('switch', 'b', 'v2c');
         INSERT INTO interfaces (device_id, if_index, if_name, oper_status, last_seen_at)
         SELECT d.id, v.n, v.label, v.status, now() - make_interval(days => v.age)
         FROM devices d, (VALUES
             (1, '<l2tp-a>', 6, 90), (2, '<l2tp-a>', 6, 40), (3, '<l2tp-a>', 6, 20), (4, '<l2tp-a>', 1, 0),
             (5, '<l2tp-hilang>', 6, 90),
             (6, 'jalur', 6, 90), (7, 'jalur', 1, 0),
             (8, 'diatur', 6, 90), (9, 'diatur', 1, 0)) v (n, label, status, age)
         WHERE d.name = 'router';
         INSERT INTO interfaces (device_id, if_index, if_name, oper_status)
         SELECT id, 1, '<l2tp-a>', 1 FROM devices WHERE name = 'switch';
         INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id)
         SELECT 'x', a.device_id, a.id, b.device_id, b.id
         FROM interfaces a, interfaces b WHERE a.if_index = 6 AND b.if_name = '<l2tp-a>'
           AND b.device_id <> a.device_id;
         INSERT INTO controlled_ports (interface_id) SELECT id FROM interfaces WHERE if_index = 8;
         INSERT INTO alerts (device_id, interface_id, rule_type, severity, status, message, dedup_key,
                             resolved_at)
         SELECT device_id, id, 'interface_down', 'critical', 'resolved', 'x', 'x', now()
         FROM interfaces WHERE if_index = 2",
    )
    .execute(&db)
    .await?;
    assert_eq!(retention::prune(&db, 30).await?, 2);
    assert_eq!(retention::prune(&db, 30).await?, 0);
    let kept: Vec<i32> = sqlx::query_scalar(
        "SELECT if_index FROM interfaces i JOIN devices d ON d.id = i.device_id
         WHERE d.name = 'router' ORDER BY 1",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(kept, [3, 4, 5, 6, 7, 8, 9]);
    // Riwayat gangguannya tetap ada untuk laporan.
    let alerts: i64 = sqlx::query_scalar("SELECT count(*) FROM alerts")
        .fetch_one(&db)
        .await?;
    assert_eq!(alerts, 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn total_traffic_counts_only_fresh_samples(db: PgPool) -> AnyResult<()> {
    // Belum ada sampel: tidak diketahui, jadi tidak dicatat sebagai nol.
    assert!(!totals::record(&db).await?);
    sqlx::raw_sql(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, status)
         VALUES ('a', 'a', 'v2c', 'up'), ('mati', 'b', 'v2c', 'down');
         INSERT INTO interfaces (device_id, if_index, is_monitored)
         SELECT id, n, n < 4 FROM devices, generate_series(1, 4) n;
         INSERT INTO interface_metrics (interface_id, collected_at, rx_bps, tx_bps)
         SELECT id, now() - make_interval(secs => s), 1000 * if_index, 10
         FROM interfaces, (VALUES (20), (80)) v (s) WHERE if_index <> 3;
         INSERT INTO interface_metrics (interface_id, collected_at, rx_bps, tx_bps)
         SELECT id, now() - interval '10 minutes', 9000, 10 FROM interfaces WHERE if_index = 3",
    )
    .execute(&db)
    .await?;
    let mut listener = PgListener::connect_with(&db).await?;
    listener.listen(nms_shared::events::CHANNEL).await?;
    assert!(totals::record(&db).await?);
    let total: (i64, i64) = sqlx::query_as("SELECT rx_bps, tx_bps FROM traffic_totals")
        .fetch_one(&db)
        .await?;
    assert_eq!(total, (3000, 20));
    let event = tokio::time::timeout(Duration::from_secs(5), listener.recv()).await??;
    assert_eq!(event.payload(), r#"{"type":"traffic"}"#);
    Ok(())
}

/// RouterOS dengan dua inti, RAM 1 GB, dan tiga sensor.
fn router(cpu: i32, used_mb: i32, celsius: i32) -> Mib {
    let mib = Mib::switch();
    set_health(&mib, cpu, used_mb, celsius);
    mib.set(
        &[1, 2, 0],
        Value::ObjectIdentifier(oid!(1, 3, 6, 1, 4, 1, 14988, 1)),
    );
    mib
}

fn set_health(mib: &Mib, cpu: i32, used_mb: i32, celsius: i32) {
    for core in 1..=2 {
        mib.set(&[25, 3, 3, 1, 2, core], Value::Integer(cpu));
    }
    let ram = oid!(1, 3, 6, 1, 2, 1, 25, 2, 1, 2);
    let storage = [
        (2, Value::ObjectIdentifier(ram)),
        (3, Value::OctetString("main memory".into())),
        (4, Value::Integer(1024)),
        (5, Value::Integer(1024 * 1024)),
        (6, Value::Integer(used_mb * 1024)),
    ];
    for (column, value) in storage {
        mib.set(&[25, 2, 3, 1, column, 65_536], value);
    }
    for (index, name, value) in [
        (14, "board-temperature1", 38),
        (17, "cpu-temperature", celsius),
        (50, "sfp-temperature", 99),
    ] {
        let gauge = |column| [4, 1, 14988, 1, 1, 3, 100, 1, column, index];
        mib.put(&gauge(2), Value::OctetString(name.into()));
        mib.put(&gauge(3), Value::Integer(value));
        mib.put(&gauge(4), Value::Integer(1));
    }
}

type Health = (Option<f32>, Option<f32>, Option<f32>);

async fn health(db: &PgPool) -> AnyResult<(Health, Health)> {
    let device = sqlx::query_as("SELECT cpu_percent, memory_percent, temperature_c FROM devices")
        .fetch_one(db)
        .await?;
    let sample = sqlx::query_as(
        "SELECT cpu_percent, memory_percent, temperature_c FROM device_metrics
         ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(db)
    .await?;
    Ok((device, sample))
}

/// Seolah-olah semua sampel yang ada diambil sekian detik lebih awal.
async fn age(db: &PgPool, seconds: i32) -> AnyResult<()> {
    sqlx::query(
        "UPDATE device_metrics SET collected_at = collected_at - make_interval(secs => $1)",
    )
    .bind(f64::from(seconds))
    .execute(db)
    .await?;
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn stores_cpu_memory_and_temperature(db: PgPool) -> AnyResult<()> {
    let mib = router(30, 256, 51);
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    let normal = (Some(30.0), Some(25.0), Some(51.0));
    assert_eq!(health(&db).await?, (normal, normal));
    assert!(f.alerts().await?.is_empty());

    // Tidak menjawab: sampelnya kosong, bukan nol, dan nilai terakhir di perangkat tetap ada.
    drop(agent);
    f.poll().await?;
    assert_eq!(health(&db).await?, (normal, (None, None, None)));
    Ok(())
}

/// Isi tabel MGS3520-28FX sungguhan. Tiap nilai SFP dijawab lambat, sehingga seluruh tabelnya tidak selesai dibaca
/// dalam satu interval.
#[sqlx::test(migrations = "../../migrations")]
async fn reads_cpu_memory_and_sfp_of_a_slow_zyxel_switch(db: PgPool) -> AnyResult<()> {
    const PORTS: std::ops::RangeInclusive<u32> = 1..=28;
    let mib = Mib::switch();
    mib.set(
        &[1, 2, 0],
        Value::ObjectIdentifier(oid!(1, 3, 6, 1, 4, 1, 890, 1, 5, 8, 83)),
    );
    for (column, value) in [(11, 94), (12, 512), (13, 317)] {
        mib.put(
            &[4, 1, 890, 1, 2, 1, 1, 2, column, 0],
            Value::Integer(value),
        );
    }
    // Data lain di antara tabel interface dan SFP. Tanpa ini, GETBULK yang melewati ujung tabel interface ikut
    // membaca SFP, yang tidak terjadi di switch sungguhan.
    for n in 1..=50 {
        mib.put(&[4, 1, 890, 1, 2, 1, 9, n, 0], Value::Integer(0));
    }
    let table = [4, 1, 890, 1, 2, 2, 1, 17, 1, 1];
    // (serial, panjang gelombang, suhu, volt, mA, RX, TX)
    let no_ddm = "SFPNotSupportedDDM";
    for port in PORTS {
        let (serial, wave, heat, values) = match port {
            5 => ("SN5", 1310, 32, ["3.3273", "15.478", "-32.00", "-3.20"]),
            25 => ("SN25", 1310, 17, ["3.2612", "31.116", "-6.80", "-2.00"]),
            10 | 19 | 21..=24 => ("SN", 0, 0, [no_ddm; 4]),
            _ => ("SFPNotExist", 0, 0, ["SFPNotExist"; 4]),
        };
        mib.set(
            &[2, 2, 1, 2, port],
            Value::OctetString(format!("e0/0/{port}").into()),
        );
        let numbers = [
            (1, port as i32),
            (2, 0),
            (4, 0),
            (5, wave),
            (6, 0),
            (7, 0),
            (11, heat),
        ];
        for (column, value) in numbers {
            mib.put(
                &[&table[..], &[column, port]].concat(),
                Value::Integer(value),
            );
        }
        let [volt, bias, rx, tx] = values;
        let texts = [
            (3, serial),
            (8, serial),
            (9, serial),
            (10, serial),
            (12, volt),
            (13, bias),
            (14, volt),
            (15, volt),
            (16, rx),
            (17, volt),
            (18, volt),
            (19, tx),
            (20, volt),
        ];
        for (column, value) in texts {
            mib.put(
                &[&table[..], &[column, port]].concat(),
                Value::OctetString(value.into()),
            );
        }
    }
    mib.slow_down(&table, Duration::from_millis(40));
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poller.policy.timeout = Duration::from_secs(3);
    sqlx::query("UPDATE devices SET poll_interval_sec = 10")
        .execute(&db)
        .await?;
    f.poll().await?;
    let ((cpu, memory, temperature), _) = health(&db).await?;
    assert_eq!((cpu, temperature), (Some(6.0), None));
    assert!(memory.is_some_and(|m| (m - 38.09).abs() < 0.01));
    type Row = (i32, Option<f32>, Option<f32>, Option<f32>);
    let stored: Vec<Row> = sqlx::query_as(
        "SELECT i.if_index, o.rx_power_dbm, o.tx_power_dbm, o.temperature_c
         FROM interface_optics o JOIN interfaces i ON i.id = o.interface_id
         WHERE o.is_supported ORDER BY 1",
    )
    .fetch_all(&db)
    .await?;
    let expected = [
        (5, Some(-32.0), Some(-3.2), Some(32.0)),
        (25, Some(-6.8), Some(-2.0), Some(17.0)),
    ];
    assert_eq!(stored, expected);
    // SFP tembaga tetap dikenali sebagai modul, walau tidak mengukur redaman. Port kosong tidak disimpan.
    let copper: i64 =
        sqlx::query_scalar("SELECT count(*) FROM interface_optics WHERE sfp_serial = 'SN'")
            .fetch_one(&db)
            .await?;
    let all: i64 = sqlx::query_scalar("SELECT count(*) FROM interface_optics")
        .fetch_one(&db)
        .await?;
    assert_eq!((copper, all), (6, 8));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_switch_without_those_tables_reports_nothing(db: PgPool) -> AnyResult<()> {
    let agent = agent(&Mib::switch(), 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    let nothing = (None, None, None);
    assert_eq!(health(&db).await?, (nothing, nothing));
    assert_eq!(f.status().await?, "up");
    assert!(f.alerts().await?.is_empty());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn high_memory_and_temperature_alert_at_once_but_cpu_needs_five_minutes(
    db: PgPool,
) -> AnyResult<()> {
    let mib = router(97, 972, 84);
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    let open = |rule| pair(rule, "open");
    let two = vec![open("high_memory"), open("high_temperature")];
    assert_eq!(f.alerts().await?, two);
    // Lonjakan CPU sesaat tidak dikabarkan, begitu juga dua polling berturut-turut.
    age(&db, 60).await?;
    f.poll().await?;
    assert_eq!(f.alerts().await?, two);
    for _ in 0..3 {
        age(&db, 60).await?;
        f.poll().await?;
    }
    let messages: Vec<(String, String)> =
        sqlx::query_as("SELECT severity, message FROM alerts ORDER BY rule_type")
            .fetch_all(&db)
            .await?;
    let expected = [
        "CPU sw tinggi: 97% rata-rata 5 menit (batas 90%)",
        "RAM sw tinggi: 95% (batas 90%)",
        "Suhu sw tinggi: 84 °C di cpu-temperature (batas 80 °C)",
    ];
    assert_eq!(messages, expected.map(|text| pair("critical", text)));

    // Tidak menjawab: gangguannya belum tentu selesai.
    drop(agent);
    f.poll().await?;
    let count = |status: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM alerts WHERE status = $1")
                .bind(status)
                .fetch_one(&db)
                .await
        }
    };
    assert_eq!(count("open").await?, 3);

    // Sedikit di bawah batas belum dianggap selesai; jauh di bawahnya baru selesai.
    set_health(&mib, 97, 870, 78);
    let agent = common::agent(&mib, 0)?;
    sqlx::query("UPDATE devices SET snmp_port = $1")
        .bind(i32::from(agent.port))
        .execute(&db)
        .await?;
    f.poll().await?;
    assert_eq!(count("open").await?, 3);
    set_health(&mib, 5, 300, 50);
    f.poll().await?;
    assert_eq!(count("resolved").await?, 2);
    // CPU mengikuti rata-ratanya, jadi menyusul setelah sampel lamanya lewat.
    age(&db, 600).await?;
    for _ in 0..5 {
        f.poll().await?;
        age(&db, 60).await?;
    }
    f.poll().await?;
    assert_eq!(count("resolved").await?, 3);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn limits_can_be_set_or_turned_off_per_device(db: PgPool) -> AnyResult<()> {
    let agent = agent(&router(10, 700, 84), 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    sqlx::query(
        "INSERT INTO alert_rules (device_id, rule_type, severity, threshold, enabled) VALUES
             ($1, 'high_memory', 'warning', 60, true),
             ($1, 'high_temperature', 'critical', 80, false)",
    )
    .bind(f.id)
    .execute(&db)
    .await?;
    f.poll().await?;
    assert_eq!(f.alerts().await?, [pair("high_memory", "open")]);
    let limits: Vec<Option<f64>> = sqlx::query_scalar(
        "SELECT device_limit($1, rule) FROM unnest(ARRAY['high_cpu', 'high_memory', 'high_temperature']) rule",
    )
    .bind(f.id)
    .fetch_all(&db)
    .await?;
    assert_eq!(limits, [Some(90.0), Some(60.0), None]);

    // Dimatikan: alert yang sudah ada ditutup.
    sqlx::query("UPDATE alert_rules SET enabled = false WHERE rule_type = 'high_memory'")
        .execute(&db)
        .await?;
    f.poll().await?;
    assert_eq!(f.alerts().await?, [pair("high_memory", "resolved")]);
    Ok(())
}
