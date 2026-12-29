//! Tabel rencana v2.1: POP, jalur, SFP, outbox, log, dan heartbeat.

use std::borrow::Cow;

use nms_shared::crypto::SecretCipher;
use nms_shared::db::{MIGRATOR, limit_device_logs, maintain_device_logs};
use secrecy::ExposeSecret;
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use sqlx::migrate::Migrator;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn port(db: &PgPool, host: &str, index: i32) -> Result<(Uuid, Uuid), sqlx::Error> {
    sqlx::query(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ($1, $1, 'v2c')
         ON CONFLICT DO NOTHING",
    )
    .bind(host)
    .execute(db)
    .await?;
    sqlx::query_as(
        "INSERT INTO interfaces (device_id, if_index)
         SELECT id, $2 FROM devices WHERE hostname_or_ip = $1 RETURNING device_id, id",
    )
    .bind(host)
    .bind(index)
    .fetch_one(db)
    .await
}

async fn link(db: &PgPool, a: (Uuid, Uuid), b: (Uuid, Uuid)) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id)
         VALUES ('POP Pamah -> POP Mahadir', $1, $2, $3, $4) RETURNING id",
    )
    .bind(a.0)
    .bind(a.1)
    .bind(b.0)
    .bind(b.1)
    .fetch_one(db)
    .await
}

async fn run(db: &PgPool, sql: &'static str) -> Result<u64, sqlx::Error> {
    sqlx::query(sql)
        .execute(db)
        .await
        .map(|done| done.rows_affected())
}

fn kind<T>(result: Result<T, sqlx::Error>) -> Option<ErrorKind> {
    match result {
        Err(sqlx::Error::Database(e)) => Some(e.kind()),
        _ => None,
    }
}

