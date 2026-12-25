//! Uji SNMP ke perangkat di balik VPN dititipkan API ke worker.

use nms_shared::credentials;
use nms_shared::crypto::SecretCipher;
use nms_shared::snmp::{Credentials, probe};
use nms_worker::probes;
use sqlx::PgPool;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

#[sqlx::test(migrations = "../../migrations")]
async fn vpn_devices_are_probed_by_the_worker(db: PgPool) -> TestResult {
    let cipher = SecretCipher::from_base64(&"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWY=".into())?;
    let mut tx = db.begin().await?;
    // Tidak ada agen di port ini, jadi jawabannya timeout; yang diuji siapa yang menjawab.
    let device: Uuid = sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_port, snmp_version)
         VALUES ('sw', '127.0.0.9', 9, 'v2c') RETURNING id",
    )
    .fetch_one(&mut *tx)
    .await?;
    let access = Credentials::V2c {
        community: "uji".into(),
    };
    credentials::store(&mut tx, &cipher, device, &access).await?;
    tx.commit().await?;
    sqlx::query(
        "INSERT INTO vpn_peers (name, public_key, preshared_key_enc, tunnel_ip, allowed_subnets)
         VALUES ('Pamah', repeat('A', 44), '', '10.99.10.2', '{127.0.0.8/29}')",
    )
    .execute(&db)
    .await?;
    let code = async || -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let result = probe::run_reachable(&db, &cipher, device).await?;
        assert!(!result.success);
        Ok(result.error.ok_or("tanpa galat")?.code)
    };
    assert_eq!(code().await?, "worker_unavailable");
    let worker = tokio::spawn(probes::run(db.clone(), cipher.clone()));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(code().await?, "timeout");
    worker.abort();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM snmp_tests")
        .fetch_one(&db)
        .await?;
    assert_eq!(left, 0);
    Ok(())
}
