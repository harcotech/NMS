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
    /// Sertakan juga port yang tidak tersambung.
    #[serde(default)]
    include_inactive: bool,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Port {
    interface_id: Uuid,
    if_index: i32,
    if_name: Option<String>,
    if_alias: Option<String>,
    oper_status: Option<i16>,
    /// Lihat `active!`.
    is_active: bool,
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
    /// Port tidak aktif yang cocok dengan saringan, tetapi tidak disertakan.
    hidden: i64,
}

/// Port yang tersambung, atau yang statusnya tidak dilaporkan. Port milik jalur selalu termasuk: bila kabelnya
/// putus, justru port itu yang dicari.
macro_rules! active {
    () => {
        "(i.oper_status IS NULL OR i.oper_status = 1
          OR EXISTS (SELECT FROM network_links l
                     WHERE i.id IN (l.a_interface_id, l.b_interface_id)))"
    };
}

macro_rules! ports {
    ($columns:expr, $tail:expr) => {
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
        concat!(
            "o.*, i.if_index, coalesce(i.if_name, i.if_descr) AS if_name, i.if_alias, i.oper_status,
             d.id AS device_id, d.name AS device_name, d.poll_interval_sec, p.name AS pop_name, ",
            active!(),
            " AS is_active"
        ),
        concat!(
            "AND ($4 OR ",
            active!(),
            ") ORDER BY array_position(ARRAY['critical', 'warning', 'ok', 'unknown'], o.status),
                        lower(d.name), i.if_index, i.id LIMIT $5 OFFSET $6"
        )
    );
    const COUNTS: &str = ports!(
        concat!(
            "count(*) FILTER (WHERE $4 OR ",
            active!(),
            "), count(*) FILTER (WHERE NOT ($4 OR ",
            active!(),
            "))"
        ),
        ""
    );
    let items = sqlx::query_as(ITEMS)
        .bind(filter.status)
        .bind(filter.pop_id)
        .bind(&filter.search)
        .bind(filter.include_inactive)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&state.db)
        .await?;
    let (total, hidden) = sqlx::query_as(COUNTS)
        .bind(filter.status)
        .bind(filter.pop_id)
        .bind(&filter.search)
        .bind(filter.include_inactive)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(PortList {
        items,
        total,
        hidden,
    }))
}

/// Turun 3 dB berarti cahayanya tinggal separuh, 6 dB tinggal seperempat.
const WARN_DROP: f64 = 3.0;
const CRITICAL_DROP: f64 = 6.0;
/// Satu jam pembacaan. Kurang dari itu belum bisa disebut normal.
const ENOUGH_READINGS: i64 = 12;

/// Kenapa batas tidak diusulkan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Unsuggested {
    FewReadings,
    /// Normalnya sudah begitu lemah sehingga peringatannya baru datang setelah SFP biasa berhenti menerima.
    NearMinimum,
}

#[derive(Debug, PartialEq, Serialize)]
struct Suggestion {
    rx_warn_low_dbm: f64,
    rx_crit_low_dbm: f64,
}

/// Cahaya terlemah yang masih wajib diterima SFP biasa menurut IEEE 802.3, dibulatkan ke atas. SFP jarak jauh
/// lebih peka. `None` untuk kecepatan lain.
fn minimum(speed_bps: Option<i64>, wavelength_nm: Option<f32>) -> Option<f64> {
    let multimode = wavelength_nm.is_some_and(|nm| nm < 1000.0);
    match (speed_bps?, multimode) {
        (1_000_000_000, true) => Some(-17.0),
        (1_000_000_000, false) => Some(-19.0),
        (10_000_000_000, true) => Some(-9.5),
        (10_000_000_000, false) => Some(-14.0),
        _ => None,
    }
}

