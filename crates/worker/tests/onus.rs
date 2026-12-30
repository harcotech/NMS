//! ONU pelanggan di OLT terhadap agen SNMP lokal dan database sungguhan.

mod common;

use std::sync::atomic::Ordering;

use async_snmp::{Oid, Value};
use common::{AnyResult, Mib, Running, agent, device, poller};
use nms_worker::poll::{DeviceState, Poller, Target};
use nms_worker::rules::Rules;
use sqlx::PgPool;
use uuid::Uuid;

const DOWN: i32 = 2;
/// ifIndex ONU pertama di `vsol`.
const FIRST: u32 = 8;

fn text(value: &str) -> Value {
    Value::OctetString(value.to_owned().into())
}

fn port(mib: &Mib, index: u32, name: &str, oper: i32) {
    // V1600D mengisi ifDescr port fisiknya dengan satu spasi.
    mib.set(&[2, 2, 1, 2, index], text(" "));
    mib.set(&[2, 2, 1, 7, index], Value::Integer(1));
    mib.set(&[2, 2, 1, 8, index], Value::Integer(oper));
    mib.set(&[31, 1, 1, 1, 1, index], text(name));
    mib.set(&[31, 1, 1, 1, 6, index], Value::Counter64(1000));
    mib.set(&[31, 1, 1, 1, 10, index], Value::Counter64(2000));
    mib.set(&[31, 1, 1, 1, 15, index], Value::Gauge32(1000));
}

/// Susunan port dari rekaman Vsol V1600D asli: enam belas ONU menyusul sesudah port dan VLAN.
fn vsol() -> Mib {
    let mib = Mib::default();
    mib.set(&[1, 1, 0], text("V1600D"));
    let id = [1, 3, 6, 1, 4, 1, 37950, 1, 1, 5, 10, 14, 1];
    mib.set(
        &[1, 2, 0],
        Value::ObjectIdentifier(Oid::from(id.as_slice())),
    );
    mib.set(&[1, 3, 0], Value::TimeTicks(566_843_939));
    let ports = [
        ("GE0/1", DOWN),
        ("GE0/2", DOWN),
        ("GE0/3", 1),
        ("GE0/4", DOWN),
        ("EPON0/1", 1),
        ("EPON0/2", DOWN),
        ("vlan1200", 1),
    ];
    for (index, (name, oper)) in (1..).zip(ports) {
        port(&mib, index, name, oper);
    }
    for onu in 1..=16 {
        port(&mib, FIRST - 1 + onu, &format!("EPON0/1:{onu}"), 1);
    }
    mib
}

struct Olt {
    poller: Poller,
    id: Uuid,
    state: DeviceState,
    mib: Mib,
    _agent: Running,
}

impl Olt {
    async fn new(db: &PgPool, mib: Mib) -> AnyResult<Self> {
        let agent = agent(&mib, 0)?;
        let poller = poller(db)?;
        let id = device(&poller, "OLT Pusat", agent.port).await?;
        Ok(Self {
            poller,
            id,
            state: DeviceState::default(),
            mib,
            _agent: agent,
        })
    }

    async fn poll(&mut self) -> AnyResult<()> {
        let target = Target::find(&self.poller.db, self.id)
            .await?
            .ok_or("perangkat tidak ada")?;
        let rules = Rules::load(&self.poller.db).await?;
        self.poller.poll(&target, &mut self.state, &rules).await;
        Ok(())
    }

    /// Ubah status ONU bernomor `onus`.
    fn turn(&self, onus: impl IntoIterator<Item = u32>, oper: i32) {
        for onu in onus {
            let index = FIRST - 1 + onu;
            self.mib.set(&[2, 2, 1, 8, index], Value::Integer(oper));
        }
    }

