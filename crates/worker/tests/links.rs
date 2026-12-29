//! Jalur POP Pamah -> POP Mahadir terhadap dua switch tiruan dan database sungguhan.

mod common;

use std::time::{Duration, Instant};

use async_snmp::{Value, oid};
use common::{AnyResult, Mib, Running, agent, device, poller};
use nms_shared::events::{Event, LinkSource, LinkState, publish};
use nms_worker::correlate::{self, Cause};
use nms_worker::poll::{DeviceState, Poller, Target};
use nms_worker::rules::Rules;
use nms_worker::verify;
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::task::JoinHandle;
use tokio::time::sleep;
use uuid::Uuid;

const UP: i32 = 1;
const DOWN: i32 = 2;

struct Pair {
    poller: Poller,
    link: Uuid,
    devices: [Uuid; 2],
    ports: [Uuid; 2],
}

impl Pair {
    fn db(&self) -> &PgPool {
        &self.poller.db
    }

    /// Dua perangkat `up` dengan port 1 yang `up`, dan satu kanal notifikasi.
    async fn new(db: &PgPool, ports: [u16; 2]) -> AnyResult<Self> {
        let poller = poller(db)?;
        let names = ["SW-PAMAH-01", "SW-MAHADIR-01"];
        let devices = [
            device(&poller, names[0], ports[0]).await?,
            device(&poller, names[1], ports[1]).await?,
        ];
        sqlx::query("UPDATE devices SET status = 'up'")
            .execute(db)
            .await?;
        let mut interfaces = [Uuid::nil(); 2];
        for (id, device) in interfaces.iter_mut().zip(devices) {
            *id = sqlx::query_scalar(
                "INSERT INTO interfaces (device_id, if_index, if_name, admin_status, oper_status)
                 VALUES ($1, 1, 'sfp-sfpplus1', 1, 1) RETURNING id",
            )
            .bind(device)
            .fetch_one(db)
            .await?;
        }
        let link = sqlx::query_scalar(
            "INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id,
                                        b_interface_id, status)
             VALUES ('POP Pamah -> POP Mahadir', $1, $2, $3, $4, 'up') RETURNING id",
        )
        .bind(devices[0])
        .bind(interfaces[0])
        .bind(devices[1])
        .bind(interfaces[1])
        .fetch_one(db)
        .await?;
        sqlx::query(
            "INSERT INTO notification_channels (name, provider, target) VALUES ('x', 'telegram', '1')",
        )
        .execute(db)
        .await?;
        Ok(Self {
            poller,
            link,
            devices,
            ports: interfaces,
        })
    }

    async fn status(&self) -> AnyResult<String> {
        Ok(
            sqlx::query_scalar("SELECT status FROM network_links WHERE id = $1")
                .bind(self.link)
                .fetch_one(self.db())
                .await?,
        )
    }

    async fn until(&self, expected: &str) -> AnyResult<Duration> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(12) {
            if self.status().await? == expected {
                return Ok(start.elapsed());
            }
            sleep(Duration::from_millis(20)).await;
        }
        Err(format!("status {} seharusnya {expected}", self.status().await?).into())
    }

    /// Baris pertama tiap pesan.
    async fn titles(&self) -> AnyResult<Vec<String>> {
        let texts = self.texts().await?;
        Ok(texts
            .iter()
            .filter_map(|t| t.lines().next()?.split(' ').next().map(str::to_owned))
            .collect())
    }

    async fn texts(&self) -> AnyResult<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT payload_json ->> 'text' FROM notification_outbox ORDER BY id",
        )
        .fetch_all(self.db())
        .await?)
    }

    async fn alerts(&self) -> AnyResult<Vec<(String, String)>> {
        Ok(sqlx::query_as(
            "SELECT rule_type, status FROM alerts WHERE link_id IS NOT NULL ORDER BY triggered_at",
        )
        .fetch_all(self.db())
        .await?)
    }

    /// Seperti yang dikirim collector.
    async fn report(&self, side: usize, state: LinkState, at: OffsetDateTime) -> AnyResult<()> {
        let event = Event::LinkEvent {
            device_id: self.devices[side],
            interface_id: Some(self.ports[side]),
            state,
            source: LinkSource::Trap,
            at,
        };
        Ok(publish(self.db(), &event).await?)
    }

    /// Ubah status kedua port langsung di database, lalu terapkan.
    async fn apply(&self, a: i32, b: i32) -> AnyResult<()> {
        for (port, oper) in self.ports.iter().zip([a, b]) {
            sqlx::query("UPDATE interfaces SET oper_status = $2 WHERE id = $1")
                .bind(port)
                .bind(oper as i16)
                .execute(self.db())
                .await?;
        }
        correlate::apply(self.db(), &self.poller.zone, self.link, Cause::default()).await?;
        Ok(())
    }

    async fn tend(&self) -> AnyResult<Vec<Uuid>> {
        Ok(correlate::tend(self.db(), &self.poller.zone).await?)
    }

    async fn sql(&self, query: &'static str) -> AnyResult<()> {
        sqlx::query(query).execute(self.db()).await?;
        Ok(())
    }
}

