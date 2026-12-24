//! Menjalankan migrasi dari database kosong, lalu menguji constraint pentingnya.

use sqlx::PgPool;
use uuid::Uuid;

type TestResult = Result<(), sqlx::Error>;

async fn device(db: &PgPool, host: &str) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ('sw', $1, 'v2c') RETURNING id",
    )
    .bind(host)
    .fetch_one(db)
    .await
}

async fn interface(db: &PgPool, device: Uuid, index: i32) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar("INSERT INTO interfaces (device_id, if_index) VALUES ($1, $2) RETURNING id")
        .bind(device)
        .bind(index)
        .fetch_one(db)
        .await
}

/// Nama kelas pelanggaran: unik, check, atau foreign key.
fn violation<T>(result: Result<T, sqlx::Error>) -> Option<sqlx::error::ErrorKind> {
    match result {
        Err(sqlx::Error::Database(e)) => Some(e.kind()),
        _ => None,
    }
}

macro_rules! assert_violation {
    ($result:expr, $kind:ident) => {
        assert!(matches!(
            violation($result),
            Some(sqlx::error::ErrorKind::$kind)
        ))
    };
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicates_are_rejected(db: PgPool) -> TestResult {
    let sw = device(&db, "sw1.lan").await?;
    assert_violation!(device(&db, "SW1.LAN").await, UniqueViolation);
    interface(&db, sw, 1).await?;
    assert_violation!(interface(&db, sw, 1).await, UniqueViolation);

    // Aturan global bawaan sudah diisi migrasi 0005.
    let rule = "INSERT INTO alert_rules (rule_type, severity) VALUES ('device_down', 'critical')";
    assert_violation!(sqlx::query(rule).execute(&db).await, UniqueViolation);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn counter64_maximum_fits(db: PgPool) -> TestResult {
    let sw = device(&db, "sw1").await?;
    let port = interface(&db, sw, 1).await?;
    let stored: String = sqlx::query_scalar(
        "INSERT INTO interface_metrics (interface_id, collected_at, rx_octets)
         VALUES ($1, now(), $2::numeric) RETURNING rx_octets::text",
    )
    .bind(port)
    .bind(u64::MAX.to_string())
    .fetch_one(&db)
    .await?;
    assert_eq!(stored, u64::MAX.to_string());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleting_a_device_removes_its_data(db: PgPool) -> TestResult {
    let sw = device(&db, "sw1").await?;
    let port = interface(&db, sw, 1).await?;
    sqlx::query("INSERT INTO interface_metrics (interface_id, collected_at) VALUES ($1, now())")
        .bind(port)
        .execute(&db)
        .await?;
    sqlx::query("DELETE FROM devices WHERE id = $1")
        .bind(sw)
        .execute(&db)
        .await?;
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM interfaces) + (SELECT count(*) FROM interface_metrics)",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(left, 0);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_one_active_alert_per_condition(db: PgPool) -> TestResult {
    let sw = device(&db, "sw1").await?;
    let open = || {
        sqlx::query(
            "INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key)
             VALUES ($1, 'device_down', 'critical', 'mati', 'device:1:down')",
        )
        .bind(sw)
        .execute(&db)
    };
    open().await?;
    assert_violation!(open().await, UniqueViolation);
    sqlx::query("UPDATE alerts SET status = 'acknowledged'")
        .execute(&db)
        .await?;
    assert_violation!(open().await, UniqueViolation);
    sqlx::query("UPDATE alerts SET status = 'resolved', resolved_at = now()")
        .execute(&db)
        .await?;
    open().await?;
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn credentials_must_be_complete(db: PgPool) -> TestResult {
    let sw = device(&db, "sw1").await?;
    let insert = |columns: &'static str, values: &'static str| {
        let sql = format!(
            "INSERT INTO device_snmp_credentials (device_id, {columns}) VALUES ($1, {values})"
        );
        let db = db.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(sw)
                .execute(&db)
                .await
        }
    };
    let both = insert(
        "community_enc, v3_username, v3_security_level",
        "'\\x01', 'u', 'noAuthNoPriv'",
    );
    assert_violation!(both.await, CheckViolation);
    let no_key = insert(
        "v3_username, v3_security_level, v3_auth_protocol",
        "'u', 'authNoPriv', 'sha256'",
    );
    assert_violation!(no_key.await, CheckViolation);
    let no_level = insert("v3_username", "'u'");
    assert_violation!(no_level.await, CheckViolation);
    insert(
        "v3_username, v3_security_level, v3_auth_protocol, v3_auth_key_enc, v3_priv_protocol, v3_priv_key_enc",
        "'u', 'authPriv', 'sha256', '\\x01', 'aes128', '\\x01'",
    )
    .await?;
    Ok(())
}
