//! Ringkasan dashboard, interface, dan deret waktu.

use axum::Json;
use axum::extract::State;
use nms_shared::fresh_samples;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::{CurrentUser, Operator};
use crate::device_health::Health;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery, default_limit};
use crate::optics::optical_status;
use crate::port_control::PortControl;

#[derive(Serialize, sqlx::FromRow)]
struct Notifications {
    /// Sedang dicoba lagi.
    failed: i64,
    /// Menyerah dalam tujuh hari terakhir.
    dead: i64,
    /// Kanal pesan yang aktif. Nol berarti tidak ada gangguan yang dikirim ke mana pun.
    gateways: i64,
    gateways_down: i64,
    /// Belum pernah diperiksa worker, mis. kanal yang baru dibuat.
    gateways_unchecked: i64,
    /// Dihitung terpisah: sirine tidak menggantikan pesan.
    sirens: i64,
    sirens_down: i64,
    sirens_unchecked: i64,
}

#[derive(Serialize)]
pub struct Summary {
    /// `APP_TIMEZONE`, supaya jam di web sama dengan jam di pesan WhatsApp.
    timezone: String,
    pops: PopList,
    links: LinkCounts,
    services: StatusCounts,
    /// Port dengan alert redaman aktif.
    optical_warnings: OpticalCounts,
    system: Vec<Component>,
    notifications: Notifications,
    devices: StatusCounts,
    active_alerts: AlertCounts,
    traffic: Traffic,
    top_interfaces: Vec<TopInterface>,
}

#[derive(Serialize)]
struct PopList {
    total: i64,
    /// Yang bermasalah didahulukan, paling banyak `MAX_POPS`.
    items: Vec<PopStatus>,
}

const MAX_POPS: i64 = 100;

