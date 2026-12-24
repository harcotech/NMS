//! Daftar alert dan tindak lanjutnya.

use axum::Json;
use axum::extract::State;
use nms_shared::events::{Event, publish};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::{CurrentUser, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, ApiQuery, default_limit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
enum Severity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
enum AlertStatus {
    Open,
    Acknowledged,
    Resolved,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Alert {
    id: Uuid,
    device_id: Uuid,
    device_name: String,
    interface_id: Option<Uuid>,
    if_name: Option<String>,
    rule_type: String,
    severity: Severity,
    status: AlertStatus,
    message: String,
    #[serde(with = "time::serde::rfc3339")]
    triggered_at: OffsetDateTime,
    acknowledged_by: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    acknowledged_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    resolved_at: Option<OffsetDateTime>,
}

#[derive(Serialize)]
pub struct AlertList {
    items: Vec<Alert>,
    total: i64,
}

/// `active` = open atau acknowledged.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StatusFilter {
    Active,
    Open,
    Acknowledged,
    Resolved,
}

impl StatusFilter {
    fn statuses(self) -> Vec<String> {
        match self {
            Self::Active => vec!["open".into(), "acknowledged".into()],
            Self::Open => vec!["open".into()],
            Self::Acknowledged => vec!["acknowledged".into()],
            Self::Resolved => vec!["resolved".into()],
        }
    }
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
    status: Option<StatusFilter>,
    severity: Option<Severity>,
    device_id: Option<Uuid>,
}

macro_rules! select_alert {
    ($tail:literal) => {
        concat!(
            "SELECT a.id, a.device_id, d.name AS device_name, a.interface_id,
                    coalesce(i.if_name, i.if_descr) AS if_name, a.rule_type, a.severity,
                    a.status, a.message, a.triggered_at, u.username AS acknowledged_by,
                    a.acknowledged_at, a.resolved_at
             FROM alerts a JOIN devices d ON d.id = a.device_id
             LEFT JOIN interfaces i ON i.id = a.interface_id
             LEFT JOIN users u ON u.id = a.acknowledged_by ",
            $tail
        )
    };
}

macro_rules! matching {
    () => {
        "WHERE ($1::text[] IS NULL OR a.status = ANY($1))
           AND ($2::text IS NULL OR a.severity = $2)
           AND ($3::uuid IS NULL OR a.device_id = $3) "
    };
}

pub async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<AlertList>> {
    const ITEMS: &str = concat!(
        select_alert!(""),
        matching!(),
        "ORDER BY a.triggered_at DESC, a.id LIMIT $4 OFFSET $5"
    );
    const TOTAL: &str = concat!("SELECT count(*) FROM alerts a ", matching!());
    let statuses = filter.status.map(StatusFilter::statuses);
    let items = sqlx::query_as(ITEMS)
        .bind(&statuses)
        .bind(filter.severity)
        .bind(filter.device_id)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&state.db)
        .await?;
    let total = sqlx::query_scalar(TOTAL)
        .bind(&statuses)
        .bind(filter.severity)
        .bind(filter.device_id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(AlertList { items, total }))
}

pub async fn acknowledge(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Alert>> {
    change(
        &state,
        &actor,
        id,
        "UPDATE alerts SET status = 'acknowledged', acknowledged_by = $2, acknowledged_at = now()
         WHERE id = $1 AND status = 'open' RETURNING device_id",
        "alert sudah di-acknowledge atau selesai",
    )
    .await
}

/// Alert link dan perangkat baru muncul lagi setelah kondisinya pulih lalu terjadi lagi.
pub async fn resolve(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Alert>> {
    change(
        &state,
        &actor,
        id,
        "UPDATE alerts SET status = 'resolved', resolved_at = now(),
             acknowledged_by = coalesce(acknowledged_by, $2),
             acknowledged_at = coalesce(acknowledged_at, now())
         WHERE id = $1 AND status <> 'resolved' RETURNING device_id",
        "alert sudah selesai",
    )
    .await
}

async fn change(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
    update: &'static str,
    conflict: &'static str,
) -> ApiResult<Json<Alert>> {
    let mut tx = state.db.begin().await?;
    let device: Option<Uuid> = sqlx::query_scalar(update)
        .bind(id)
        .bind(actor.id)
        .fetch_optional(&mut *tx)
        .await?;
    let alert: Alert = sqlx::query_as(select_alert!("WHERE a.id = $1"))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;
    let device_id = device.ok_or(ApiError::Conflict(conflict))?;
    publish(&mut *tx, &Event::Alerts { device_id }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, alert = %id, status = ?alert.status, "alert diubah");
    Ok(Json(alert))
}
