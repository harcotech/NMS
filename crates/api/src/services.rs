//! Layanan yang diperiksa worker langsung dari server NMS (website, port TCP, dan ping), serta Netwatch yang
//! diperiksa MikroTik.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use nms_shared::events::{Event, publish};
use nms_shared::services::{check_host, check_url};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::{Admin, CurrentUser};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery, default_limit, nullable};
use crate::monitoring::{Bucket, Range, RangeQuery, Series, require, series};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
enum Kind {
    Http,
    Tcp,
    Ping,
    /// Dibuat lewat `netwatch::add`.
    Netwatch,
}

#[derive(Clone, Copy, Serialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
enum Status {
    Unknown,
    Up,
    Down,
}

/// Pengaturan yang bisa diubah; dipakai untuk membuat, membaca, dan mengubah.
#[derive(Serialize, Deserialize, Validate, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: String,
    kind: Kind,
    /// URL lengkap untuk `http`; nama host atau alamat IP untuk `tcp` dan `ping`; pengenal Netwatch di
    /// routernya untuk `netwatch`.
    #[validate(length(min = 1, max = 2048, message = "harus 1 sampai 2048 karakter"))]
    target: String,
    #[validate(range(min = 1, max = 65535, message = "harus 1 sampai 65535"))]
    port: Option<i32>,
    #[validate(length(min = 1, max = 255, message = "harus 1 sampai 255 karakter"))]
    keyword: Option<String>,
    /// Kosong berarti 200 sampai 299.
    #[validate(range(min = 200, max = 599, message = "harus 200 sampai 599"))]
    expected_status: Option<i32>,
    #[serde(default)]
    ignore_tls: bool,
    #[serde(default = "default_interval")]
    #[validate(range(min = 20, max = 86400, message = "harus 20 sampai 86400 detik"))]
    interval_sec: i32,
    #[serde(default = "default_timeout")]
    #[validate(range(min = 1, max = 60, message = "harus 1 sampai 60 detik"))]
    timeout_sec: i32,
    #[serde(default = "default_retries")]
    #[validate(range(min = 0, max = 5, message = "harus 0 sampai 5"))]
    retries: i32,
    #[serde(default = "default_enabled")]
    enabled: bool,
}

fn default_interval() -> i32 {
    60
}

fn default_timeout() -> i32 {
    10
}

fn default_retries() -> i32 {
    1
}

fn default_enabled() -> bool {
    true
}

impl Settings {
    /// Aturan antar-kolom, yang tidak bisa diperiksa satu per satu.
    fn check(&self) -> ApiResult<()> {
        let target = match self.kind {
            Kind::Http => check_url(&self.target),
            Kind::Tcp | Kind::Ping => check_host(&self.target),
            Kind::Netwatch => Ok(()),
        };
        target.map_err(|reason| ApiError::field("target", reason))?;
        match (self.kind, self.port) {
            (Kind::Tcp, None) => return Err(ApiError::field("port", "wajib diisi")),
            (Kind::Http | Kind::Ping | Kind::Netwatch, Some(_)) => {
                return Err(ApiError::field("port", "hanya untuk jenis tcp"));
            }
            _ => {}
        }
        if self.kind != Kind::Http {
            for (name, filled) in [
                ("keyword", self.keyword.is_some()),
                ("expected_status", self.expected_status.is_some()),
                ("ignore_tls", self.ignore_tls),
            ] {
                if filled {
                    return Err(ApiError::field(name, "hanya untuk jenis http"));
                }
            }
        }
        if self.timeout_sec > self.interval_sec {
            return Err(ApiError::field(
                "timeout_sec",
                "tidak boleh lebih lama dari interval",
            ));
        }
        Ok(())
    }
}

/// Jenisnya tetap: riwayat ping dan website tidak bisa dibandingkan.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    name: Option<String>,
    target: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    port: Option<Option<i32>>,
    #[serde(default, deserialize_with = "nullable")]
    keyword: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    expected_status: Option<Option<i32>>,
    ignore_tls: Option<bool>,
    interval_sec: Option<i32>,
    timeout_sec: Option<i32>,
    retries: Option<i32>,
    enabled: Option<bool>,
}

impl Patch {
    /// Cara memeriksanya diatur di router, jadi hanya nama dan pantauannya yang bisa diubah di sini.
    fn check_netwatch(&self) -> ApiResult<()> {
        for (name, filled) in [
            ("target", self.target.is_some()),
            ("port", self.port.is_some()),
            ("keyword", self.keyword.is_some()),
            ("expected_status", self.expected_status.is_some()),
            ("ignore_tls", self.ignore_tls.is_some()),
            ("interval_sec", self.interval_sec.is_some()),
            ("timeout_sec", self.timeout_sec.is_some()),
            ("retries", self.retries.is_some()),
        ] {
            if filled {
                return Err(ApiError::field(name, "diatur di Netwatch MikroTik"));
            }
        }
        Ok(())
    }