/// Hanya menghitung perangkat dan jalur yang pemantauannya aktif.
#[derive(Serialize, sqlx::FromRow)]
struct PopStatus {
    id: Uuid,
    name: String,
    /// `down`: semua perangkat mati. `degraded`: sebagian mati, atau ada jalurnya yang bermasalah.
    status: String,
    devices: i64,
    devices_up: i64,
    devices_down: i64,
    links_down: i64,
    links_degraded: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct LinkCounts {
    total: i64,
    up: i64,
    down: i64,
    degraded: i64,
    unknown: i64,
    disabled: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct OpticalCounts {
    critical: i64,
    warning: i64,
}

/// Bagian NMS sendiri.
#[derive(Serialize, sqlx::FromRow)]
struct Component {
    component: String,
    status: String,
    /// Untuk `backup`: backup terakhir yang berhasil.
    #[serde(with = "time::serde::rfc3339::option")]
    last_heartbeat_at: Option<OffsetDateTime>,
    /// Hanya di `disk`.
    #[serde(skip_serializing_if = "Option::is_none")]
    free_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_bytes: Option<i64>,
    /// Hanya di `syslog_collector`: ukuran log mencapai batas, jadi hanya yang penting yang disimpan.
    #[serde(skip_serializing_if = "Option::is_none")]
    logs_full: Option<bool>,
}

#[derive(Serialize, sqlx::FromRow)]
struct StatusCounts {
    total: i64,
    up: i64,
    down: i64,
    unknown: i64,
    disabled: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct AlertCounts {
    critical: i64,
    warning: i64,
    info: i64,
}

#[derive(Serialize)]
struct Traffic {
    rx_bps: i64,
    tx_bps: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct TopInterface {
    interface_id: Uuid,
    device_id: Uuid,
    device_name: String,
    if_index: i32,
    if_name: Option<String>,
    if_alias: Option<String>,
    speed_bps: i64,
    rx_bps: i64,
    tx_bps: i64,
    utilization_percent: f64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct BoardDevice {
    id: Uuid,
    name: String,
    pop_name: Option<String>,
    status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    last_seen_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    maintenance_until: Option<OffsetDateTime>,
    #[sqlx(flatten)]
    health: Health,
}

/// Perangkat aktif tanpa alamat maupun pengaturan SNMP, yang bermasalah lebih dulu.
pub async fn board_devices(
    _: CurrentUser,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<BoardDevice>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT d.id, d.name, p.name AS pop_name, d.status, d.last_seen_at,
                    CASE WHEN d.maintenance_until > now() THEN d.maintenance_until END
                        AS maintenance_until,
                    h.reports_load, h.reports_temperature,
                    h.cpu_percent, h.memory_percent, h.temperature_c,
                    h.cpu_limit, h.memory_limit, h.temperature_limit
             FROM devices d LEFT JOIN pops p ON p.id = d.pop_id
                  LEFT JOIN device_health h ON h.device_id = d.id
             WHERE d.enabled
             ORDER BY array_position(ARRAY['down', 'unknown', 'up'], d.status), lower(d.name), d.id",
        )
        .fetch_all(&state.db)
        .await?,
    ))
}

pub async fn summary(_: CurrentUser, State(state): State<AppState>) -> ApiResult<Json<Summary>> {
    let devices = sqlx::query_as(
        "SELECT count(*) AS total,
                count(*) FILTER (WHERE enabled AND status = 'up') AS up,
                count(*) FILTER (WHERE enabled AND status = 'down') AS down,
                count(*) FILTER (WHERE enabled AND status = 'unknown') AS unknown,
                count(*) FILTER (WHERE NOT enabled) AS disabled
         FROM devices",
    )
    .fetch_one(&state.db)
    .await?;
    let active_alerts = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE severity = 'critical') AS critical,
                count(*) FILTER (WHERE severity = 'warning') AS warning,
                count(*) FILTER (WHERE severity = 'info') AS info
         FROM alerts WHERE status IN ('open', 'acknowledged')",
    )
    .fetch_one(&state.db)
    .await?;
    let (rx_bps, tx_bps) = sqlx::query_as(fresh_samples!(
        "coalesce(sum(m.rx_bps), 0)::bigint, coalesce(sum(m.tx_bps), 0)::bigint",
        ""
    ))
    .fetch_one(&state.db)
    .await?;
    let top_interfaces = sqlx::query_as(fresh_samples!(
        "i.id AS interface_id, d.id AS device_id, d.name AS device_name, i.if_index, i.if_name,
         i.if_alias, i.speed_bps, m.rx_bps, m.tx_bps,
         greatest(m.rx_bps, m.tx_bps) * 100.0::float8 / i.speed_bps AS utilization_percent",
        "AND i.speed_bps > 0 AND m.rx_bps IS NOT NULL AND m.tx_bps IS NOT NULL
         ORDER BY utilization_percent DESC, i.id LIMIT 10"
    ))
    .fetch_all(&state.db)
    .await?;
    let notifications = sqlx::query_as(
        "SELECT (SELECT count(*) FROM notification_outbox WHERE status = 'failed') AS failed,
                (SELECT count(*) FROM notification_outbox
                 WHERE status = 'dead' AND created_at > now() - interval '7 days') AS dead,
                count(*) FILTER (WHERE NOT siren) AS gateways,
                count(*) FILTER (WHERE NOT siren AND NOT h.ok) AS gateways_down,
                count(*) FILTER (WHERE NOT siren AND h.ok IS NULL) AS gateways_unchecked,
                count(*) FILTER (WHERE siren) AS sirens,
                count(*) FILTER (WHERE siren AND NOT h.ok) AS sirens_down,
                count(*) FILTER (WHERE siren AND h.ok IS NULL) AS sirens_unchecked
         FROM notification_channels c CROSS JOIN LATERAL (SELECT c.provider = 'shelly' AS siren)
         LEFT JOIN notification_channel_health h ON h.channel_id = c.id
         WHERE c.enabled",
    )
    .fetch_one(&state.db)
    .await?;
    let pops = PopList {
        total: sqlx::query_scalar("SELECT count(*) FROM pops")
            .fetch_one(&state.db)
            .await?,
        items: sqlx::query_as(
            "SELECT * FROM (
                 SELECT p.id, p.name, d.devices, d.devices_up, d.devices_down, l.links_down,
                        l.links_degraded,
                        CASE WHEN d.devices > 0 AND d.devices_down = d.devices THEN 'down'
                             WHEN d.devices_down + l.links_down + l.links_degraded > 0
                                 THEN 'degraded'
                             WHEN d.devices > 0 AND d.devices_up = d.devices THEN 'up'
                             ELSE 'unknown' END AS status
                 FROM pops p
                 CROSS JOIN LATERAL (
                     SELECT count(*) AS devices, count(*) FILTER (WHERE status = 'up') AS devices_up,
                            count(*) FILTER (WHERE status = 'down') AS devices_down
                     FROM devices WHERE pop_id = p.id AND enabled
                 ) d
                 CROSS JOIN LATERAL (
                     SELECT count(*) FILTER (WHERE status = 'down') AS links_down,
                            count(*) FILTER (WHERE status = 'degraded') AS links_degraded
                     FROM network_links
                     WHERE enabled
                       AND (a_device_id IN (SELECT id FROM devices WHERE pop_id = p.id)
                            OR b_device_id IN (SELECT id FROM devices WHERE pop_id = p.id))
                 ) l
             ) s
             ORDER BY array_position(ARRAY['down', 'degraded', 'unknown', 'up'], status),
                      lower(name)
             LIMIT $1",
        )
        .bind(MAX_POPS)
        .fetch_all(&state.db)
        .await?,
    };
    let links = sqlx::query_as(
        "SELECT count(*) AS total,
                count(*) FILTER (WHERE enabled AND status = 'up') AS up,
                count(*) FILTER (WHERE enabled AND status = 'down') AS down,
                count(*) FILTER (WHERE enabled AND status = 'degraded') AS degraded,
                count(*) FILTER (WHERE enabled AND status = 'unknown') AS unknown,
                count(*) FILTER (WHERE NOT enabled) AS disabled
         FROM network_links",
    )
    .fetch_one(&state.db)
    .await?;
    let optical_warnings = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE severity = 'critical') AS critical,
                count(*) FILTER (WHERE severity = 'warning') AS warning
         FROM alerts WHERE status IN ('open', 'acknowledged') AND rule_type = 'optical_power'",
    )
    .fetch_one(&state.db)
    .await?;
    let services = sqlx::query_as(
        "SELECT count(*) AS total,
                count(*) FILTER (WHERE enabled AND status = 'up') AS up,
                count(*) FILTER (WHERE enabled AND status = 'down') AS down,
                count(*) FILTER (WHERE enabled AND status = 'unknown') AS unknown,
                count(*) FILTER (WHERE NOT enabled) AS disabled
         FROM services",
    )
    .fetch_one(&state.db)
    .await?;
    // Worker selalu harus ada. Collector opsional, jadi baru muncul setelah pernah berjalan. Backup berjalan sekali
    // sehari, dan sisa disk yang sudah lama dibaca tidak ditampilkan.
    let system = sqlx::query_as(
        "SELECT c.component, nullif(h.last_heartbeat_at, 'epoch') AS last_heartbeat_at,
                CASE WHEN h.last_heartbeat_at > now() - CASE c.component
                              WHEN 'backup' THEN interval '26 hours' ELSE interval '1 minute' END
                     THEN h.status ELSE 'down' END AS status,
                (h.details_json->>'free_bytes')::bigint AS free_bytes,
                (h.details_json->>'total_bytes')::bigint AS total_bytes,
                (h.details_json->>'full')::boolean AS logs_full
         FROM (SELECT 'worker' AS component
               UNION SELECT component FROM system_heartbeats
               WHERE component = 'backup'
                  OR last_heartbeat_at > now() - CASE component
                         WHEN 'disk' THEN interval '1 minute' ELSE interval '7 days' END) c
         LEFT JOIN system_heartbeats h ON h.component = c.component
         ORDER BY c.component",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Summary {
        timezone: state.timezone.name().to_owned(),
        pops,
        links,
        services,
        optical_warnings,
        system,
        notifications,
        devices,
        active_alerts,
        traffic: Traffic { rx_bps, tx_bps },
        top_interfaces,
    }))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Interface {
    id: Uuid,
    device_id: Uuid,
    if_index: i32,
    if_name: Option<String>,
    if_descr: Option<String>,
    if_alias: Option<String>,
    mac_address: Option<String>,
    speed_bps: Option<i64>,
    admin_status: Option<i16>,
    oper_status: Option<i16>,
    is_monitored: bool,
    is_sfp: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    last_seen_at: Option<OffsetDateTime>,
    /// Terakhir kali status port berubah.
    #[serde(with = "time::serde::rfc3339::option")]
    last_state_change_at: Option<OffsetDateTime>,
    #[serde(flatten)]
    #[sqlx(flatten)]
    control: PortControl,
    #[sqlx(flatten)]
    optics: PortOptics,
    #[sqlx(flatten)]
    latest: Latest,
}

