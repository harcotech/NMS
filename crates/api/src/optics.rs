//! SFP dan redaman satu port: keadaan terakhir dan trennya.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use validator::{Validate, ValidationError};

use crate::AppState;
use crate::auth::{CurrentUser, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery, default_limit, nullable};
use crate::monitoring::{Range, RangeQuery, Series, series};

/// Batasnya sama dengan aturan alert di worker, tanpa jeda pemulihan 1 dB. `unknown` bila RX tidak dilaporkan
/// atau batasnya belum diisi.
macro_rules! optical_status {
    () => {
        "CASE WHEN o.rx_power_dbm IS NULL
                   OR coalesce(o.rx_warn_low_dbm, o.rx_crit_low_dbm) IS NULL THEN 'unknown'
              WHEN o.rx_power_dbm <= o.rx_crit_low_dbm THEN 'critical'
              WHEN o.rx_power_dbm <= o.rx_warn_low_dbm THEN 'warning'
              ELSE 'ok' END"
    };
}
pub(crate) use optical_status;

/// Nilai kosong berarti tidak dilaporkan perangkat.
#[derive(Serialize, sqlx::FromRow)]
pub struct Snapshot {
    status: String,
    is_supported: bool,
    sfp_vendor: Option<String>,
    sfp_part_number: Option<String>,
    sfp_serial: Option<String>,
    wavelength_nm: Option<f32>,
    temperature_c: Option<f32>,
    voltage_v: Option<f32>,
    tx_bias_ma: Option<f32>,
    tx_power_dbm: Option<f32>,
    rx_power_dbm: Option<f32>,
    rx_warn_low_dbm: Option<f32>,
    rx_crit_low_dbm: Option<f32>,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

const SNAPSHOT: &str = concat!(
    "SELECT o.*, ",
    optical_status!(),
    " AS status FROM interface_optics o WHERE o.interface_id = $1"
);

#[derive(Serialize, sqlx::FromRow)]
struct Point {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    rx_power_dbm: Option<f64>,
    /// Terlemah dalam bucket ini.
    rx_power_dbm_min: Option<f64>,
    tx_power_dbm: Option<f64>,
    temperature_c: Option<f64>,
    voltage_v: Option<f64>,
    tx_bias_ma: Option<f64>,
}

#[derive(Serialize)]
pub struct Optics {
    interface_id: Uuid,
    if_name: Option<String>,
    is_sfp: bool,
    oper_status: Option<i16>,
    /// `null` bila port ini belum pernah melaporkan SFP.
    snapshot: Option<Snapshot>,
    #[serde(flatten)]
    trend: Series<Point>,
}

pub async fn get(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<RangeQuery>,
) -> ApiResult<Json<Optics>> {
    let range = Range::try_from(query)?;
    let (if_name, is_sfp, oper_status) = sqlx::query_as(
        "SELECT coalesce(if_name, if_descr), is_sfp, oper_status FROM interfaces WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let snapshot = sqlx::query_as(SNAPSHOT)
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Json(trend) = series(
        &state.db,
        "SELECT date_bin(make_interval(secs => $4), collected_at, 'epoch') AS at,
                round(avg(rx_power_dbm)::numeric, 2)::float8 AS rx_power_dbm,
                round(min(rx_power_dbm)::numeric, 2)::float8 AS rx_power_dbm_min,
                round(avg(tx_power_dbm)::numeric, 2)::float8 AS tx_power_dbm,
                round(avg(temperature_c)::numeric, 1)::float8 AS temperature_c,
                round(avg(voltage_v)::numeric, 3)::float8 AS voltage_v,
                round(avg(tx_bias_ma)::numeric, 2)::float8 AS tx_bias_ma
         FROM interface_optics_metrics
         WHERE interface_id = $1 AND collected_at >= $2 AND collected_at < $3
         GROUP BY 1 ORDER BY 1",
        id,
        range,
    )
    .await?;
    Ok(Json(Optics {
        interface_id: id,
        if_name,
        is_sfp,
        oper_status,
        snapshot,
        trend,
    }))
}

/// Field yang tidak dikirim tidak berubah; `null` berarti batas itu tidak diperiksa.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default, deserialize_with = "nullable")]
    #[validate(custom(function = check_dbm))]
    rx_warn_low_dbm: Option<Option<f32>>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(custom(function = check_dbm))]
    rx_crit_low_dbm: Option<Option<f32>>,
}

