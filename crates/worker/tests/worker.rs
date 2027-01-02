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

/// Nilai dari MGS3520-28FX sungguhan: port 1 berisi SFP, port 2 kosong.
#[sqlx::test(migrations = "../../migrations")]
async fn reads_cpu_memory_and_sfp_of_a_zyxel_switch(db: PgPool) -> AnyResult<()> {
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
    let sfp = |column, port, value| {
        mib.put(&[4, 1, 890, 1, 2, 2, 1, 17, 1, 1, column, port], value);
    };
    for (column, value) in [(1, 1), (5, 1310), (11, 17)] {
        sfp(column, 1, Value::Integer(value));
        sfp(column, 2, Value::Integer(if column == 1 { 2 } else { 0 }));
    }
    for (column, value) in [
        (8, "OEM"),
        (9, "SN1"),
        (12, "3.2612"),
        (13, "31.116"),
        (16, "-6.80"),
        (19, "-2.00"),
    ] {
        sfp(column, 1, Value::OctetString(value.into()));
        sfp(column, 2, Value::OctetString("SFPNotExist".into()));
    }
    let agent = agent(&mib, 0)?;
    let mut f = Fixture::new(&db, agent.port).await?;
    f.poll().await?;
    let ((cpu, memory, temperature), _) = health(&db).await?;
    assert_eq!((cpu, temperature), (Some(6.0), None));
    assert!(memory.is_some_and(|m| (m - 38.09).abs() < 0.01));
    // Port kosong tidak ikut tersimpan, jadi hanya ada satu baris.
    let stored: (i64, Option<f32>, Option<f32>, Option<f32>, i32) = sqlx::query_as(
        "SELECT count(*) OVER (), o.rx_power_dbm, o.tx_power_dbm, o.temperature_c, i.if_index
         FROM interface_optics o JOIN interfaces i ON i.id = o.interface_id WHERE o.is_supported",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(stored, (1, Some(-6.8), Some(-2.0), Some(17.0), 1));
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