/// Rinciannya di `/interfaces/{id}/optics`.
#[derive(Serialize, sqlx::FromRow)]
struct PortOptics {
    rx_power_dbm: Option<f32>,
    tx_power_dbm: Option<f32>,
    /// `null` bila port ini belum pernah melaporkan SFP.
    optical_status: Option<String>,
}

/// Sampel terakhir; kosong bila belum pernah diambil.
#[derive(Serialize, sqlx::FromRow)]
struct Latest {
    #[serde(with = "time::serde::rfc3339::option")]
    collected_at: Option<OffsetDateTime>,
    rx_bps: Option<i64>,
    tx_bps: Option<i64>,
    rx_errors: Option<i64>,
    tx_errors: Option<i64>,
    rx_discards: Option<i64>,
    tx_discards: Option<i64>,
}

#[derive(Serialize)]
pub struct InterfaceList {
    items: Vec<Interface>,
    total: i64,
    /// Baris lama yang tidak disertakan; lihat `superseded!`.
    hidden: i64,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct InterfaceQuery {
    #[serde(default = "default_limit")]
    #[validate(range(min = 1, max = 200, message = "harus 1 sampai 200"))]
    limit: i64,
    #[serde(default)]
    #[validate(range(min = 0, message = "tidak boleh negatif"))]
    offset: i64,
    /// Sertakan juga baris lama yang sudah digantikan.
    #[serde(default)]
    include_inactive: bool,
}

/// Interface yang sudah tidak ada di perangkat (`notPresent`) dan digantikan baris lain bernama sama, seperti
/// PPP dan VPN MikroTik yang mendapat ifIndex baru tiap tersambung, termasuk sesi berakhiran `-1`. Port milik jalur tidak pernah termasuk.
macro_rules! superseded {
    () => {
        "(i.oper_status IS NOT DISTINCT FROM 6
          AND NOT EXISTS (SELECT FROM network_links l
                          WHERE i.id IN (l.a_interface_id, l.b_interface_id))
          AND EXISTS (SELECT FROM interfaces n
                      WHERE n.device_id = i.device_id AND n.id <> i.id
                        AND lower(coalesce(n.session_name, n.if_name, n.if_descr))
                            = lower(coalesce(i.session_name, i.if_name, i.if_descr))
                        AND (n.oper_status IS DISTINCT FROM 6
                             OR (coalesce(n.last_seen_at, '-infinity'), n.if_index)
                                > (coalesce(i.last_seen_at, '-infinity'), i.if_index))))"
    };
}