    fn apply(self, old: Settings) -> Settings {
        Settings {
            name: self.name.unwrap_or(old.name),
            kind: old.kind,
            target: self.target.unwrap_or(old.target),
            port: self.port.unwrap_or(old.port),
            keyword: self.keyword.unwrap_or(old.keyword),
            expected_status: self.expected_status.unwrap_or(old.expected_status),
            ignore_tls: self.ignore_tls.unwrap_or(old.ignore_tls),
            interval_sec: self.interval_sec.unwrap_or(old.interval_sec),
            timeout_sec: self.timeout_sec.unwrap_or(old.timeout_sec),
            retries: self.retries.unwrap_or(old.retries),
            enabled: self.enabled.unwrap_or(old.enabled),
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Service {
    id: Uuid,
    #[serde(flatten)]
    #[sqlx(flatten)]
    settings: Settings,
    status: Status,
    /// Sejak kapan statusnya seperti sekarang.
    #[serde(with = "time::serde::rfc3339::option")]
    status_since: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    last_checked_at: Option<OffsetDateTime>,
    last_latency_ms: Option<f64>,
    /// Hanya dari Netwatch jenis icmp.
    last_loss_percent: Option<f64>,
    last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    cert_expires_at: Option<OffsetDateTime>,
    /// Router yang memeriksa; hanya untuk `netwatch`, begitu juga tiga kolom sesudahnya.
    device_id: Option<Uuid>,
    device_name: Option<String>,
    /// Kosong bila Netwatch-nya sudah tidak ada di router.
    probe_kind: Option<String>,
    probe_host: Option<String>,
    /// Persen pemeriksaan yang berhasil; kosong bila belum ada pemeriksaan.
    uptime_24h: Option<f64>,
    uptime_7d: Option<f64>,
    uptime_30d: Option<f64>,
    /// Pemeriksaan terakhir, paling lama lebih dulu.
    #[sqlx(skip)]
    recent: Vec<Beat>,
}

#[derive(Serialize)]
struct Beat {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    ok: bool,
    latency_ms: Option<f64>,
}

const RECENT: i64 = 50;

macro_rules! select_service {
    ($tail:literal) => {
        concat!(
            "SELECT s.id, s.name, s.kind, s.target, s.port, s.keyword, s.expected_status,
                    s.ignore_tls, s.interval_sec, s.timeout_sec, s.retries, s.enabled, s.status,
                    s.status_since, s.last_checked_at, s.last_latency_ms, s.last_loss_percent,
                    s.last_error, s.cert_expires_at, s.device_id, d.name AS device_name,
                    p.kind AS probe_kind, p.host AS probe_host, h.uptime_24h, h.uptime_7d, h.uptime_30d
             FROM services s
             LEFT JOIN devices d ON d.id = s.device_id
             LEFT JOIN netwatch_probes p ON p.device_id = s.device_id AND p.key = s.target
             CROSS JOIN LATERAL (
                 SELECT 100.0::float8 * (sum(checks - failures) FILTER (WHERE day))::float8
                            / sum(checks) FILTER (WHERE day) AS uptime_24h,
                        100.0::float8 * (sum(checks - failures) FILTER (WHERE week))::float8
                            / sum(checks) FILTER (WHERE week) AS uptime_7d,
                        100.0::float8 * sum(checks - failures)::float8 / sum(checks) AS uptime_30d
                 FROM (SELECT checks, failures, hour > now() - interval '24 hours' AS day,
                              hour > now() - interval '7 days' AS week
                       FROM service_hours
                       WHERE service_id = s.id AND hour > now() - interval '30 days') r
             ) h ",
            $tail
        )
    };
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
}

#[derive(Serialize)]
pub struct ServiceList {
    items: Vec<Service>,
    total: i64,
}

macro_rules! matching {
    () => {
        "WHERE ($1::text IS NULL OR strpos(lower(s.name), lower($1)) > 0
                                 OR strpos(lower(s.target), lower($1)) > 0) "
    };
}

pub async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<ServiceList>> {
    // Yang bermasalah didahulukan, yang dijeda paling akhir.
    const ITEMS: &str = concat!(
        select_service!(""),
        matching!(),
        "ORDER BY NOT s.enabled, array_position(ARRAY['down', 'unknown', 'up'], s.status),
                  lower(s.name) LIMIT $2 OFFSET $3"
    );
    const TOTAL: &str = concat!("SELECT count(*) FROM services s ", matching!());
    let mut items: Vec<Service> = sqlx::query_as(ITEMS)
        .bind(&filter.search)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&state.db)
        .await?;
    let total = sqlx::query_scalar(TOTAL)
        .bind(&filter.search)
        .fetch_one(&state.db)
        .await?;
    fill_recent(&state.db, &mut items).await?;
    Ok(Json(ServiceList { items, total }))
}

async fn fill_recent(db: &PgPool, services: &mut [Service]) -> ApiResult<()> {
    let ids: Vec<Uuid> = services.iter().map(|s| s.id).collect();
    let rows: Vec<(Uuid, OffsetDateTime, bool, Option<f64>)> = sqlx::query_as(
        "SELECT s.id, c.checked_at, c.ok, c.latency_ms
         FROM unnest($1::uuid[]) AS s (id) CROSS JOIN LATERAL (
             SELECT checked_at, ok, latency_ms FROM service_checks
             WHERE service_id = s.id ORDER BY checked_at DESC LIMIT $2
         ) c ORDER BY c.checked_at",
    )
    .bind(&ids)
    .bind(RECENT)
    .fetch_all(db)
    .await?;
    let mut recent: HashMap<Uuid, Vec<Beat>> = HashMap::new();
    for (id, at, ok, latency_ms) in rows {
        let beat = Beat { at, ok, latency_ms };
        recent.entry(id).or_default().push(beat);
    }
    for service in services {
        service.recent = recent.remove(&service.id).unwrap_or_default();
    }
    Ok(())
}

async fn find(db: &PgPool, id: Uuid) -> ApiResult<Service> {
    let mut service: Service = sqlx::query_as(select_service!("WHERE s.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)?;
    fill_recent(db, std::slice::from_mut(&mut service)).await?;
    Ok(service)
}

pub async fn get(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Service>> {
    find(&state.db, id).await.map(Json)
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<Settings>,
) -> ApiResult<(StatusCode, Json<Service>)> {
    if input.kind == Kind::Netwatch {
        return Err(ApiError::field("kind", "pakai POST /services/netwatch"));
    }
    input.check()?;
    let id = Uuid::new_v4();
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "INSERT INTO services (id, name, kind, target, port, keyword, expected_status, ignore_tls,
                               interval_sec, timeout_sec, retries, enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(input.name)
    .bind(input.kind)
    .bind(input.target)
    .bind(input.port)
    .bind(input.keyword)
    .bind(input.expected_status)
    .bind(input.ignore_tls)
    .bind(input.interval_sec)
    .bind(input.timeout_sec)
    .bind(input.retries)
    .bind(input.enabled)
    .execute(&mut *tx)
    .await?;
    publish(&mut *tx, &Event::Service { service_id: id }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, service = %id, "layanan dibuat");
    Ok((StatusCode::CREATED, Json(find(&state.db, id).await?)))
}

/// Status dan alert layanan yang dijeda dirapikan worker dalam beberapa detik.
pub async fn update(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(patch): ApiJson<Patch>,
) -> ApiResult<Json<Service>> {
    let mut tx = state.db.begin().await?;
    let old: Settings = sqlx::query_as(
        "SELECT name, kind, target, port, keyword, expected_status, ignore_tls, interval_sec,
                timeout_sec, retries, enabled
         FROM services WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if old.kind == Kind::Netwatch {
        patch.check_netwatch()?;
    }
    let new = patch.apply(old);
    new.validate()?;
    new.check()?;
    sqlx::query(
        "UPDATE services SET name = $2, target = $3, port = $4, keyword = $5, expected_status = $6,
                ignore_tls = $7, interval_sec = $8, timeout_sec = $9, retries = $10, enabled = $11,
                -- Sertifikat milik alamat lama.
                cert_expires_at = CASE WHEN target = $3 THEN cert_expires_at END
         WHERE id = $1",
    )
    .bind(id)
    .bind(new.name)
    .bind(new.target)
    .bind(new.port)
    .bind(new.keyword)
    .bind(new.expected_status)
    .bind(new.ignore_tls)
    .bind(new.interval_sec)
    .bind(new.timeout_sec)
    .bind(new.retries)
    .bind(new.enabled)
    .execute(&mut *tx)
    .await?;
    publish(&mut *tx, &Event::Service { service_id: id }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, service = %id, enabled = new.enabled, "layanan diubah");
    find(&state.db, id).await.map(Json)
}

/// Riwayat dan alert layanan ikut terhapus.
pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let deleted = sqlx::query("DELETE FROM services WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    publish(&mut *tx, &Event::ServiceAlerts { service_id: id }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, service = %id, "layanan dihapus");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, sqlx::FromRow)]
pub struct CheckPoint {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    latency_ms: Option<f64>,
    latency_ms_max: Option<f64>,
    loss_percent: Option<f64>,
    loss_percent_max: Option<f64>,
    uptime_percent: f64,
    failures: i64,
}

pub async fn checks(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<RangeQuery>,
) -> ApiResult<Json<Series<CheckPoint>>> {
    let range = Range::try_from(query)?;
    require(
        &state.db,
        "SELECT EXISTS (SELECT FROM services WHERE id = $1)",
        id,
    )
    .await?;
    series(
        &state.db,
        "SELECT date_bin(make_interval(secs => $4), checked_at, 'epoch') AS at,
                avg(latency_ms) AS latency_ms, max(latency_ms) AS latency_ms_max,
                avg(loss_percent) AS loss_percent, max(loss_percent) AS loss_percent_max,
                100.0::float8 * count(*) FILTER (WHERE ok) / count(*) AS uptime_percent,
                count(*) FILTER (WHERE NOT ok) AS failures
         FROM service_checks
         WHERE service_id = $1 AND checked_at >= $2 AND checked_at < $3
         GROUP BY 1 ORDER BY 1",
        id,
        range,
    )
    .await
}

/// Layanan yang ditampilkan di dashboard, supaya ukuran jawabannya terbatas.
const BOARD: i64 = 20;

#[derive(Serialize)]
pub struct Board {
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
    bucket: Bucket,
    /// Semua layanan yang tidak dijeda, termasuk yang tidak muat di `services`.
    total: i64,
    services: Vec<BoardService>,
}

#[derive(Serialize, sqlx::FromRow)]
struct BoardService {
    id: Uuid,
    name: String,
    status: Status,
    #[serde(with = "time::serde::rfc3339::option")]
    status_since: Option<OffsetDateTime>,
    last_latency_ms: Option<f64>,
    last_error: Option<String>,
    /// Untuk Netwatch, interval polling router yang memeriksanya.
    interval_sec: i32,
    /// Waktu responsnya diukur. Netwatch jenis `simple` dan `dns` hanya melaporkan berhasil atau gagal.
    timed: bool,
    /// Bucket tanpa pemeriksaan tidak dikirim.
    #[sqlx(skip)]
    points: Vec<BoardPoint>,
}

#[derive(Serialize)]
struct BoardPoint {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    latency_ms: Option<f64>,
    checks: i64,
    failures: i64,
}

/// Riwayat singkat semua layanan aktif dalam satu jawaban, untuk panel di dashboard.
pub async fn board(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<RangeQuery>,
) -> ApiResult<Json<Board>> {
    let Range { from, to, bucket } = Range::try_from(query)?;
    let mut services: Vec<BoardService> = sqlx::query_as(
        "SELECT s.id, s.name, s.status, s.status_since, s.last_latency_ms, s.last_error,
                coalesce(d.poll_interval_sec, s.interval_sec) AS interval_sec,
                coalesce(p.kind, s.kind) IN ('http', 'https', 'tcp', 'ping', 'icmp') AS timed
         FROM services s
         LEFT JOIN devices d ON d.id = s.device_id
         LEFT JOIN netwatch_probes p ON p.device_id = s.device_id AND p.key = s.target
         WHERE s.enabled
         ORDER BY array_position(ARRAY['down', 'unknown', 'up'], s.status), lower(s.name), s.id
         LIMIT $1",
    )
    .bind(BOARD)
    .fetch_all(&state.db)
    .await?;
    let total = sqlx::query_scalar("SELECT count(*) FROM services WHERE enabled")
        .fetch_one(&state.db)
        .await?;
    let ids: Vec<Uuid> = services.iter().map(|service| service.id).collect();
    let rows: Vec<(Uuid, OffsetDateTime, Option<f64>, i64, i64)> = sqlx::query_as(
        "SELECT service_id, date_bin(make_interval(secs => $4), checked_at, 'epoch') AS at,
                round(avg(latency_ms)::numeric, 2)::float8, count(*), count(*) FILTER (WHERE NOT ok)
         FROM service_checks
         WHERE service_id = ANY($1) AND checked_at >= $2 AND checked_at < $3
         GROUP BY 1, 2 ORDER BY 2",
    )
    .bind(&ids)
    .bind(from)
    .bind(to)
    .bind(bucket.length().as_seconds_f64())
    .fetch_all(&state.db)
    .await?;
    let mut points: HashMap<Uuid, Vec<BoardPoint>> = HashMap::new();
    for (id, at, latency_ms, checks, failures) in rows {
        points.entry(id).or_default().push(BoardPoint {
            at,
            latency_ms,
            checks,
            failures,
        });
    }
    for service in &mut services {
        service.points = points.remove(&service.id).unwrap_or_default();
    }
    Ok(Json(Board {
        from,
        to,
        bucket,
        total,
        services,
    }))
}
