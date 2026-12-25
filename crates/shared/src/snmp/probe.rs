//! Uji SNMP sekali jalan ke perangkat terdaftar. Perangkat di balik VPN diuji worker, karena `api` tidak
//! masuk ke jaringan itu; permintaan dan hasilnya lewat tabel `snmp_tests`.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use super::{Credentials, SnmpError, SystemInfo, probe};
use crate::crypto::SecretCipher;
use crate::{AppError, credentials, vpn};

/// Kanal `NOTIFY`; isinya id permintaan.
pub const CHANNEL: &str = "nms_snmp_tests";
const TIMEOUT: Duration = Duration::from_secs(3);
const RETRIES: u32 = 1;
/// Lebih lama dari uji terburuk di worker.
const ANSWER: Duration = Duration::from_secs(12);
const DNS_TIMEOUT: Duration = Duration::from_secs(2);

/// Perangkat yang tidak menjawab adalah hasil uji yang sah.
#[derive(Serialize, Deserialize)]
pub struct TestResult {
    pub success: bool,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<TestError>,
}

#[derive(Serialize, Deserialize)]
pub struct TestError {
    pub code: String,
    pub message: String,
}

async fn target(db: &PgPool, device: Uuid) -> Result<(String, u16), AppError> {
    let (host, port): (String, i32) =
        sqlx::query_as("SELECT hostname_or_ip, snmp_port FROM devices WHERE id = $1")
            .bind(device)
            .fetch_one(db)
            .await?;
    let port = u16::try_from(port).map_err(|_| AppError::Inconsistent("port SNMP"))?;
    Ok((host, port))
}

/// Uji dari proses ini.
pub async fn run(db: &PgPool, cipher: &SecretCipher, device: Uuid) -> Result<TestResult, AppError> {
    let (host, port) = target(db, device).await?;
    let credentials = credentials::load(db, cipher, device).await?;
    let start = Instant::now();
    let result = probe(&host, port, &credentials, TIMEOUT, RETRIES).await;
    let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (system, error) = match result {
        Ok(system) => (Some(system), None),
        Err(error) => (None, Some(explain(&error, &credentials))),
    };
    Ok(TestResult {
        success: error.is_none(),
        duration_ms,
        system,
        error,
    })
}

/// Uji dari proses yang bisa menjangkau perangkatnya.
pub async fn run_reachable(
    db: &PgPool,
    cipher: &SecretCipher,
    device: Uuid,
) -> Result<TestResult, AppError> {
    let (host, port) = target(db, device).await?;
    let ips: Vec<IpAddr> = match host.parse() {
        Ok(ip) => vec![ip],
        Err(_) => match timeout(DNS_TIMEOUT, tokio::net::lookup_host((host, port))).await {
            Ok(Ok(found)) => found.map(|a| a.ip()).collect(),
            // `run` melaporkan kegagalan ini ke pengguna.
            _ => Vec::new(),
        },
    };
    if vpn::covers(db, &ips).await? {
        delegate(db, device).await
    } else {
        run(db, cipher, device).await
    }
}

async fn delegate(db: &PgPool, device: Uuid) -> Result<TestResult, AppError> {
    let start = Instant::now();
    // Sisa permintaan yang tidak pernah diambil hasilnya.
    sqlx::query("DELETE FROM snmp_tests WHERE requested_at < now() - interval '1 minute'")
        .execute(db)
        .await?;
    let id: Uuid = sqlx::query_scalar(
        "WITH test AS (INSERT INTO snmp_tests (device_id) VALUES ($1) RETURNING id)
         SELECT id FROM test, pg_notify($2, test.id::text)",
    )
    .bind(device)
    .bind(CHANNEL)
    .fetch_one(db)
    .await?;
    while start.elapsed() < ANSWER {
        sleep(Duration::from_millis(100)).await;
        let result: Option<String> = sqlx::query_scalar(
            "DELETE FROM snmp_tests WHERE id = $1 AND result_json IS NOT NULL
             RETURNING result_json::text",
        )
        .bind(id)
        .fetch_optional(db)
        .await?;
        if let Some(result) = result {
            return serde_json::from_str(&result)
                .map_err(|_| AppError::Inconsistent("hasil uji SNMP tidak terbaca"));
        }
    }
    sqlx::query("DELETE FROM snmp_tests WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(TestResult {
        success: false,
        duration_ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
        system: None,
        error: Some(TestError {
            code: "worker_unavailable".into(),
            message: "perangkat ini berada di balik VPN, dan worker yang mengujinya tidak menjawab"
                .into(),
        }),
    })
}

/// Kerjakan satu permintaan di worker. Tiap permintaan hanya dikerjakan sekali.
pub async fn answer(db: &PgPool, cipher: &SecretCipher, id: Uuid) -> Result<(), AppError> {
    let device: Option<Uuid> = sqlx::query_scalar(
        "UPDATE snmp_tests SET claimed = true WHERE id = $1 AND NOT claimed RETURNING device_id",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some(device) = device else { return Ok(()) };
    let result = run(db, cipher, device).await?;
    let result = serde_json::to_string(&result)
        .map_err(|_| AppError::Inconsistent("hasil uji SNMP tidak bisa ditulis"))?;
    sqlx::query("UPDATE snmp_tests SET result_json = $2::jsonb WHERE id = $1")
        .bind(id)
        .bind(result)
        .execute(db)
        .await?;
    Ok(())
}

fn explain(error: &SnmpError, credentials: &Credentials) -> TestError {
    let code = match error {
        SnmpError::Resolve => "resolve",
        SnmpError::ForbiddenAddress => "forbidden_address",
        SnmpError::Timeout => "timeout",
        SnmpError::UnknownUser => "unknown_user",
        SnmpError::WrongAuth => "wrong_auth",
        SnmpError::InvalidCredentials(_) => "invalid_credentials",
        SnmpError::Protocol(_) => "protocol",
    };
    // Untuk kesalahan ini perangkat diam saja, jadi sebutkan kemungkinannya.
    let hint = match (error, credentials) {
        (SnmpError::Timeout, Credentials::V2c { .. }) => {
            ". Periksa alamat, port, community, dan izin akses SNMP di perangkat"
        }
        (SnmpError::Timeout, Credentials::V3 { .. }) => {
            ". Periksa alamat, port, protokol dan password privacy, serta izin akses SNMP di perangkat"
        }
        _ => "",
    };
    TestError {
        code: code.into(),
        message: format!("{error}{hint}"),
    }
}
