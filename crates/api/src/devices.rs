//! Inventaris perangkat dan uji koneksi SNMP.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use nms_shared::credentials;
use nms_shared::snmp::{
    self, AuthProtocol, Credentials, PrivProtocol, SecurityLevel, SnmpError, SnmpVersion,
    SystemInfo,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use validator::{Validate, ValidationError};

use crate::AppState;
use crate::auth::{Admin, CurrentUser, Operator};
use crate::credentials::CredentialsInput;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery, default_limit, nullable};
use crate::limit::Key;
use crate::users::Role;

const TEST_TIMEOUT: Duration = Duration::from_secs(3);
const TEST_RETRIES: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum DeviceStatus {
    Unknown,
    Up,
    Down,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Device {
    id: Uuid,
    name: String,
    hostname_or_ip: String,
    vendor: Option<String>,
    model: Option<String>,
    snmp_port: i32,
    poll_interval_sec: i32,
    enabled: bool,
    status: DeviceStatus,
    pop_id: Option<Uuid>,
    pop_name: Option<String>,
    /// `null` bila tidak sedang maintenance.
    #[serde(with = "time::serde::rfc3339::option")]
    maintenance_until: Option<OffsetDateTime>,
    sys_descr: Option<String>,
    sys_object_id: Option<String>,
    sys_uptime_cs: Option<i64>,
    sys_name: Option<String>,
    sys_location: Option<String>,
    sys_contact: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    last_polled_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    last_seen_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
    #[sqlx(flatten)]
    snmp: SnmpSummary,
}

/// Hanya menyatakan rahasia mana yang tersimpan, tidak pernah isinya.
#[derive(Serialize, sqlx::FromRow)]
struct SnmpSummary {
    #[sqlx(rename = "snmp_version")]
    version: SnmpVersion,
    has_community: bool,
    #[sqlx(rename = "v3_username")]
    username: Option<String>,
    #[sqlx(rename = "v3_security_level")]
    security_level: Option<SecurityLevel>,
    #[sqlx(rename = "v3_auth_protocol")]
    auth_protocol: Option<AuthProtocol>,
    has_auth_password: bool,
    #[sqlx(rename = "v3_priv_protocol")]
    priv_protocol: Option<PrivProtocol>,
    has_priv_password: bool,
}

macro_rules! select_device {
    ($tail:literal) => {
        concat!(
            "SELECT d.id, d.name, d.hostname_or_ip, d.vendor, d.model, d.snmp_port,
                    d.poll_interval_sec, d.enabled, d.status, d.sys_descr, d.sys_object_id,
                    d.sys_uptime_cs, d.sys_name, d.sys_location, d.sys_contact,
                    d.last_polled_at, d.last_seen_at, d.created_at, d.updated_at,
                    d.pop_id, p.name AS pop_name,
                    CASE WHEN d.maintenance_until > now() THEN d.maintenance_until END
                        AS maintenance_until,
                    d.snmp_version, c.v3_username, c.v3_security_level, c.v3_auth_protocol,
                    c.v3_priv_protocol,
                    c.community_enc IS NOT NULL AS has_community,
                    c.v3_auth_key_enc IS NOT NULL AS has_auth_password,
                    c.v3_priv_key_enc IS NOT NULL AS has_priv_password
             FROM devices d LEFT JOIN device_snmp_credentials c ON c.device_id = d.id
                  LEFT JOIN pops p ON p.id = d.pop_id ",
            $tail
        )
    };
}

/// Alamat IP satu perangkat, atau nama host sesuai RFC 1123.
fn check_host(host: &str) -> Result<(), ValidationError> {
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let valid = match host.parse::<IpAddr>() {
        Ok(ip) => snmp::is_allowed_address(ip),
        // Hanya angka dan titik berarti IPv4 yang salah tulis, bukan nama host.
        Err(_) => {
            host.len() <= 253
                && host.split('.').all(label)
                && !host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        }
    };
    if valid {
        Ok(())
    } else {
        Err(ValidationError::new("host")
            .with_message("bukan alamat IP atau nama host yang valid".into()))
    }
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewDevice {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: String,
    #[validate(custom(function = check_host))]
    hostname_or_ip: String,
    #[validate(length(max = 128, message = "maksimal 128 karakter"))]
    vendor: Option<String>,
    #[validate(length(max = 128, message = "maksimal 128 karakter"))]
    model: Option<String>,
    #[serde(default = "default_port")]
    #[validate(range(min = 1, max = 65535, message = "harus 1 sampai 65535"))]
    snmp_port: i32,
    #[serde(default = "default_interval")]
    #[validate(range(min = 10, max = 86400, message = "harus 10 sampai 86400 detik"))]
    poll_interval_sec: i32,
    #[serde(default = "default_enabled")]
    enabled: bool,
    pop_id: Option<Uuid>,
    snmp: CredentialsInput,
}

fn default_port() -> i32 {
    161
}

fn default_interval() -> i32 {
    60
}

fn default_enabled() -> bool {
    true
}

/// Alamat, port, dan kredensial hanya boleh diubah admin: operator yang bisa mengganti
/// alamat dapat mengarahkan community tersimpan ke host miliknya sendiri.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DevicePatch {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: Option<String>,
    #[validate(custom(function = check_host))]
    hostname_or_ip: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(max = 128, message = "maksimal 128 karakter"))]
    vendor: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(max = 128, message = "maksimal 128 karakter"))]
    model: Option<Option<String>>,
    #[validate(range(min = 1, max = 65535, message = "harus 1 sampai 65535"))]
    snmp_port: Option<i32>,
    #[validate(range(min = 10, max = 86400, message = "harus 10 sampai 86400 detik"))]
    poll_interval_sec: Option<i32>,
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "nullable")]
    pop_id: Option<Option<Uuid>>,
    snmp: Option<CredentialsInput>,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    #[serde(default = "default_limit")]
    #[validate(range(min = 1, max = 200, message = "harus 1 sampai 200"))]
    limit: i64,
    #[serde(default)]
    #[validate(range(min = 0, message = "tidak boleh negatif"))]
    offset: i64,
    #[validate(length(max = 128, message = "maksimal 128 karakter"))]
    search: Option<String>,
    status: Option<DeviceStatus>,
    pop_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct DeviceList {
    items: Vec<Device>,
    total: i64,
}