fn check_dbm(value: f32) -> Result<(), ValidationError> {
    if (-60.0..=10.0).contains(&value) {
        return Ok(());
    }
    Err(ValidationError::new("dbm").with_message("harus -60 sampai 10 dBm".into()))
}

/// Alert dengan batas baru dihitung saat redaman dibaca berikutnya.
pub async fn set_limits(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<Limits>,
) -> ApiResult<Json<Snapshot>> {
    let mut tx = state.db.begin().await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM interfaces WHERE id = $1)")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    let (warn, critical): (Option<f32>, Option<f32>) = sqlx::query_as(
        "SELECT rx_warn_low_dbm, rx_crit_low_dbm FROM interface_optics
         WHERE interface_id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::Conflict("port ini belum pernah melaporkan SFP"))?;
    let warn = input.rx_warn_low_dbm.unwrap_or(warn);
    let critical = input.rx_crit_low_dbm.unwrap_or(critical);
    if warn.zip(critical).is_some_and(|(warn, crit)| crit > warn) {
        return Err(ApiError::field(
            "rx_crit_low_dbm",
            "tidak boleh lebih tinggi dari batas peringatan",
        ));
    }
    sqlx::query(
        "UPDATE interface_optics SET rx_warn_low_dbm = $2, rx_crit_low_dbm = $3
         WHERE interface_id = $1",
    )
    .bind(id)
    .bind(warn)
    .bind(critical)
    .execute(&mut *tx)
    .await?;
    let snapshot = sqlx::query_as(SNAPSHOT)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, interface = %id, ?warn, ?critical, "batas redaman diubah");
    Ok(Json(snapshot))
}

#[derive(Clone, Copy, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum OpticalStatus {
    Ok,
    Warning,
    Critical,
    Unknown,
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
    status: Option<OpticalStatus>,
    pop_id: Option<Uuid>,
    #[validate(length(max = 128, message = "maksimal 128 karakter"))]
    search: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Port {
    interface_id: Uuid,
    if_index: i32,
    if_name: Option<String>,
    if_alias: Option<String>,
    oper_status: Option<i16>,
    device_id: Uuid,
    device_name: String,
    poll_interval_sec: i32,
    pop_name: Option<String>,
    #[sqlx(flatten)]
    snapshot: Snapshot,
}

#[derive(Serialize)]
pub struct PortList {
    items: Vec<Port>,
    total: i64,
}

macro_rules! ports {
    ($columns:expr, $tail:literal) => {
        concat!(
            "SELECT ",
            $columns,
            " FROM (SELECT o.*, ",
            optical_status!(),
            " AS status FROM interface_optics o) o
             JOIN interfaces i ON i.id = o.interface_id
             JOIN devices d ON d.id = i.device_id
             LEFT JOIN pops p ON p.id = d.pop_id
             WHERE i.is_monitored AND d.enabled
               AND ($1::text IS NULL OR o.status = $1)
               AND ($2::uuid IS NULL OR d.pop_id = $2)
               AND ($3::text IS NULL OR strpos(lower(d.name), lower($3)) > 0
                                     OR strpos(lower(i.if_name), lower($3)) > 0
                                     OR strpos(lower(i.if_alias), lower($3)) > 0) ",
            $tail
        )
    };
}

/// Semua port ber-SFP yang dipantau, yang bermasalah lebih dulu. Yang tidak dipantau tidak dibaca lagi, jadi
/// nilai terakhirnya tidak ditampilkan seolah masih berlaku.
pub async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<PortList>> {
    const ITEMS: &str = ports!(
        "o.*, i.if_index, coalesce(i.if_name, i.if_descr) AS if_name, i.if_alias, i.oper_status,
         d.id AS device_id, d.name AS device_name, d.poll_interval_sec, p.name AS pop_name",
        "ORDER BY array_position(ARRAY['critical', 'warning', 'ok', 'unknown'], o.status),
                  lower(d.name), i.if_index, i.id LIMIT $4 OFFSET $5"
    );
    const TOTAL: &str = ports!("count(*)", "");
    let items = sqlx::query_as(ITEMS)
        .bind(filter.status)
        .bind(filter.pop_id)
        .bind(&filter.search)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&state.db)
        .await?;
    let total = sqlx::query_scalar(TOTAL)
        .bind(filter.status)
        .bind(filter.pop_id)
        .bind(&filter.search)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(PortList { items, total }))
}