struct Lab {
    pair: Pair,
    mibs: [Mib; 2],
    agents: Vec<Running>,
    verifier: JoinHandle<()>,
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.verifier.abort();
    }
}

async fn lab(db: &PgPool) -> AnyResult<Lab> {
    let mibs = [Mib::switch(), Mib::switch()];
    let agents = vec![agent(&mibs[0], 0)?, agent(&mibs[1], 0)?];
    let pair = Pair::new(db, [agents[0].port, agents[1].port]).await?;
    let verifier = tokio::spawn(verify::run(pair.poller.clone()));
    // Beri waktu LISTEN terpasang.
    sleep(Duration::from_millis(300)).await;
    Ok(Lab {
        pair,
        mibs,
        agents,
        verifier,
    })
}

fn port(mib: &Mib, state: i32) {
    mib.set(&[2, 2, 1, 8, 1], Value::Integer(state));
}

#[sqlx::test(migrations = "../../migrations")]
async fn both_sides_down_sends_one_message_each_way(db: PgPool) -> AnyResult<()> {
    let lab = lab(&db).await?;
    let pair = &lab.pair;
    let cut = OffsetDateTime::now_utc();
    lab.mibs.iter().for_each(|m| port(m, DOWN));
    pair.report(0, LinkState::Down, cut).await?;
    pair.report(1, LinkState::Down, OffsetDateTime::now_utc())
        .await?;
    let elapsed = pair.until("down").await?;
    println!("laporan sampai status down: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    // Waktu gangguan adalah waktu laporan diterima, bukan waktu selesai diperiksa.
    let since: OffsetDateTime = sqlx::query_scalar("SELECT down_since FROM network_links")
        .fetch_one(&db)
        .await?;
    assert!((since - cut).abs() < time::Duration::milliseconds(1));

    lab.mibs.iter().for_each(|m| port(m, UP));
    for side in 0..2 {
        pair.report(side, LinkState::Up, OffsetDateTime::now_utc())
            .await?;
    }
    pair.until("up").await?;
    // Lewat satu pemeriksaan berkala: tidak boleh ada pesan tambahan.
    sleep(Duration::from_secs(6)).await;
    let texts = pair.texts().await?;
    assert_eq!(pair.titles().await?, ["[DOWN]", "[UP]"], "{texts:?}");
    let clock = pair.poller.zone.date_time(cut)?;
    for part in [
        "[DOWN] Jalur POP Pamah -> POP Mahadir",
        "Status: DOWN (kedua sisi terputus)",
        &format!("Waktu: {clock}"),
        "Sisi A: SW-PAMAH-01 | sfp-sfpplus1 | DOWN",
        "Sisi B: SW-MAHADIR-01 | sfp-sfpplus1 | DOWN",
        "Pemicu: SNMP Trap + Verifikasi",
    ] {
        assert!(texts[0].contains(part), "{part}: {}", texts[0]);
    }
    assert!(texts[1].contains("Durasi Down: 0m "), "{}", texts[1]);
    assert_eq!(
        pair.alerts().await?,
        [("link_down".to_owned(), "resolved".to_owned())]
    );
    // Alert tiap port juga tidak hilang karena verifikasi mendahului polling.
    let ports: i64 =
        sqlx::query_scalar("SELECT count(*) FROM alerts WHERE rule_type = 'interface_down'")
            .fetch_one(&db)
            .await?;
    assert_eq!(ports, 2);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_side_down_is_degraded_then_worsens(db: PgPool) -> AnyResult<()> {
    let lab = lab(&db).await?;
    let pair = &lab.pair;
    port(&lab.mibs[0], DOWN);
    pair.report(0, LinkState::Down, OffsetDateTime::now_utc())
        .await?;
    let elapsed = pair.until("degraded").await?;
    // Sisi B diberi satu detik untuk menyusul.
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
    assert_eq!(pair.titles().await?, ["[DEGRADED]"]);
    // Tanpa laporan: ditemukan dari pembacaan polling.
    port(&lab.mibs[1], DOWN);
    pair.sql("UPDATE interfaces SET oper_status = 2").await?;
    pair.until("down").await?;
    assert_eq!(pair.titles().await?, ["[DEGRADED]", "[DOWN]"]);
    assert_eq!(
        pair.alerts().await?,
        [("link_down".to_owned(), "open".to_owned())]
    );
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_lost_far_switch_does_not_hide_the_outage(db: PgPool) -> AnyResult<()> {
    let mut lab = lab(&db).await?;
    lab.agents.pop();
    port(&lab.mibs[0], DOWN);
    let pair = &lab.pair;
    pair.report(0, LinkState::Down, OffsetDateTime::now_utc())
        .await?;
    let elapsed = pair.until("down").await?;
    println!("switch lawan hilang, sampai status down: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    let texts = pair.texts().await?;
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("sisi lain tidak terjangkau"));
    assert!(texts[0].contains("SW-MAHADIR-01 | sfp-sfpplus1 | TIDAK TERJANGKAU"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_false_report_changes_nothing(db: PgPool) -> AnyResult<()> {
    let lab = lab(&db).await?;
    lab.pair
        .report(0, LinkState::Down, OffsetDateTime::now_utc())
        .await?;
    // Semua pembacaan ulang selesai dalam empat detik.
    sleep(Duration::from_millis(4500)).await;
    assert_eq!(lab.pair.status().await?, "up");
    assert!(lab.pair.titles().await?.is_empty());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn flapping_is_announced_once(db: PgPool) -> AnyResult<()> {
    let pair = Pair::new(&db, [161, 162]).await?;
    for _ in 0..6 {
        pair.apply(DOWN, DOWN).await?;
        pair.apply(UP, UP).await?;
    }
    pair.apply(DOWN, DOWN).await?;
    let normal = ["[DOWN]", "[UP]", "[DOWN]", "[UP]", "[DOWN]"];
    assert_eq!(pair.titles().await?, [&normal[..], &["[FLAPPING"]].concat());
    // Riwayatnya tetap lengkap.
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM network_link_events")
        .fetch_one(&db)
        .await?;
    assert_eq!(recorded, 13);
    pair.tend().await?;
    assert_eq!(pair.titles().await?.len(), 6);

    // Tenang dalam keadaan putus: dikabarkan stabil, lalu menjadi gangguan biasa.
    pair.sql("UPDATE network_links SET suppressed_until = now()")
        .await?;
    pair.tend().await?;
    pair.tend().await?;
    let titles = pair.titles().await?;
    assert_eq!(titles[6..], ["[STABIL]", "[DOWN]"], "{titles:?}");
    let active: Vec<String> =
        sqlx::query_scalar("SELECT rule_type FROM alerts WHERE status <> 'resolved'")
            .fetch_all(&db)
            .await?;
    assert_eq!(active, ["link_down"]);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn maintenance_holds_messages_until_it_ends(db: PgPool) -> AnyResult<()> {
    let pair = Pair::new(&db, [161, 162]).await?;
    // Maintenance di switch B juga menahan pesan jalurnya.
    pair.sql(
        "UPDATE devices SET maintenance_until = now() + interval '1 hour'
         WHERE name = 'SW-MAHADIR-01'",
    )
    .await?;
    pair.apply(DOWN, DOWN).await?;
    pair.apply(UP, UP).await?;
    pair.apply(DOWN, DOWN).await?;
    pair.tend().await?;
    assert!(pair.titles().await?.is_empty());
    assert_eq!(pair.alerts().await?.len(), 2);

    pair.sql("UPDATE devices SET maintenance_until = now()")
        .await?;
    pair.tend().await?;
    pair.tend().await?;
    assert_eq!(pair.titles().await?, ["[DOWN]"]);

    // Pulih selama maintenance: kabarnya ditunda, bukan dibuang.
    pair.sql("UPDATE network_links SET maintenance_until = now() + interval '1 hour'")
        .await?;
    pair.apply(UP, UP).await?;
    let held: bool = sqlx::query_scalar(
        "SELECT next_retry_at > now() + interval '50 minutes' FROM notification_outbox
         ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&db)
    .await?;
    assert!(held);
    Ok(())
}

/// Tanpa catatan ini, jalur yang dimatikan saat putus tampak putus terus sampai diaktifkan lagi.
#[sqlx::test(migrations = "../../migrations")]
async fn a_disabled_link_is_recorded_as_unknown(db: PgPool) -> AnyResult<()> {
    let pair = Pair::new(&db, [161, 162]).await?;
    pair.apply(DOWN, DOWN).await?;
    pair.sql("UPDATE network_links SET enabled = false").await?;
    pair.tend().await?;
    pair.tend().await?;
    pair.sql("UPDATE network_links SET enabled = true").await?;
    pair.apply(UP, UP).await?;
    let history: Vec<String> =
        sqlx::query_scalar("SELECT status FROM network_link_events ORDER BY at, id")
            .fetch_all(&db)
            .await?;
    assert_eq!(history, ["down", "unknown", "up"]);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn removed_links_leave_no_open_alert(db: PgPool) -> AnyResult<()> {
    let pair = Pair::new(&db, [161, 162]).await?;
    for query in [
        "UPDATE network_links SET enabled = false",
        "DELETE FROM network_links",
    ] {
        pair.sql("UPDATE network_links SET enabled = true").await?;
        pair.apply(DOWN, DOWN).await?;
        pair.sql(query).await?;
        assert!(pair.tend().await?.is_empty());
        let open: i64 =
            sqlx::query_scalar("SELECT count(*) FROM alerts WHERE status <> 'resolved'")
                .fetch_one(&db)
                .await?;
        assert_eq!(open, 0, "{query}");
    }
    Ok(())
}

async fn poll(pair: &Pair, state: &mut DeviceState) -> AnyResult<()> {
    let target = Target::find(pair.db(), pair.devices[0])
        .await?
        .ok_or("perangkat hilang")?;
    let rules = Rules::load(pair.db()).await?;
    pair.poller.poll(&target, state, &rules).await;
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_older_poll_does_not_undo_a_verification(db: PgPool) -> AnyResult<()> {
    let mib = Mib::switch();
    let agent = agent(&mib, 0)?;
    let pair = Pair::new(&db, [agent.port, 162]).await?;
    let oper = "SELECT oper_status FROM interfaces ORDER BY device_id = (SELECT id FROM devices
                WHERE name = 'SW-PAMAH-01') DESC, if_index LIMIT 1";
    // Verifikasi yang selesai setelah polling ini mulai membaca.
    sqlx::query(
        "UPDATE interfaces SET oper_status = 2, status_read_at = now() + interval '1 minute'
         WHERE id = $1",
    )
    .bind(pair.ports[0])
    .execute(&db)
    .await?;
    poll(&pair, &mut DeviceState::default()).await?;
    let state: i16 = sqlx::query_scalar(oper).fetch_one(&db).await?;
    assert_eq!(state, 2);
    // Satu detik lebih awal, supaya selisih kecil jam database tidak berpengaruh.
    pair.sql("UPDATE interfaces SET status_read_at = now() - interval '1 second'")
        .await?;
    poll(&pair, &mut DeviceState::default()).await?;
    let state: i16 = sqlx::query_scalar(oper).fetch_one(&db).await?;
    assert_eq!(state, 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn weak_light_raises_an_alert(db: PgPool) -> AnyResult<()> {
    let mib = Mib::switch();
    let table = |column, value| mib.put(&[4, 1, 14988, 1, 1, 19, 1, 1, column, 9], value);
    mib.set(
        &[1, 2, 0],
        Value::ObjectIdentifier(oid!(1, 3, 6, 1, 4, 1, 14988, 1)),
    );
    table(2, Value::OctetString("Gi0/1".into()));
    table(6, Value::Integer(41));
    table(7, Value::Integer(3300));
    table(10, Value::Integer(-12_400));
    table(11, Value::OctetString("OEM".into()));
    let agent = agent(&mib, 0)?;
    let pair = Pair::new(&db, [agent.port, 162]).await?;
    poll(&pair, &mut DeviceState::default()).await?;
    let stored: (Option<String>, Option<f32>, Option<f32>, bool, bool) = sqlx::query_as(
        "SELECT o.sfp_vendor, o.rx_power_dbm, o.tx_power_dbm, o.is_supported, i.is_sfp
         FROM interface_optics o JOIN interfaces i ON i.id = o.interface_id",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(stored, (Some("OEM".into()), Some(-12.4), None, true, true));

    pair.sql("UPDATE interface_optics SET rx_warn_low_dbm = -20, rx_crit_low_dbm = -25")
        .await?;
    let alert = async || -> AnyResult<Vec<(String, String)>> {
        Ok(
            sqlx::query_as("SELECT severity, status FROM alerts WHERE rule_type = 'optical_power'")
                .fetch_all(&db)
                .await?,
        )
    };
    for (rx, severity, status) in [
        (-21_800, "warning", "open"),
        (-26_000, "critical", "open"),
        (-15_000, "critical", "resolved"),
    ] {
        table(10, Value::Integer(rx));
        // Keadaan baru berarti SFP langsung dibaca lagi, tanpa menunggu lima menit.
        poll(&pair, &mut DeviceState::default()).await?;
        assert_eq!(alert().await?, [(severity.into(), status.into())], "{rx}");
    }
    let texts = pair.texts().await?;
    assert!(
        texts[0].starts_with("[OPTIC CRITICAL] SW-PAMAH-01 - Gi0/1 | RX: -26.0 dBm (Batas: -25.0"),
        "{texts:?}"
    );

    // SFP dicabut: nilainya kosong, batasnya tetap.
    table(2, Value::OctetString("port lain".into()));
    poll(&pair, &mut DeviceState::default()).await?;
    let left: (Option<f32>, bool, Option<f32>) =
        sqlx::query_as("SELECT rx_power_dbm, is_supported, rx_warn_low_dbm FROM interface_optics")
            .fetch_one(&db)
            .await?;
    assert_eq!(left, (None, false, Some(-20.0)));
    Ok(())
}