macro_rules! matching {
    () => {
        "WHERE ($1::text IS NULL OR strpos(lower(d.name), lower($1)) > 0
                                 OR strpos(lower(d.hostname_or_ip), lower($1)) > 0)
           AND ($2::text IS NULL OR d.status = $2)
           AND ($3::uuid IS NULL OR d.pop_id = $3) "
    };
}

pub async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<DeviceList>> {
    const ITEMS: &str = concat!(
        select_device!(""),
        matching!(),
        "ORDER BY lower(d.name), d.id LIMIT $4 OFFSET $5"
    );
    const TOTAL: &str = concat!("SELECT count(*) FROM devices d ", matching!());
    let items = sqlx::query_as(ITEMS)
        .bind(&filter.search)
        .bind(filter.status)
        .bind(filter.pop_id)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&state.db)
        .await?;
    let total = sqlx::query_scalar(TOTAL)
        .bind(&filter.search)
        .bind(filter.status)
        .bind(filter.pop_id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(DeviceList { items, total }))
}

pub async fn find(db: impl sqlx::PgExecutor<'_>, id: Uuid) -> ApiResult<Device> {
    sqlx::query_as(select_device!("WHERE d.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

pub async fn get(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Device>> {
    find(&state.db, id).await.map(Json)
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewDevice>,
) -> ApiResult<(StatusCode, Json<Device>)> {
    let credentials = Credentials::try_from(input.snmp)?;
    let id = Uuid::new_v4();
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "INSERT INTO devices (id, name, hostname_or_ip, vendor, model, snmp_version, snmp_port,
                              poll_interval_sec, enabled, pop_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(input.name)
    .bind(input.hostname_or_ip)
    .bind(input.vendor)
    .bind(input.model)
    .bind(credentials.version())
    .bind(input.snmp_port)
    .bind(input.poll_interval_sec)
    .bind(input.enabled)
    .bind(input.pop_id)
    .execute(&mut *tx)
    .await?;
    credentials::store(&mut tx, &state.cipher, id, &credentials).await?;
    let device = find(&mut *tx, id).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, device = %id, "perangkat dibuat");
    Ok((StatusCode::CREATED, Json(device)))
}

pub async fn update(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<DevicePatch>,
) -> ApiResult<Json<Device>> {
    let connection_changed =
        input.hostname_or_ip.is_some() || input.snmp_port.is_some() || input.snmp.is_some();
    if connection_changed && actor.role != Role::Admin {
        return Err(ApiError::Forbidden);
    }
    let credentials = input.snmp.map(Credentials::try_from).transpose()?;
    let mut tx = state.db.begin().await?;
    // Status lama tidak berlaku lagi bila tujuan atau kredensialnya berubah.
    let updated = sqlx::query(
        "UPDATE devices SET
             name = coalesce($2, name),
             hostname_or_ip = coalesce($3, hostname_or_ip),
             vendor = CASE WHEN $4 THEN $5 ELSE vendor END,
             model = CASE WHEN $6 THEN $7 ELSE model END,
             snmp_port = coalesce($8, snmp_port),
             poll_interval_sec = coalesce($9, poll_interval_sec),
             enabled = coalesce($10, enabled),
             snmp_version = coalesce($11, snmp_version),
             status = CASE WHEN $12 THEN 'unknown' ELSE status END,
             consecutive_failures = CASE WHEN $12 THEN 0 ELSE consecutive_failures END,
             pop_id = CASE WHEN $13 THEN $14 ELSE pop_id END
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.name)
    .bind(input.hostname_or_ip)
    .bind(input.vendor.is_some())
    .bind(input.vendor.flatten())
    .bind(input.model.is_some())
    .bind(input.model.flatten())
    .bind(input.snmp_port)
    .bind(input.poll_interval_sec)
    .bind(input.enabled)
    .bind(credentials.as_ref().map(Credentials::version))
    .bind(connection_changed)
    .bind(input.pop_id.is_some())
    .bind(input.pop_id.flatten())
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    if let Some(credentials) = &credentials {
        credentials::store(&mut tx, &state.cipher, id, credentials).await?;
    }
    let device = find(&mut *tx, id).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, device = %id, connection_changed, "perangkat diubah");
    Ok(Json(device))
}

pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let deleted = sqlx::query("DELETE FROM devices WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(actor = %actor.id, device = %id, "perangkat dihapus");
    Ok(StatusCode::NO_CONTENT)
}

/// Perangkat yang tidak menjawab adalah hasil uji yang sah, jadi tetap 200.
#[derive(Serialize)]
pub struct TestResult {
    success: bool,
    duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<SystemInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<TestError>,
}

#[derive(Serialize)]
struct TestError {
    code: &'static str,
    message: String,
}

pub async fn test_snmp(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<TestResult>> {
    state.limits.test_snmp.check(Key::User(actor.id))?;
    let device = find(&state.db, id).await?;
    let credentials = credentials::load(&state.db, &state.cipher, id).await?;
    let port = u16::try_from(device.snmp_port).map_err(ApiError::internal)?;
    let start = Instant::now();
    let result = snmp::probe(
        &device.hostname_or_ip,
        port,
        &credentials,
        TEST_TIMEOUT,
        TEST_RETRIES,
    )
    .await;
    let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    tracing::info!(actor = %actor.id, device = %id, success = result.is_ok(), "uji SNMP");
    let (system, error) = match result {
        Ok(system) => (Some(system), None),
        Err(error) => (None, Some(explain(&error, &credentials))),
    };
    Ok(Json(TestResult {
        success: error.is_none(),
        duration_ms,
        system,
        error,
    }))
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
        code,
        message: format!("{error}{hint}"),
    }
}

#[cfg(test)]
mod tests {
    use super::check_host;

    #[test]
    fn host_validation() {
        for good in [
            "10.0.0.1",
            "2001:db8::1",
            "sw-01",
            "sw1.kantor.example",
            "3com",
        ] {
            assert!(check_host(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            " ",
            "0.0.0.0",
            "224.0.0.1",
            "10.0.0",
            "10.0.0.256",
            "1",
            "-sw",
            "sw-",
            "a..b",
            "sw_1",
            "http://sw1",
            "sw1:161",
            "sw1/x",
            "sw 1",
        ] {
            assert!(check_host(bad).is_err(), "{bad}");
        }
        assert!(check_host(&"a".repeat(64)).is_err());
    }
}
