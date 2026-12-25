//! POP: lokasi tempat perangkat berada.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::{Admin, CurrentUser};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery, default_limit, nullable};

#[derive(Serialize, sqlx::FromRow)]
pub struct Pop {
    id: Uuid,
    name: String,
    code: Option<String>,
    location: Option<String>,
    notes: Option<String>,
    device_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

macro_rules! select_pop {
    ($tail:literal) => {
        concat!(
            "SELECT p.id, p.name, p.code, p.location, p.notes, p.created_at, p.updated_at,
                    (SELECT count(*) FROM devices d WHERE d.pop_id = p.id) AS device_count
             FROM pops p ",
            $tail
        )
    };
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewPop {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: String,
    #[validate(length(min = 1, max = 32, message = "harus 1 sampai 32 karakter"))]
    code: Option<String>,
    #[validate(length(max = 255, message = "maksimal 255 karakter"))]
    location: Option<String>,
    #[validate(length(max = 2000, message = "maksimal 2000 karakter"))]
    notes: Option<String>,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct PopPatch {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(min = 1, max = 32, message = "harus 1 sampai 32 karakter"))]
    code: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(max = 255, message = "maksimal 255 karakter"))]
    location: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(max = 2000, message = "maksimal 2000 karakter"))]
    notes: Option<Option<String>>,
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
pub struct PopList {
    items: Vec<Pop>,
    total: i64,
}

macro_rules! matching {
    () => {
        "WHERE ($1::text IS NULL OR strpos(lower(p.name), lower($1)) > 0
                                 OR strpos(lower(p.code), lower($1)) > 0) "
    };
}

pub async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<PopList>> {
    const ITEMS: &str = concat!(
        select_pop!(""),
        matching!(),
        "ORDER BY lower(p.name) LIMIT $2 OFFSET $3"
    );
    const TOTAL: &str = concat!("SELECT count(*) FROM pops p ", matching!());
    let items = sqlx::query_as(ITEMS)
        .bind(&filter.search)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&state.db)
        .await?;
    let total = sqlx::query_scalar(TOTAL)
        .bind(&filter.search)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(PopList { items, total }))
}

async fn find(db: impl sqlx::PgExecutor<'_>, id: Uuid) -> ApiResult<Pop> {
    sqlx::query_as(select_pop!("WHERE p.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

pub async fn get(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Pop>> {
    find(&state.db, id).await.map(Json)
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewPop>,
) -> ApiResult<(StatusCode, Json<Pop>)> {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO pops (id, name, code, location, notes) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(input.name)
        .bind(input.code)
        .bind(input.location)
        .bind(input.notes)
        .execute(&state.db)
        .await?;
    tracing::info!(actor = %actor.id, pop = %id, "POP dibuat");
    Ok((StatusCode::CREATED, Json(find(&state.db, id).await?)))
}

pub async fn update(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<PopPatch>,
) -> ApiResult<Json<Pop>> {
    let updated = sqlx::query(
        "UPDATE pops SET
             name = coalesce($2, name),
             code = CASE WHEN $3 THEN $4 ELSE code END,
             location = CASE WHEN $5 THEN $6 ELSE location END,
             notes = CASE WHEN $7 THEN $8 ELSE notes END
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.name)
    .bind(input.code.is_some())
    .bind(input.code.flatten())
    .bind(input.location.is_some())
    .bind(input.location.flatten())
    .bind(input.notes.is_some())
    .bind(input.notes.flatten())
    .execute(&state.db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(actor = %actor.id, pop = %id, "POP diubah");
    find(&state.db, id).await.map(Json)
}

pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let deleted = sqlx::query("DELETE FROM pops WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(|error| {
            // Saat menghapus, foreign key ini berarti masih ada perangkat di POP.
            if error
                .as_database_error()
                .is_some_and(|e| e.constraint() == Some("devices_pop_id_fkey"))
            {
                ApiError::Conflict("POP masih punya perangkat; pindahkan dulu perangkatnya")
            } else {
                error.into()
            }
        })?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(actor = %actor.id, pop = %id, "POP dihapus");
    Ok(StatusCode::NO_CONTENT)
}
