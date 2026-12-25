//! Mode maintenance: notifikasi perangkat atau jalur ditahan sampai waktunya habis.
//! Polling dan pencatatan alert tetap berjalan.

use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::Operator;
use crate::devices::{self, Device};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath};
use crate::links::{self, Link};

/// Durasi, bukan jam selesai, supaya jam komputer pengguna yang salah tidak berpengaruh.
/// Selalu ada batasnya agar maintenance yang terlupa tidak membungkam alert selamanya.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Start {
    #[validate(range(min = 1, max = 10080, message = "harus 1 sampai 10080 menit (7 hari)"))]
    duration_minutes: i32,
}

const START_DEVICE: &str =
    "UPDATE devices SET maintenance_until = now() + make_interval(mins => $2) WHERE id = $1";
const START_LINK: &str =
    "UPDATE network_links SET maintenance_until = now() + make_interval(mins => $2) WHERE id = $1";
// Waktu selesai disimpan, bukan dikosongkan: notifikasi yang tertahan dihitung sejak saat ini.
const STOP_DEVICE: &str =
    "UPDATE devices SET maintenance_until = least(maintenance_until, now()) WHERE id = $1";
const STOP_LINK: &str =
    "UPDATE network_links SET maintenance_until = least(maintenance_until, now()) WHERE id = $1";

async fn start(db: &PgPool, query: &'static str, id: Uuid, minutes: i32) -> ApiResult<()> {
    let updated = sqlx::query(query)
        .bind(id)
        .bind(minutes)
        .execute(db)
        .await?;
    found(updated.rows_affected())
}

async fn stop(db: &PgPool, query: &'static str, id: Uuid) -> ApiResult<()> {
    let updated = sqlx::query(query).bind(id).execute(db).await?;
    found(updated.rows_affected())
}

fn found(rows: u64) -> ApiResult<()> {
    if rows == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(())
}

pub async fn start_device(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<Start>,
) -> ApiResult<Json<Device>> {
    start(&state.db, START_DEVICE, id, input.duration_minutes).await?;
    tracing::info!(actor = %actor.id, device = %id, minutes = input.duration_minutes, "maintenance perangkat dimulai");
    devices::find(&state.db, id).await.map(Json)
}

pub async fn stop_device(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Device>> {
    stop(&state.db, STOP_DEVICE, id).await?;
    tracing::info!(actor = %actor.id, device = %id, "maintenance perangkat diakhiri");
    devices::find(&state.db, id).await.map(Json)
}

pub async fn start_link(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<Start>,
) -> ApiResult<Json<Link>> {
    start(&state.db, START_LINK, id, input.duration_minutes).await?;
    tracing::info!(actor = %actor.id, link = %id, minutes = input.duration_minutes, "maintenance jalur dimulai");
    links::find(&state.db, id).await.map(Json)
}

pub async fn stop_link(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Link>> {
    stop(&state.db, STOP_LINK, id).await?;
    tracing::info!(actor = %actor.id, link = %id, "maintenance jalur diakhiri");
    links::find(&state.db, id).await.map(Json)
}
