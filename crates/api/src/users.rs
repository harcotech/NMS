//! Manajemen user, khusus admin.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;
use validator::{Validate, ValidationError};

use crate::AppState;
use crate::auth::{Admin, revoke_sessions};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Page};
use crate::password::{NewPassword, Passwords, check_strength};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Role {
    Admin,
    Operator,
    Viewer,
    /// Hanya halaman dashboard teknisi; lihat `auth::technician_may`.
    Technician,
}

/// Tanpa `password_hash`: kolom itu tidak pernah keluar dari DB lewat API.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: Role,
    pub is_active: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Serialize)]
pub struct UserList {
    items: Vec<User>,
    total: i64,
}

fn check_username(username: &str) -> Result<(), ValidationError> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if (3..=64).contains(&username.len()) && username.chars().all(allowed) {
        Ok(())
    } else {
        Err(ValidationError::new("username")
            .with_message("harus 3 sampai 64 karakter: huruf, angka, titik, _ atau -".into()))
    }
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewUser {
    #[validate(custom(function = check_username))]
    pub username: String,
    #[validate(
        email(message = "bukan alamat email yang valid"),
        length(max = 254, message = "maksimal 254 karakter")
    )]
    pub email: String,
    #[validate(custom(function = check_strength))]
    pub password: NewPassword,
    pub role: Role,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UserPatch {
    #[validate(
        email(message = "bukan alamat email yang valid"),
        length(max = 254, message = "maksimal 254 karakter")
    )]
    email: Option<String>,
    #[validate(custom(function = check_strength))]
    password: Option<NewPassword>,
    role: Option<Role>,
    is_active: Option<bool>,
}

pub async fn list(
    _: Admin,
    State(state): State<AppState>,
    ApiQuery(page): ApiQuery<Page>,
) -> ApiResult<Json<UserList>> {
    let items = sqlx::query_as(
        "SELECT id, username, email, role, is_active, created_at, updated_at
         FROM users ORDER BY lower(username) LIMIT $1 OFFSET $2",
    )
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&state.db)
    .await?;
    let total = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&state.db)
        .await?;
    Ok(Json(UserList { items, total }))
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewUser>,
) -> ApiResult<(StatusCode, Json<User>)> {
    let user = insert(&state.db, &state.passwords, input).await?;
    tracing::info!(actor = %actor.id, user = %user.id, role = ?user.role, "user dibuat");
    Ok((StatusCode::CREATED, Json(user)))
}

/// Dipakai API dan perintah `create-admin`. Input harus sudah divalidasi.
pub async fn insert(db: &PgPool, passwords: &Passwords, input: NewUser) -> ApiResult<User> {
    let hash = passwords.hash(input.password.0).await?;
    sqlx::query_as(
        "INSERT INTO users (username, email, password_hash, role) VALUES ($1, $2, $3, $4)
         RETURNING id, username, email, role, is_active, created_at, updated_at",
    )
    .bind(input.username)
    .bind(input.email)
    .bind(hash)
    .bind(input.role)
    .fetch_one(db)
    .await
    .map_err(Into::into)
}

pub async fn update(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<UserPatch>,
) -> ApiResult<Json<User>> {
    let hash = match input.password {
        Some(password) => Some(state.passwords.hash(password.0).await?),
        None => None,
    };
    let mut tx = state.db.begin().await?;
    if input.is_active == Some(false) || input.role.is_some_and(|r| r != Role::Admin) {
        keep_one_admin(&mut tx, id).await?;
    }
    let user: User = sqlx::query_as(
        "UPDATE users SET email = coalesce($2, email), password_hash = coalesce($3, password_hash),
                role = coalesce($4, role), is_active = coalesce($5, is_active)
         WHERE id = $1
         RETURNING id, username, email, role, is_active, created_at, updated_at",
    )
    .bind(id)
    .bind(input.email)
    .bind(&hash)
    .bind(input.role)
    .bind(input.is_active)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if hash.is_some() || !user.is_active {
        revoke_sessions(&mut *tx, id).await?;
    }
    tx.commit().await?;
    tracing::info!(actor = %actor.id, user = %id, password_changed = hash.is_some(), "user diubah");
    Ok(Json(user))
}

pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    keep_one_admin(&mut tx, id).await?;
    let deleted = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tx.commit().await?;
    tracing::info!(actor = %actor.id, user = %id, "user dihapus");
    Ok(StatusCode::NO_CONTENT)
}

/// Tolak bila `id` adalah satu-satunya admin aktif. Baris admin dikunci sampai transaksi
/// selesai, jadi dua permintaan bersamaan tidak bisa saling menghapus admin terakhir.
async fn keep_one_admin(tx: &mut PgConnection, id: Uuid) -> ApiResult<()> {
    let admins: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users WHERE role = 'admin' AND is_active ORDER BY id FOR UPDATE",
    )
    .fetch_all(tx)
    .await?;
    if admins == [id] {
        return Err(ApiError::Conflict(
            "admin aktif terakhir tidak boleh dihilangkan",
        ));
    }
    Ok(())
}
