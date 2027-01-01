//! Jalur antar-switch: pasangan port sisi A dan sisi B, mis. POP Pamah -> POP Mahadir.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, PgConnection, Row};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::{Admin, CurrentUser};
use crate::cursor::{self, Cursor};
use crate::error::{ApiError, ApiResult, Fields};
use crate::extract::{ApiJson, ApiPath, ApiQuery, default_limit};
use crate::port_control::PortControl;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum LinkStatus {
    Up,
    Down,
    Degraded,
    Unknown,
}

/// Kapan jalur dianggap putus untuk notifikasi.
#[derive(Clone, Copy, Default, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum NotifyMode {
    BothDownOnly,
    #[default]
    AnySideDown,
}

#[derive(Serialize)]
pub struct Link {
    id: Uuid,
    name: String,
    a: Side,
    b: Side,
    status: LinkStatus,
    notify_mode: NotifyMode,
    enabled: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    down_since: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    last_state_change_at: Option<OffsetDateTime>,
    /// `null` bila tidak sedang maintenance.
    #[serde(with = "time::serde::rfc3339::option")]
    maintenance_until: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct Side {
    pop_id: Option<Uuid>,
    pop_name: Option<String>,
    device_id: Uuid,
    device_name: String,
    interface_id: Uuid,
    if_index: i32,
    if_name: Option<String>,
    if_alias: Option<String>,
    oper_status: Option<i16>,
    #[serde(flatten)]
    control: PortControl,
}

impl Side {
    fn read(row: &PgRow, side: char) -> sqlx::Result<Self> {
        let column = |name: &str| format!("{side}_{name}");
        Ok(Self {
            pop_id: row.try_get(column("pop_id").as_str())?,
            pop_name: row.try_get(column("pop_name").as_str())?,
            device_id: row.try_get(column("device_id").as_str())?,
            device_name: row.try_get(column("device_name").as_str())?,
            interface_id: row.try_get(column("interface_id").as_str())?,
            if_index: row.try_get(column("if_index").as_str())?,
            if_name: row.try_get(column("if_name").as_str())?,
            if_alias: row.try_get(column("if_alias").as_str())?,
            oper_status: row.try_get(column("oper_status").as_str())?,
            control: PortControl {
                controllable: row.try_get(column("controllable").as_str())?,
                off_until: row.try_get(column("off_until").as_str())?,
            },
        })
    }
}

impl<'r> FromRow<'r, PgRow> for Link {
    fn from_row(row: &'r PgRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            a: Side::read(row, 'a')?,
            b: Side::read(row, 'b')?,
            status: row.try_get("status")?,
            notify_mode: row.try_get("notify_mode")?,
            enabled: row.try_get("enabled")?,
            down_since: row.try_get("down_since")?,
            last_state_change_at: row.try_get("last_state_change_at")?,
            maintenance_until: row.try_get("maintenance_until")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

macro_rules! tables {
    () => {
        " FROM network_links l
          JOIN devices da ON da.id = l.a_device_id
          JOIN devices db ON db.id = l.b_device_id
          JOIN interfaces ia ON ia.id = l.a_interface_id
          JOIN interfaces ib ON ib.id = l.b_interface_id
          LEFT JOIN port_cuts ca ON ca.interface_id = ia.id AND ca.ended_at IS NULL
          LEFT JOIN port_cuts cb ON cb.interface_id = ib.id AND cb.ended_at IS NULL
          LEFT JOIN pops pa ON pa.id = da.pop_id
          LEFT JOIN pops pb ON pb.id = db.pop_id "
    };
}

macro_rules! select_link {
    ($tail:expr) => {
        concat!(
            "SELECT l.id, l.name, l.status, l.notify_mode, l.enabled, l.down_since,
                    l.last_state_change_at, l.created_at, l.updated_at,
                    CASE WHEN l.maintenance_until > now() THEN l.maintenance_until END
                        AS maintenance_until,
                    pa.id AS a_pop_id, pa.name AS a_pop_name, da.id AS a_device_id,
                    da.name AS a_device_name, ia.id AS a_interface_id, ia.if_index AS a_if_index,
                    ia.if_name AS a_if_name, ia.if_alias AS a_if_alias,
                    ia.oper_status AS a_oper_status, ca.ends_at AS a_off_until,
                    EXISTS (SELECT FROM controlled_ports p WHERE p.interface_id = ia.id)
                        AS a_controllable,
                    pb.id AS b_pop_id, pb.name AS b_pop_name, db.id AS b_device_id,
                    db.name AS b_device_name, ib.id AS b_interface_id, ib.if_index AS b_if_index,
                    ib.if_name AS b_if_name, ib.if_alias AS b_if_alias,
                    ib.oper_status AS b_oper_status, cb.ends_at AS b_off_until,
                    EXISTS (SELECT FROM controlled_ports p WHERE p.interface_id = ib.id)
                        AS b_controllable",
            tables!(),
            $tail
        )
    };
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewLink {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: String,
    a_interface_id: Uuid,
    b_interface_id: Uuid,
    #[serde(default)]
    notify_mode: NotifyMode,
    #[serde(default = "enabled")]
    enabled: bool,
}

fn enabled() -> bool {
    true
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct LinkPatch {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: Option<String>,
    a_interface_id: Option<Uuid>,
    b_interface_id: Option<Uuid>,
    notify_mode: Option<NotifyMode>,
    enabled: Option<bool>,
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
    status: Option<LinkStatus>,
    device_id: Option<Uuid>,
    pop_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct LinkList {
    items: Vec<Link>,
    total: i64,
}

macro_rules! matching {
    () => {
        "WHERE ($1::text IS NULL OR l.status = $1)
           AND ($2::uuid IS NULL OR $2 IN (l.a_device_id, l.b_device_id))
           AND ($3::uuid IS NULL OR $3 IN (da.pop_id, db.pop_id)) "
    };
}

pub async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<LinkList>> {
    const ITEMS: &str = concat!(
        select_link!(""),
        matching!(),
        "ORDER BY lower(l.name), l.id LIMIT $4 OFFSET $5"
    );
    const TOTAL: &str = concat!("SELECT count(*)", tables!(), matching!());
    let items = sqlx::query_as(ITEMS)
        .bind(filter.status)
        .bind(filter.device_id)
        .bind(filter.pop_id)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&state.db)
        .await?;
    let total = sqlx::query_scalar(TOTAL)
        .bind(filter.status)
        .bind(filter.device_id)
        .bind(filter.pop_id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(LinkList { items, total }))
}

pub async fn find(db: impl sqlx::PgExecutor<'_>, id: Uuid) -> ApiResult<Link> {
    sqlx::query_as(select_link!("WHERE l.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

pub async fn get(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Link>> {
    find(&state.db, id).await.map(Json)
}

/// Perangkat pemilik kedua port. Jalur harus menghubungkan dua perangkat berbeda.
async fn owners(db: &mut PgConnection, a: Uuid, b: Uuid) -> ApiResult<(Uuid, Uuid)> {
    let (device_a, device_b): (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT (SELECT device_id FROM interfaces WHERE id = $1),
                (SELECT device_id FROM interfaces WHERE id = $2)",
    )
    .bind(a)
    .bind(b)
    .fetch_one(db)
    .await?;
    match (device_a, device_b) {
        (Some(a), Some(b)) if a == b => Err(ApiError::field(
            "b_interface_id",
            "harus port di perangkat yang berbeda dari sisi A",
        )),
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(ApiError::Validation(
            [("a_interface_id", device_a), ("b_interface_id", device_b)]
                .into_iter()
                .filter(|(_, device)| device.is_none())
                .map(|(field, _)| (field.to_owned(), "port tidak ditemukan".to_owned()))
                .collect::<Fields>(),
        )),
    }
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewLink>,
) -> ApiResult<(StatusCode, Json<Link>)> {
    let id = Uuid::new_v4();
    let mut tx = state.db.begin().await?;
    let (a, b) = owners(&mut tx, input.a_interface_id, input.b_interface_id).await?;
    sqlx::query(
        "INSERT INTO network_links (id, name, a_device_id, a_interface_id, b_device_id,
                                    b_interface_id, notify_mode, enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(input.name)
    .bind(a)
    .bind(input.a_interface_id)
    .bind(b)
    .bind(input.b_interface_id)
    .bind(input.notify_mode)
    .bind(input.enabled)
    .execute(&mut *tx)
    .await?;
    let link = find(&mut *tx, id).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, link = %id, "jalur dibuat");
    Ok((StatusCode::CREATED, Json(link)))
}

pub async fn update(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<LinkPatch>,
) -> ApiResult<Json<Link>> {
    let mut tx = state.db.begin().await?;
    // Dikunci supaya dua perubahan bersamaan tidak menyatukan kedua sisi di satu perangkat.
    let (old_a, old_b): (Uuid, Uuid) = sqlx::query_as(
        "SELECT a_interface_id, b_interface_id FROM network_links WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let port_a = input.a_interface_id.unwrap_or(old_a);
    let port_b = input.b_interface_id.unwrap_or(old_b);
    let ports_changed = (port_a, port_b) != (old_a, old_b);
    let (a, b) = owners(&mut tx, port_a, port_b).await?;
    // Status lama milik pasangan port yang lama.
    sqlx::query(
        "UPDATE network_links SET
             name = coalesce($2, name),
             notify_mode = coalesce($3, notify_mode),
             enabled = coalesce($4, enabled),
             a_device_id = $5, a_interface_id = $6, b_device_id = $7, b_interface_id = $8,
             status = CASE WHEN $9 THEN 'unknown' ELSE status END,
             down_since = CASE WHEN $9 THEN NULL ELSE down_since END,
             last_state_change_at = CASE WHEN $9 THEN NULL ELSE last_state_change_at END,
             flap_count_window = CASE WHEN $9 THEN 0 ELSE flap_count_window END,
             suppressed_until = CASE WHEN $9 THEN NULL ELSE suppressed_until END
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.name)
    .bind(input.notify_mode)
    .bind(input.enabled)
    .bind(a)
    .bind(port_a)
    .bind(b)
    .bind(port_b)
    .bind(ports_changed)
    .execute(&mut *tx)
    .await?;
    let link = find(&mut *tx, id).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, link = %id, ports_changed, "jalur diubah");
    Ok(Json(link))
}

pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let deleted = sqlx::query("DELETE FROM network_links WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(actor = %actor.id, link = %id, "jalur dihapus");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    /// Panjang rentang sampai sekarang; bawaannya 24 jam. Bukan `from`, supaya jam klien yang meleset tidak berpengaruh.
    #[serde(default = "day")]
    #[validate(range(min = 1, max = 10080, message = "harus 1 sampai 10080"))]
    minutes: i64,
}

fn day() -> i64 {
    Duration::DAY.whole_minutes()
}

/// Jalur yang terus putus-sambung tidak boleh membuat jawaban membengkak. Yang terbaru didahulukan.
const MAX_CHANGES: i64 = 500;

#[derive(Serialize)]
pub struct History {
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
    links: Vec<LinkHistory>,
}

#[derive(Serialize)]
struct LinkHistory {
    id: Uuid,
    name: String,
    /// Urut waktu. Tiap status berlaku sampai perubahan berikutnya. Yang pertama bisa sebelum `from`; bila
    /// sesudahnya, keadaan sebelum itu tidak diketahui.
    changes: Vec<StatusChange>,
}

#[derive(Clone, Copy, Serialize)]
struct StatusChange {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    status: LinkStatus,
}

#[derive(FromRow)]
struct HistoryRow {
    id: Uuid,
    name: String,
    status: LinkStatus,
    since: OffsetDateTime,
    at: Option<OffsetDateTime>,
    was: Option<LinkStatus>,
}

/// Perubahan status semua jalur aktif, untuk pita waktu di dashboard.
pub async fn history(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<HistoryQuery>,
) -> ApiResult<Json<History>> {
    let to = OffsetDateTime::now_utc();
    let from = to - Duration::minutes(query.minutes);
    let rows: Vec<HistoryRow> = sqlx::query_as(
        "SELECT l.id, l.name, l.status, coalesce(l.last_state_change_at, l.updated_at) AS since,
                e.at, e.status AS was
         FROM network_links l
         LEFT JOIN LATERAL (
             SELECT id, at, status FROM network_link_events
             WHERE link_id = l.id AND at >= coalesce(
                 (SELECT max(at) FROM network_link_events WHERE link_id = l.id AND at <= $1), $1)
             ORDER BY at DESC, id DESC LIMIT $2
         ) e ON true
         WHERE l.enabled ORDER BY lower(l.name), l.id, e.at, e.id",
    )
    .bind(from)
    .bind(MAX_CHANGES)
    .fetch_all(&state.db)
    .await?;
    let mut links: Vec<LinkHistory> = Vec::new();
    for rows in rows.chunk_by(|a, b| a.id == b.id) {
        let mut changes: Vec<StatusChange> = rows
            .iter()
            .filter_map(|row| {
                Some(StatusChange {
                    at: row.at?,
                    status: row.was?,
                })
            })
            .collect();
        let Some(link) = rows.first() else { continue };
        // Jalur baru belum punya catatan, dan mengganti port mengembalikan status tanpa mencatatnya.
        if changes.last().is_none_or(|last| last.status != link.status) {
            changes.push(StatusChange {
                at: link.since,
                status: link.status,
            });
        }
        links.push(LinkHistory {
            id: link.id,
            name: link.name.clone(),
            changes,
        });
    }
    Ok(Json(History { from, to, links }))
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct EventFilter {
    #[serde(default = "default_limit")]
    #[validate(range(min = 1, max = 200, message = "harus 1 sampai 200"))]
    limit: i64,
    cursor: Option<Cursor>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct LinkEvent {
    id: i64,
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    status: LinkStatus,
    /// `up`, `down`, atau `unreachable`.
    a_state: String,
    b_state: String,
    /// Yang pertama melaporkan: `trap`, `syslog`, atau `polling`.
    source: String,
}

#[derive(Serialize)]
pub struct EventList {
    items: Vec<LinkEvent>,
    next_cursor: Option<Cursor>,
}

/// Riwayat status, terbaru dulu.
pub async fn events(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(filter): ApiQuery<EventFilter>,
) -> ApiResult<Json<EventList>> {
    find(&state.db, id).await?;
    let mut items: Vec<LinkEvent> = sqlx::query_as(
        "SELECT id, at, status, a_state, b_state, source FROM network_link_events
         WHERE link_id = $1 AND ($2::timestamptz IS NULL OR (at, id) < ($2, $3))
         ORDER BY at DESC, id DESC LIMIT $4",
    )
    .bind(id)
    .bind(filter.cursor.map(|c| c.at))
    .bind(filter.cursor.map(|c| c.id))
    .bind(filter.limit + 1)
    .fetch_all(&state.db)
    .await?;
    let next_cursor = cursor::next(&mut items, filter.limit, |event| Cursor {
        at: event.at,
        id: event.id,
    });
    Ok(Json(EventList { items, next_cursor }))
}