fn suggest(
    normal: Option<f64>,
    readings: i64,
    minimum: Option<f64>,
) -> Result<Suggestion, Unsuggested> {
    let normal = normal
        .filter(|_| readings >= ENOUGH_READINGS)
        .ok_or(Unsuggested::FewReadings)?;
    let round = |dbm: f64| (dbm * 10.0).round() / 10.0;
    let warn = round(normal - WARN_DROP);
    let critical = round(normal - CRITICAL_DROP);
    match minimum {
        Some(minimum) if warn < minimum => Err(Unsuggested::NearMinimum),
        minimum => Ok(Suggestion {
            rx_warn_low_dbm: warn,
            rx_crit_low_dbm: minimum.map_or(critical, |m| critical.max(m)),
        }),
    }
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NormalFilter {
    interface_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct NormalRow {
    interface_id: Uuid,
    port: String,
    if_alias: Option<String>,
    device_name: String,
    speed_bps: Option<i64>,
    wavelength_nm: Option<f32>,
    rx_power_dbm: Option<f32>,
    has_limits: bool,
    readings: i64,
    normal_dbm: Option<f64>,
}

#[derive(Serialize)]
pub struct Normal {
    interface_id: Uuid,
    port: String,
    if_alias: Option<String>,
    device_name: String,
    rx_power_dbm: Option<f32>,
    /// Salah satu batasnya sudah diisi.
    has_limits: bool,
    /// Jumlah pembacaan yang dipakai menghitung `normal_dbm`.
    readings: i64,
    normal_dbm: Option<f64>,
    suggestion: Option<Suggestion>,
    unsuggested: Option<Unsuggested>,
}

/// RX normal tiap port, yaitu median 7 hari, beserta batas yang diusulkan darinya. Tidak mengubah apa pun.
pub async fn normals(
    _: Operator,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<NormalFilter>,
) -> ApiResult<Json<Vec<Normal>>> {
    // -40 dBm adalah nilai terendah DOM/DDM, yang berarti tidak ada cahaya sama sekali.
    let rows: Vec<NormalRow> = sqlx::query_as(
        "SELECT i.id AS interface_id, coalesce(i.if_name, i.if_descr, '#' || i.if_index) AS port,
                i.if_alias, d.name AS device_name, i.speed_bps, o.wavelength_nm, o.rx_power_dbm,
                coalesce(o.rx_warn_low_dbm, o.rx_crit_low_dbm) IS NOT NULL AS has_limits,
                m.readings, round(m.normal::numeric, 1)::float8 AS normal_dbm
         FROM interface_optics o
         JOIN interfaces i ON i.id = o.interface_id
         JOIN devices d ON d.id = i.device_id
         CROSS JOIN LATERAL (
             SELECT count(*) AS readings,
                    percentile_cont(0.5) WITHIN GROUP (ORDER BY rx_power_dbm) AS normal
             FROM interface_optics_metrics
             WHERE interface_id = i.id AND collected_at >= now() - interval '7 days'
               AND rx_power_dbm > -40) m
         WHERE o.is_supported AND i.is_monitored AND d.enabled AND ($1::uuid IS NULL OR i.id = $1)
         ORDER BY lower(d.name), i.if_index, i.id",
    )
    .bind(filter.interface_id)
    .fetch_all(&state.db)
    .await?;
    let normals = rows.into_iter().map(|row| {
        let minimum = minimum(row.speed_bps, row.wavelength_nm);
        let (suggestion, unsuggested) = match suggest(row.normal_dbm, row.readings, minimum) {
            Ok(suggestion) => (Some(suggestion), None),
            Err(reason) => (None, Some(reason)),
        };
        Normal {
            interface_id: row.interface_id,
            port: row.port,
            if_alias: row.if_alias,
            device_name: row.device_name,
            rx_power_dbm: row.rx_power_dbm,
            has_limits: row.has_limits,
            readings: row.readings,
            normal_dbm: row.normal_dbm,
            suggestion,
            unsuggested,
        }
    });
    Ok(Json(normals.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_follow_the_normal_level_but_stay_reachable() {
        let limits = |normal, minimum| {
            suggest(Some(normal), 12, minimum).map(|s| (s.rx_warn_low_dbm, s.rx_crit_low_dbm))
        };
        assert_eq!(limits(-6.2, Some(-14.0)), Ok((-9.2, -12.2)));
        // Kritis di bawah kemampuan SFP tidak pernah tercapai: port sudah putus lebih dulu.
        assert_eq!(limits(-9.2, Some(-14.0)), Ok((-12.2, -14.0)));
        assert_eq!(limits(-11.0, Some(-14.0)), Ok((-14.0, -14.0)));
        assert_eq!(limits(-11.1, Some(-14.0)), Err(Unsuggested::NearMinimum));
        assert_eq!(limits(-21.0, None), Ok((-24.0, -27.0)));
        assert_eq!(suggest(Some(-6.0), 11, None), Err(Unsuggested::FewReadings));
        assert_eq!(suggest(None, 0, None), Err(Unsuggested::FewReadings));
    }

    #[test]
    fn the_minimum_depends_on_speed_and_fibre() {
        const G: i64 = 1_000_000_000;
        assert_eq!(minimum(Some(G), Some(1310.0)), Some(-19.0));
        assert_eq!(minimum(Some(G), Some(850.0)), Some(-17.0));
        assert_eq!(minimum(Some(10 * G), None), Some(-14.0));
        assert_eq!(minimum(Some(10 * G), Some(850.0)), Some(-9.5));
        assert_eq!(minimum(Some(25 * G), Some(1310.0)), None);
        assert_eq!(minimum(None, Some(1310.0)), None);
    }
}
