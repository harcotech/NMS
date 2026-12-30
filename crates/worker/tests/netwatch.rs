//! Netwatch dari agen SNMP tiruan sampai pesan di antrean. Nilainya sama dengan jawaban RouterOS 7.25.3.

mod common;

use std::time::{Duration, Instant};

use async_snmp::Value;
use common::{AnyResult, Mib, agent, device, poller};
use nms_worker::netwatch::{self, routers};
use nms_worker::services::release_paused;
use sqlx::PgPool;
use tokio::time::sleep;
use uuid::Uuid;

type TestResult = AnyResult<()>;

const UP: i32 = 2;
const DOWN: i32 = 1;

/// Satu Netwatch jenis icmp.
fn ping(mib: &Mib, index: u32, name: &str, status: i32, tests: u32) {
    let set = |column, value| {
        mib.put(&[4, 1, 14988, 1, 1, 26, 1, 1, column, index], value);
    };
    let (loss, rtt) = if status == UP { (0, 18_031) } else { (1000, 0) };
    set(2, Value::OctetString(name.to_owned().into()));
    set(3, Value::OctetString(format!("8.8.8.{index}").into()));
    set(4, Value::Integer(1));
    set(5, Value::Integer(status));
    set(7, Value::Counter32(tests));
    set(12, Value::Gauge32(loss));
    set(13, Value::Gauge32(rtt));
}

async fn mikrotik(db: &PgPool, port: u16) -> AnyResult<Uuid> {
    let id = device(&poller(db)?, "MikroTik Pusat", port).await?;
    sqlx::query("UPDATE devices SET sys_object_id = '1.3.6.1.4.1.14988.1' WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO notification_channels (name, provider, target, min_severity)
         VALUES ('Grup', 'telegram', '-1', 'critical')",
    )
    .execute(db)
    .await?;
    Ok(id)
}

async fn monitor(db: &PgPool, router: Uuid, key: &str) -> TestResult {
    sqlx::query(
        "INSERT INTO services (name, kind, target, device_id) VALUES ($1, 'netwatch', $1, $2)",
    )
    .bind(key)
    .bind(router)
    .execute(db)
    .await?;
    Ok(())
}

async fn statuses(db: &PgPool) -> AnyResult<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT name || ' ' || status FROM services ORDER BY name")
            .fetch_all(db)
            .await?,
    )
}

async fn texts(db: &PgPool) -> AnyResult<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT payload_json ->> 'text' FROM notification_outbox ORDER BY id")
            .fetch_all(db)
            .await?,
    )
}