macro_rules! select_interface {
    ($tail:literal) => {
        concat!(
            "SELECT i.id, i.device_id, i.if_index, i.if_name, i.if_descr, i.if_alias,
                    i.mac_address::text AS mac_address, i.speed_bps, i.admin_status,
                    i.oper_status, i.is_monitored, i.last_seen_at, m.collected_at, m.rx_bps,
                    m.tx_bps, m.rx_errors, m.tx_errors, m.rx_discards, m.tx_discards,
                    i.is_sfp, i.last_state_change_at, c.ends_at AS off_until,
                    EXISTS (SELECT FROM controlled_ports p WHERE p.interface_id = i.id)
                        AS controllable,
                    o.rx_power_dbm, o.tx_power_dbm,
                    CASE WHEN o.interface_id IS NOT NULL THEN ",
            optical_status!(),
            " END AS optical_status
             FROM interfaces i
             LEFT JOIN interface_optics o ON o.interface_id = i.id
             LEFT JOIN port_cuts c ON c.interface_id = i.id AND c.ended_at IS NULL
             LEFT JOIN LATERAL (
                 SELECT * FROM interface_metrics WHERE interface_id = i.id
                 ORDER BY collected_at DESC LIMIT 1
             ) m ON true ",
            $tail
        )
    };
}

pub async fn require(db: &PgPool, query: &'static str, id: Uuid) -> ApiResult<()> {
    sqlx::query_scalar::<_, bool>(query)
        .bind(id)
        .fetch_one(db)
        .await?
        .then_some(())
        .ok_or(ApiError::NotFound)
}

const DEVICE_EXISTS: &str = "SELECT EXISTS (SELECT FROM devices WHERE id = $1)";
const INTERFACE_EXISTS: &str = "SELECT EXISTS (SELECT FROM interfaces WHERE id = $1)";