    /// (pesan, status) dari semua alert, terlama dulu.
    async fn alerts(&self) -> AnyResult<Vec<(String, String)>> {
        Ok(
            sqlx::query_as("SELECT message, status FROM alerts ORDER BY triggered_at, message")
                .fetch_all(&self.poller.db)
                .await?,
        )
    }

    /// Jumlah ONU (online, semuanya).
    async fn count(&self) -> AnyResult<(i64, i64)> {
        Ok(
            sqlx::query_as("SELECT count(*) FILTER (WHERE is_online), count(*) FROM onus")
                .fetch_one(&self.poller.db)
                .await?,
        )
    }
}

fn alert(message: &str, status: &str) -> (String, String) {
    (message.into(), status.into())
}

#[sqlx::test(migrations = "../../migrations")]
async fn onus_are_not_ports(db: PgPool) -> AnyResult<()> {
    for walk_only in [false, true] {
        sqlx::query("DELETE FROM devices").execute(&db).await?;
        let mib = vsol();
        mib.1.store(walk_only, Ordering::Relaxed);
        let mut olt = Olt::new(&db, mib).await?;
        olt.poll().await?;
        olt.poll().await?;
        type Port = (String, Option<i16>, Option<i16>, Option<i64>, i64);
        let ports: Vec<Port> = sqlx::query_as(
            "SELECT if_name, admin_status, oper_status, speed_bps,
                    (SELECT count(*) FROM interface_metrics m
                     WHERE m.interface_id = i.id AND m.tx_bps = 0)
             FROM interfaces i ORDER BY if_index",
        )
        .fetch_all(&db)
        .await?;
        let names: Vec<&str> = ports.iter().map(|p| p.0.as_str()).collect();
        let expected = [
            "GE0/1", "GE0/2", "GE0/3", "GE0/4", "EPON0/1", "EPON0/2", "vlan1200",
        ];
        assert_eq!(names, expected);
        let pon = ("EPON0/1".into(), Some(1), Some(1), Some(1_000_000_000), 1);
        assert_eq!(ports[4], pon);
        assert_eq!(ports[5].2, Some(2));

        assert_eq!(olt.count().await?, (16, 16));
        let linked: (String, i64) = sqlx::query_as(
            "SELECT i.if_name, count(*) FROM onus o JOIN interfaces i ON i.id = o.interface_id
             GROUP BY i.if_name",
        )
        .fetch_one(&db)
        .await?;
        assert_eq!(linked, ("EPON0/1".into(), 16));
        assert!(olt.alerts().await?.is_empty());
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_many_onus_dropping_together_raise_an_alert(db: PgPool) -> AnyResult<()> {
    let mut olt = Olt::new(&db, vsol()).await?;
    // Sudah mati sejak awal: bukan ONU yang putus.
    olt.turn(11..=16, DOWN);
    olt.poll().await?;
    assert_eq!(olt.count().await?, (10, 16));

    olt.turn([1], DOWN);
    olt.poll().await?;
    assert_eq!(olt.count().await?, (9, 16));
    assert!(olt.alerts().await?.is_empty());

    // Tiga ditandai offline, satu hilang dari tabel: bersama yang tadi menjadi lima.
    olt.turn(2..=4, DOWN);
    olt.mib.remove_port(FIRST + 4);
    olt.poll().await?;
    let message = "OLT Pusat EPON0/1: 5 ONU putus bersamaan, 5 dari 16 masih online";
    assert_eq!(olt.alerts().await?, [alert(message, "open")]);
    let (rule, severity, port): (String, String, String) = sqlx::query_as(
        "SELECT a.rule_type, a.severity, i.if_name
         FROM alerts a JOIN interfaces i ON i.id = a.interface_id",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(
        (rule.as_str(), severity.as_str(), port.as_str()),
        ("onu_drop", "critical", "EPON0/1")
    );
    let missing: (bool, bool) = sqlx::query_as(
        "SELECT is_online, changed_at IS NOT NULL FROM onus WHERE number = 5 AND NOT is_online",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(missing, (false, true));

    // Belum sebagian besar yang kembali.
    olt.turn(1..=2, 1);
    olt.poll().await?;
    assert_eq!(olt.alerts().await?, [alert(message, "open")]);
    olt.turn(3..=3, 1);
    olt.poll().await?;
    assert_eq!(olt.alerts().await?, [alert(message, "resolved")]);
    olt.poll().await?;
    assert_eq!(olt.alerts().await?.len(), 1);
    assert_eq!(olt.count().await?, (8, 16));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_closed_alert_stays_closed_until_more_drop(db: PgPool) -> AnyResult<()> {
    let mut olt = Olt::new(&db, vsol()).await?;
    olt.poll().await?;
    olt.turn(1..=6, DOWN);
    olt.poll().await?;
    assert_eq!(olt.alerts().await?.len(), 1);
    sqlx::query("UPDATE alerts SET status = 'resolved', resolved_at = now()")
        .execute(&db)
        .await?;
    olt.poll().await?;
    assert_eq!(olt.alerts().await?.len(), 1);
    olt.turn([7], DOWN);
    olt.poll().await?;
    let alerts = olt.alerts().await?;
    let message = "OLT Pusat EPON0/1: 7 ONU putus bersamaan, 9 dari 16 masih online";
    assert_eq!(alerts.last(), Some(&alert(message, "open")));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_dead_pon_is_reported_once(db: PgPool) -> AnyResult<()> {
    let mut olt = Olt::new(&db, vsol()).await?;
    olt.poll().await?;
    olt.turn(1..=16, DOWN);
    olt.mib.set(&[2, 2, 1, 8, 5], Value::Integer(DOWN));
    olt.poll().await?;
    let down = "OLT Pusat EPON0/1 down";
    assert_eq!(olt.alerts().await?, [alert(down, "open")]);
    assert_eq!(olt.count().await?, (0, 16));
    olt.mib.set(&[2, 2, 1, 8, 5], Value::Integer(1));
    olt.turn(1..=16, 1);
    olt.poll().await?;
    assert_eq!(olt.alerts().await?, [alert(down, "resolved")]);

    // Port PON yang tidak dipantau tidak mengabarkan apa pun, jadi ONU-nya yang mengabarkan.
    sqlx::query("UPDATE interfaces SET is_monitored = false")
        .execute(&db)
        .await?;
    olt.turn(1..=16, DOWN);
    olt.mib.set(&[2, 2, 1, 8, 5], Value::Integer(DOWN));
    olt.poll().await?;
    let message = "OLT Pusat EPON0/1: 16 ONU putus bersamaan, 0 dari 16 masih online";
    assert_eq!(olt.alerts().await?.last(), Some(&alert(message, "open")));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_restarted_olt_gets_time_to_bring_its_onus_back(db: PgPool) -> AnyResult<()> {
    let mut olt = Olt::new(&db, vsol()).await?;
    olt.poll().await?;
    let uptime = |minutes: u32| Value::TimeTicks(minutes * 6000);
    olt.mib.set(&[1, 3, 0], uptime(1));
    olt.turn(1..=16, DOWN);
    olt.poll().await?;
    assert_eq!(olt.count().await?, (0, 16));
    olt.turn(1..=8, 1);
    olt.mib.set(&[1, 3, 0], uptime(5));
    olt.poll().await?;
    assert!(olt.alerts().await?.is_empty());
    // Yang belum kembali setelah sepuluh menit memang putus.
    olt.mib.set(&[1, 3, 0], uptime(11));
    olt.poll().await?;
    let message = "OLT Pusat EPON0/1: 8 ONU putus bersamaan, 8 dari 16 masih online";
    assert_eq!(olt.alerts().await?, [alert(message, "open")]);
    Ok(())
}

fn hioso_status(mib: &Mib, pon: u32, onu: u32, value: i32) {
    let column = [4, 1, 25355, 3, 2, 6, 3, 2, 1, 39, 1, pon, onu];
    mib.put(&column, Value::Integer(value));
}

/// Perangkat yang mengaku sebagai net-snmp di Linux, dengan 13 ONU di tabel Hioso.
fn net_snmp(ports: &[&str]) -> Mib {
    let mib = Mib::default();
    mib.set(&[1, 1, 0], text("Linux"));
    let id = [1, 3, 6, 1, 4, 1, 8072, 3, 2, 10];
    mib.set(
        &[1, 2, 0],
        Value::ObjectIdentifier(Oid::from(id.as_slice())),
    );
    mib.set(&[1, 3, 0], Value::TimeTicks(8_640_000));
    for (index, name) in (1..).zip(ports) {
        port(&mib, index, name, 1);
    }
    for onu in 1..=6 {
        hioso_status(&mib, 1, onu, 1);
        hioso_status(&mib, 2, onu, 1);
    }
    hioso_status(&mib, 2, 7, 2);
    mib
}

/// Tabelnya ada, jadi hitungan nol berarti server itu memang tidak ditanyai.
#[sqlx::test(migrations = "../../migrations")]
async fn a_linux_server_is_not_asked_for_onus(db: PgPool) -> AnyResult<()> {
    let mut server = Olt::new(&db, net_snmp(&["lo", "eth0", "docker0", "ppp0"])).await?;
    server.poll().await?;
    assert_eq!(server.count().await?, (0, 0));
    let ports: i64 = sqlx::query_scalar("SELECT count(*) FROM interfaces")
        .fetch_one(&db)
        .await?;
    assert_eq!(ports, 4);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn hioso_lists_its_onus_in_its_own_table(db: PgPool) -> AnyResult<()> {
    let mib = net_snmp(&["G1", "PON1", "PON2", "Pon-Nni1"]);
    let mut olt = Olt::new(&db, mib.clone()).await?;
    olt.poll().await?;
    assert_eq!(olt.count().await?, (12, 13));
    for onu in 1..=5 {
        hioso_status(&mib, 2, onu, 2);
    }
    olt.poll().await?;
    let message = "OLT Pusat PON 2: 5 ONU putus bersamaan, 1 dari 7 masih online";
    assert_eq!(olt.alerts().await?, [alert(message, "open")]);
    let port: String = sqlx::query_scalar(
        "SELECT i.if_name FROM alerts a JOIN interfaces i ON i.id = a.interface_id",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(port, "PON2");
    Ok(())
}

/// Bagian migrasi 0026 yang membuang baris ONU lama.
#[sqlx::test(migrations = "../../migrations")]
async fn the_migration_removes_only_onu_rows(db: PgPool) -> AnyResult<()> {
    sqlx::raw_sql(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ('a', 'a', 'v2c');
         INSERT INTO interfaces (device_id, if_index, if_name)
         SELECT d.id, n, label FROM devices d, unnest(ARRAY['EPON0/1', 'EPON0/1:1', 'eth0:1',
             'GPON0/2:64', 'Pon-Nni1', '<pppoe-epon:5>', 'epon-olt:x']) WITH ORDINALITY t (label, n)",
    )
    .execute(&db)
    .await?;
    let migration = include_str!("../../../migrations/0026_onus.sql");
    let at = migration
        .find("DELETE FROM interfaces")
        .ok_or("perintah hapus tidak ada")?;
    sqlx::raw_sql(&migration[at..]).execute(&db).await?;
    let left: Vec<String> = sqlx::query_scalar("SELECT if_name FROM interfaces ORDER BY if_index")
        .fetch_all(&db)
        .await?;
    let expected = [
        "EPON0/1",
        "eth0:1",
        "Pon-Nni1",
        "<pppoe-epon:5>",
        "epon-olt:x",
    ];
    assert_eq!(left, expected);
    Ok(())
}