async fn until(db: &PgPool, expected: &[&str]) -> AnyResult<Duration> {
    let start = Instant::now();
    loop {
        let now = statuses(db).await?;
        if now == expected {
            return Ok(start.elapsed());
        }
        if start.elapsed() > Duration::from_secs(30) {
            return Err(format!("{now:?}, seharusnya {expected:?}").into());
        }
        sleep(Duration::from_millis(50)).await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_upstream_outage_seen_by_the_router_is_announced(db: PgPool) -> TestResult {
    let mib = Mib::switch();
    ping(&mib, 1, "Google DNS", UP, 1);
    ping(&mib, 2, "Meta", UP, 1);
    ping(&mib, 3, "Tidak dipantau", UP, 1);
    let running = agent(&mib, 0)?;
    let router = mikrotik(&db, running.port).await?;
    monitor(&db, router, "Google DNS").await?;
    monitor(&db, router, "Meta").await?;
    let task = tokio::spawn(netwatch::run(poller(&db)?));
    until(&db, &["Google DNS up", "Meta up"]).await?;
    let first: (Option<f64>, Option<f64>, i64) = sqlx::query_as(
        "SELECT latency_ms, loss_percent, count(*) OVER () FROM service_checks LIMIT 1",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(first, (Some(18.031), Some(0.0), 2));
    assert!(texts(&db).await?.is_empty());

    ping(&mib, 1, "Google DNS", DOWN, 2);
    ping(&mib, 2, "Meta", DOWN, 2);
    ping(&mib, 3, "Tidak dipantau", DOWN, 2);
    let taken = until(&db, &["Google DNS down", "Meta down"]).await?;
    assert!(taken < Duration::from_secs(12), "{taken:?}");
    ping(&mib, 1, "Google DNS", UP, 3);
    ping(&mib, 2, "Meta", UP, 3);
    until(&db, &["Google DNS up", "Meta up"]).await?;
    task.abort();

    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 4, "{sent:?}");
    for text in &sent[..2] {
        assert!(text.starts_with("[DOWN] "), "{text}");
        assert!(
            text.ends_with(
                "Sebab: tidak menjawab ping\nDari: MikroTik Pusat\nTujuan down: 2 dari 2"
            ),
            "{text}"
        );
    }
    for text in &sent[2..] {
        assert!(
            text.starts_with("[UP] ") && text.ends_with("\nDari: MikroTik Pusat"),
            "{text}"
        );
    }
    let alert: String = sqlx::query_scalar("SELECT message FROM alerts ORDER BY message LIMIT 1")
        .fetch_one(&db)
        .await?;
    assert_eq!(
        alert,
        "Google DNS dari MikroTik Pusat down: tidak menjawab ping"
    );
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_list_follows_the_router(db: PgPool) -> TestResult {
    let mib = Mib::switch();
    ping(&mib, 1, "Google DNS", UP, 1);
    ping(&mib, 2, "Ganda", UP, 1);
    ping(&mib, 3, "Ganda", UP, 1);
    ping(&mib, 4, "", UP, 1);
    let running = agent(&mib, 0)?;
    let router = mikrotik(&db, running.port).await?;
    // Perangkat lain tidak dibaca.
    device(&poller(&db)?, "Switch", 9).await?;
    assert_eq!(routers(&db).await?.len(), 1);
    monitor(&db, router, "Ganda").await?;
    let task = tokio::spawn(netwatch::run(poller(&db)?));
    let listed = async || -> AnyResult<Vec<(String, i32)>> {
        Ok(
            sqlx::query_as("SELECT key, copies FROM netwatch_probes ORDER BY key")
                .fetch_all(&db)
                .await?,
        )
    };
    let pick = |list: &[(&str, i32)]| -> Vec<(String, i32)> {
        list.iter().map(|(k, n)| ((*k).to_owned(), *n)).collect()
    };
    let wait = async |expected: Vec<(String, i32)>| -> TestResult {
        for _ in 0..400 {
            if listed().await? == expected {
                return Ok(());
            }
            sleep(Duration::from_millis(50)).await;
        }
        Err(format!("{:?}", listed().await?).into())
    };
    wait(pick(&[
        ("Ganda", 2),
        ("Google DNS", 1),
        ("icmp 8.8.8.4", 1),
    ]))
    .await?;
    let error: Option<String> = sqlx::query_scalar("SELECT last_error FROM services")
        .fetch_one(&db)
        .await?;
    assert!(error.is_some_and(|e| e.contains("beri nama berbeda")));
    ping(&mib, 3, "Meta", UP, 1);
    wait(pick(&[
        ("Ganda", 1),
        ("Google DNS", 1),
        ("Meta", 1),
        ("icmp 8.8.8.4", 1),
    ]))
    .await?;
    until(&db, &["Ganda up"]).await?;
    task.abort();
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_disabled_router_does_not_leave_an_outage_open(db: PgPool) -> TestResult {
    let mib = Mib::switch();
    ping(&mib, 1, "Google DNS", DOWN, 1);
    let running = agent(&mib, 0)?;
    let router = mikrotik(&db, running.port).await?;
    monitor(&db, router, "Google DNS").await?;
    let task = tokio::spawn(netwatch::run(poller(&db)?));
    until(&db, &["Google DNS down"]).await?;
    sqlx::query("UPDATE devices SET enabled = false")
        .execute(&db)
        .await?;
    let zone = poller(&db)?.zone;
    release_paused(&db, &zone).await?;
    release_paused(&db, &zone).await?;
    assert_eq!(statuses(&db).await?, ["Google DNS unknown"]);
    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].starts_with("[SELESAI] Google DNS\nPemantauan dijeda."));
    // Pembacaan yang masih berjalan tidak membukanya lagi.
    sleep(Duration::from_secs(6)).await;
    assert_eq!(statuses(&db).await?, ["Google DNS unknown"]);
    task.abort();
    // Riwayatnya milik perangkat itu.
    sqlx::query("DELETE FROM devices").execute(&db).await?;
    assert!(statuses(&db).await?.is_empty());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn maintenance_holds_the_messages(db: PgPool) -> TestResult {
    let mib = Mib::switch();
    ping(&mib, 1, "Google DNS", UP, 1);
    ping(&mib, 2, "Meta", UP, 1);
    let running = agent(&mib, 0)?;
    let router = mikrotik(&db, running.port).await?;
    monitor(&db, router, "Google DNS").await?;
    monitor(&db, router, "Meta").await?;
    sqlx::query("UPDATE devices SET maintenance_until = now() + interval '1 hour'")
        .execute(&db)
        .await?;
    let task = tokio::spawn(netwatch::run(poller(&db)?));
    until(&db, &["Google DNS up", "Meta up"]).await?;
    ping(&mib, 1, "Google DNS", DOWN, 2);
    ping(&mib, 2, "Meta", DOWN, 2);
    until(&db, &["Google DNS down", "Meta down"]).await?;
    // Pulih sebelum maintenance selesai: grup tidak perlu tahu.
    ping(&mib, 2, "Meta", UP, 3);
    until(&db, &["Google DNS down", "Meta up"]).await?;
    assert!(texts(&db).await?.is_empty());

    sqlx::query("UPDATE devices SET maintenance_until = NULL")
        .execute(&db)
        .await?;
    for _ in 0..300 {
        if !texts(&db).await?.is_empty() {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    ping(&mib, 1, "Google DNS", UP, 3);
    until(&db, &["Google DNS up", "Meta up"]).await?;
    task.abort();
    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].starts_with("[DOWN] Google DNS\n"));
    assert!(sent[0].ends_with("Tujuan down: 1 dari 2"), "{}", sent[0]);
    assert!(sent[1].starts_with("[UP] Google DNS\n"));
    Ok(())
}