pub async fn interfaces(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<InterfaceQuery>,
) -> ApiResult<Json<InterfaceList>> {
    require(&state.db, DEVICE_EXISTS, id).await?;
    let items = sqlx::query_as(concat!(
        select_interface!("WHERE i.device_id = $1 AND ($4 OR NOT "),
        superseded!(),
        ") ORDER BY i.if_index LIMIT $2 OFFSET $3"
    ))
    .bind(id)
    .bind(query.limit)
    .bind(query.offset)
    .bind(query.include_inactive)
    .fetch_all(&state.db)
    .await?;
    let (all, superseded): (i64, i64) = sqlx::query_as(concat!(
        "SELECT count(*), count(*) FILTER (WHERE ",
        superseded!(),
        ") FROM interfaces i WHERE i.device_id = $1"
    ))
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    let hidden = if query.include_inactive {
        0
    } else {
        superseded
    };
    Ok(Json(InterfaceList {
        items,
        total: all - hidden,
        hidden,
    }))
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct InterfacePatch {
    is_monitored: bool,
}

pub async fn set_monitored(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<InterfacePatch>,
) -> ApiResult<Json<Interface>> {
    let updated = sqlx::query("UPDATE interfaces SET is_monitored = $2 WHERE id = $1")
        .bind(id)
        .bind(input.is_monitored)
        .execute(&state.db)
        .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(actor = %actor.id, interface = %id, monitored = input.is_monitored, "pemantauan interface diubah");
    let interface = sqlx::query_as(select_interface!("WHERE i.id = $1"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(interface))
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum Bucket {
    #[serde(rename = "1m")]
    Minute,
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "1d")]
    Day,
}

impl Bucket {
    const ALL: [Self; 4] = [Self::Minute, Self::FiveMinutes, Self::Hour, Self::Day];

    pub fn length(self) -> Duration {
        match self {
            Self::Minute => Duration::MINUTE,
            Self::FiveMinutes => Duration::minutes(5),
            Self::Hour => Duration::HOUR,
            Self::Day => Duration::DAY,
        }
    }
}

const MAX_POINTS: i64 = 1500;
const MAX_RANGE: Duration = Duration::days(366);

/// Bawaan: satu jam terakhir, dengan bucket terkecil yang muat.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct RangeQuery {
    #[serde(default, with = "time::serde::rfc3339::option")]
    from: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    to: Option<OffsetDateTime>,
    bucket: Option<Bucket>,
}

pub struct Range {
    pub from: OffsetDateTime,
    pub to: OffsetDateTime,
    pub bucket: Bucket,
}

impl TryFrom<RangeQuery> for Range {
    type Error = ApiError;

    fn try_from(query: RangeQuery) -> Result<Self, ApiError> {
        let to = query.to.unwrap_or_else(OffsetDateTime::now_utc);
        let from = match query.from {
            Some(from) => from,
            None => to
                .checked_sub(Duration::HOUR)
                .ok_or_else(|| ApiError::field("to", "di luar rentang"))?,
        };
        let length = to - from;
        if !length.is_positive() {
            return Err(ApiError::field("from", "harus sebelum `to`"));
        }
        if length > MAX_RANGE {
            return Err(ApiError::field("from", "rentang maksimal 366 hari"));
        }
        let fits = |b: Bucket| length.whole_seconds() / b.length().whole_seconds() <= MAX_POINTS;
        let bucket = match query.bucket {
            Some(bucket) if fits(bucket) => bucket,
            Some(_) => {
                return Err(ApiError::field("bucket", "terlalu kecil untuk rentang ini"));
            }
            None => Bucket::ALL
                .into_iter()
                .find(|b| fits(*b))
                .unwrap_or(Bucket::Day),
        };
        Ok(Self { from, to, bucket })
    }
}