macro_rules! assert_kind {
    ($result:expr, $kind:ident) => {
        assert!(matches!(kind($result), Some(ErrorKind::$kind)))
    };
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_port_belongs_to_one_link(db: PgPool) -> TestResult {
    let pamah = port(&db, "pamah", 2).await?;
    let mahadir = port(&db, "mahadir", 1).await?;
    let third = port(&db, "ketiga", 1).await?;
    assert_kind!(link(&db, pamah, pamah).await, CheckViolation);
    // Port milik perangkat lain.
    assert_kind!(
        link(&db, (mahadir.0, pamah.1), third).await,
        ForeignKeyViolation
    );
    link(&db, pamah, mahadir).await?;
    assert_kind!(link(&db, pamah, third).await, UniqueViolation);
    // Port yang sama, tetapi di sisi sebaliknya.
    assert_kind!(link(&db, third, pamah).await, UniqueViolation);
    assert_kind!(link(&db, mahadir, third).await, UniqueViolation);
    // Menukar sisi jalur yang sama tetap boleh.
    let swapped = run(
        &db,
        "UPDATE network_links SET a_device_id = b_device_id, a_interface_id = b_interface_id,
             b_device_id = a_device_id, b_interface_id = a_interface_id",
    );
    assert_eq!(swapped.await?, 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_links_cannot_share_a_port(db: PgPool) -> TestResult {
    let shared = port(&db, "a", 1).await?;
    let (one, two) = (port(&db, "b", 1).await?, port(&db, "c", 1).await?);
    let results = tokio::join!(link(&db, shared, one), link(&db, two, shared));
    let created = [results.0.is_ok(), results.1.is_ok()];
    assert_eq!(created.iter().filter(|ok| **ok).count(), 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_link_that_is_down_knows_since_when(db: PgPool) -> TestResult {
    let (a, b) = (port(&db, "a", 1).await?, port(&db, "b", 1).await?);
    link(&db, a, b).await?;
    let blind = run(&db, "UPDATE network_links SET status = 'down'").await;
    assert_kind!(blind, CheckViolation);
    run(
        &db,
        "UPDATE network_links SET status = 'down', down_since = now()",
    )
    .await?;
    // Alert tetap ada setelah jalurnya dihapus.
    run(
        &db,
        "INSERT INTO alerts (device_id, link_id, rule_type, severity, message, dedup_key)
         SELECT a_device_id, id, 'link_down', 'critical', 'putus', 'link' FROM network_links",
    )
    .await?;
    run(&db, "DELETE FROM network_links").await?;
    let orphaned = run(&db, "UPDATE alerts SET message = 'x' WHERE link_id IS NULL").await?;
    assert_eq!(orphaned, 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_pop_with_devices_cannot_be_deleted(db: PgPool) -> TestResult {
    port(&db, "a", 1).await?;
    run(
        &db,
        "INSERT INTO pops (name, code) VALUES ('POP Pamah', 'PMH')",
    )
    .await?;
    let again = run(&db, "INSERT INTO pops (name) VALUES ('pop pamah')").await;
    assert_kind!(again, UniqueViolation);
    run(&db, "UPDATE devices SET pop_id = (SELECT id FROM pops)").await?;
    assert!(run(&db, "DELETE FROM pops").await.is_err());
    run(&db, "UPDATE devices SET pop_id = NULL").await?;
    assert_eq!(run(&db, "DELETE FROM pops").await?, 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn optical_limits_are_ordered(db: PgPool) -> TestResult {
    port(&db, "a", 1).await?;
    run(
        &db,
        "INSERT INTO interface_optics (interface_id, is_supported, rx_power_dbm, rx_warn_low_dbm, rx_crit_low_dbm)
         SELECT id, true, -12.4, -20, -23 FROM interfaces",
    )
    .await?;
    let reversed = run(&db, "UPDATE interface_optics SET rx_crit_low_dbm = -18").await;
    assert_kind!(reversed, CheckViolation);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn outbox_holds_each_event_once(db: PgPool) -> TestResult {
    let no_url = run(
        &db,
        "INSERT INTO notification_channels (name, provider, target) VALUES ('NOC', 'waha', '1@g.us')",
    );
    assert_kind!(no_url.await, CheckViolation);

    let key = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    let cipher = SecretCipher::from_base64(&key.into())?;
    let id = Uuid::new_v4();
    let context = format!("{id}:secret");
    let url = cipher.encrypt(&"http://waha:3000".into(), &format!("{id}:base_url"))?;
    let secret = cipher.encrypt(&"token-wa".into(), &context)?;
    let stored: Vec<u8> = sqlx::query_scalar(
        "INSERT INTO notification_channels (id, name, provider, base_url_enc, target, secret_enc)
         VALUES ($1, 'NOC', 'waha', $2, '1@g.us', $3) RETURNING secret_enc",
    )
    .bind(id)
    .bind(url)
    .bind(secret)
    .fetch_one(&db)
    .await?;
    assert_eq!(
        cipher.decrypt(&stored, &context)?.expose_secret(),
        "token-wa"
    );

    let queue = "INSERT INTO notification_outbox (channel_id, dedup_key, payload_json)
                 SELECT id, 'link:1:down', '{}' FROM notification_channels";
    run(&db, queue).await?;
    assert_kind!(run(&db, queue).await, UniqueViolation);
    let unsent = run(&db, "UPDATE notification_outbox SET status = 'sent'").await;
    assert_kind!(unsent, CheckViolation);
    Ok(())
}

/// Partisi untuk hari yang sudah lewat; yang asli hanya dibuat untuk hari ini dan sesudahnya.
async fn past_day(db: &PgPool, age: i32) -> TestResult {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DO $$ DECLARE d date := (now() AT TIME ZONE 'UTC')::date - {age}; BEGIN
             EXECUTE format('CREATE TABLE %I PARTITION OF device_logs FOR VALUES FROM (%L) TO (%L)',
                 'device_logs_' || to_char(d, 'YYYYMMDD'), d || ' 00:00+00', (d + 1) || ' 00:00+00');
         END $$"
    )))
    .execute(db)
    .await?;
    Ok(())
}

const LOG: &str = "INSERT INTO device_logs (source_ip, severity, message) VALUES ('192.168.10.2', 3, 'port down')";

#[sqlx::test(migrations = "../../migrations")]
async fn logs_are_partitioned_and_expire(db: PgPool) -> TestResult {
    // Tanpa partisi, log tidak boleh hilang diam-diam.
    assert!(run(&db, LOG).await.is_err());
    assert_eq!(maintain_device_logs(&db, 14).await?, 0);
    assert_eq!(maintain_device_logs(&db, 14).await?, 0);
    run(&db, LOG).await?;
    run(
        &db,
        "INSERT INTO device_logs (source_ip, message, received_at)
         VALUES ('192.168.10.2', 'minggu depan', now() + interval '7 days')",
    )
    .await?;
    // Tepat di batas retensi disimpan, sehari sebelumnya dibuang.
    for (age, expected) in [(14, 0), (15, 1)] {
        past_day(&db, age).await?;
        assert_eq!(maintain_device_logs(&db, 14).await?, expected, "{age} hari");
    }
    assert!(maintain_device_logs(&db, 0).await.is_err());
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM device_logs")
        .fetch_one(&db)
        .await?;
    assert_eq!(left, 2);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_oldest_logs_go_first_when_they_take_too_much_space(db: PgPool) -> TestResult {
    maintain_device_logs(&db, 14).await?;
    for age in 1..=3 {
        past_day(&db, age).await?;
    }
    // Sekitar 1 MB per hari, hari ini termasuk.
    run(
        &db,
        "INSERT INTO device_logs (source_ip, message, received_at)
         SELECT '192.168.10.2', repeat(md5(n::text || d), 30), now() - make_interval(days => d)
         FROM generate_series(0, 3) d, generate_series(1, 1000) n",
    )
    .await?;
    let (dropped, all) = limit_device_logs(&db, i64::MAX).await?;
    assert_eq!(dropped, 0);
    assert_eq!(limit_device_logs(&db, all).await?, (0, all));
    let (dropped, used) = limit_device_logs(&db, all - 1).await?;
    assert_eq!(dropped, 1);
    assert!(used < all);
    let oldest: i32 = sqlx::query_scalar(
        "SELECT max((now() AT TIME ZONE 'UTC')::date - (received_at AT TIME ZONE 'UTC')::date) FROM device_logs",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(oldest, 2);
    // Hari ini tidak pernah dibuang, dan log berikutnya tetap punya tempat.
    let (dropped, used) = limit_device_logs(&db, 1).await?;
    assert_eq!(dropped, 2);
    assert!(used > 1);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM device_logs")
        .fetch_one(&db)
        .await?;
    assert_eq!(left, 1000);
    run(&db, LOG).await?;
    assert!(limit_device_logs(&db, 0).await.is_err());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn logs_outlive_their_device(db: PgPool) -> TestResult {
    port(&db, "a", 1).await?;
    maintain_device_logs(&db, 14).await?;
    run(
        &db,
        "INSERT INTO device_logs (device_id, source_ip, message) SELECT id, '10.0.0.1', 'x' FROM devices",
    )
    .await?;
    run(&db, "DELETE FROM devices").await?;
    let kept = run(
        &db,
        "UPDATE device_logs SET message = 'y' WHERE device_id IS NULL",
    );
    assert_eq!(kept.await?, 1);
    Ok(())
}

/// Server produksi sudah memakai migrasi 0001-0006 dan berisi data.
#[sqlx::test(migrations = false)]
async fn upgrades_a_database_with_data(db: PgPool) -> TestResult {
    let old: Vec<_> = MIGRATOR
        .iter()
        .filter(|m| m.version <= 6)
        .cloned()
        .collect();
    assert_eq!(old.len(), 6);
    let old = Migrator {
        migrations: Cow::Owned(old),
        ..Migrator::DEFAULT
    };
    old.run(&db).await?;
    port(&db, "lama", 1).await?;
    run(
        &db,
        "INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key)
         SELECT device_id, id, 'interface_down', 'warning', 'lama', 'lama' FROM interfaces",
    )
    .await?;
    MIGRATOR.run(&db).await?;
    let kept: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM alerts a JOIN interfaces i ON i.id = a.interface_id
         JOIN devices d ON d.id = i.device_id
         WHERE a.link_id IS NULL AND NOT i.is_sfp AND d.pop_id IS NULL",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(kept, 1);
    Ok(())
}