#[derive(Serialize)]
pub struct Series<T> {
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
    bucket: Bucket,
    points: Vec<T>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct DevicePoint {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    availability_percent: f64,
    rtt_ms: Option<f64>,
    rtt_ms_max: Option<f64>,
    cpu_percent: Option<f64>,
    cpu_percent_max: Option<f64>,
    memory_percent: Option<f64>,
    memory_percent_max: Option<f64>,
    temperature_c: Option<f64>,
    temperature_c_max: Option<f64>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct InterfacePoint {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    rx_bps: Option<i64>,
    tx_bps: Option<i64>,
    rx_bps_max: Option<i64>,
    tx_bps_max: Option<i64>,
    /// Kenaikan counter dalam bucket ini.
    errors: Option<i64>,
    discards: Option<i64>,
    /// Bagian waktu dengan oper status `up`.
    up_percent: Option<f64>,
}

pub async fn series<T>(
    db: &PgPool,
    query: &'static str,
    id: Uuid,
    range: Range,
) -> ApiResult<Json<Series<T>>>
where
    T: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let points = sqlx::query_as(query)
        .bind(id)
        .bind(range.from)
        .bind(range.to)
        .bind(range.bucket.length().as_seconds_f64())
        .fetch_all(db)
        .await?;
    Ok(Json(Series {
        from: range.from,
        to: range.to,
        bucket: range.bucket,
        points,
    }))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct TrafficPoint {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    rx_bps: i64,
    tx_bps: i64,
    rx_bps_max: i64,
    tx_bps_max: i64,
}

/// Jumlah semua interface yang dipantau, dari catatan worker tiap menit.
pub async fn traffic(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<RangeQuery>,
) -> ApiResult<Json<Series<TrafficPoint>>> {
    let Range { from, to, bucket } = Range::try_from(query)?;
    let points = sqlx::query_as(
        "SELECT date_bin(make_interval(secs => $3), collected_at, 'epoch') AS at,
                avg(rx_bps)::bigint AS rx_bps, avg(tx_bps)::bigint AS tx_bps,
                max(rx_bps) AS rx_bps_max, max(tx_bps) AS tx_bps_max
         FROM traffic_totals WHERE collected_at >= $1 AND collected_at < $2
         GROUP BY 1 ORDER BY 1",
    )
    .bind(from)
    .bind(to)
    .bind(bucket.length().as_seconds_f64())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Series {
        from,
        to,
        bucket,
        points,
    }))
}

pub async fn device_metrics(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<RangeQuery>,
) -> ApiResult<Json<Series<DevicePoint>>> {
    let range = Range::try_from(query)?;
    require(&state.db, DEVICE_EXISTS, id).await?;
    series(
        &state.db,
        "SELECT date_bin(make_interval(secs => $4), collected_at, 'epoch') AS at,
                100.0::float8 * count(*) FILTER (WHERE is_reachable) / count(*)
                    AS availability_percent,
                avg(rtt_ms)::float8 AS rtt_ms, max(rtt_ms)::float8 AS rtt_ms_max,
                avg(cpu_percent)::float8 AS cpu_percent,
                max(cpu_percent)::float8 AS cpu_percent_max,
                avg(memory_percent)::float8 AS memory_percent,
                max(memory_percent)::float8 AS memory_percent_max,
                avg(temperature_c)::float8 AS temperature_c,
                max(temperature_c)::float8 AS temperature_c_max
         FROM device_metrics
         WHERE device_id = $1 AND collected_at >= $2 AND collected_at < $3
         GROUP BY 1 ORDER BY 1",
        id,
        range,
    )
    .await
}

pub async fn interface_metrics(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<RangeQuery>,
) -> ApiResult<Json<Series<InterfacePoint>>> {
    let range = Range::try_from(query)?;
    require(&state.db, INTERFACE_EXISTS, id).await?;
    // Counter yang turun berarti reset, jadi kenaikannya dihitung nol.
    series(
        &state.db,
        "SELECT date_bin(make_interval(secs => $4), collected_at, 'epoch') AS at,
                avg(rx_bps)::bigint AS rx_bps, avg(tx_bps)::bigint AS tx_bps,
                max(rx_bps) AS rx_bps_max, max(tx_bps) AS tx_bps_max,
                sum(errors)::bigint AS errors, sum(discards)::bigint AS discards,
                100.0::float8 * count(*) FILTER (WHERE oper_status = 1)
                    / nullif(count(oper_status), 0) AS up_percent
         FROM (
             SELECT collected_at, rx_bps, tx_bps, oper_status,
                    greatest(rx_errors - lag(rx_errors) OVER w, 0)
                        + greatest(tx_errors - lag(tx_errors) OVER w, 0) AS errors,
                    greatest(rx_discards - lag(rx_discards) OVER w, 0)
                        + greatest(tx_discards - lag(tx_discards) OVER w, 0) AS discards
             FROM interface_metrics
             WHERE interface_id = $1 AND collected_at >= $2 AND collected_at < $3
             WINDOW w AS (ORDER BY collected_at)
         ) samples
         GROUP BY 1 ORDER BY 1",
        id,
        range,
    )
    .await
}
