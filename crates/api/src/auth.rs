//! Access token JWT berumur pendek dan refresh token acak yang dirotasi.

use std::time::Duration;

use axum::Json;
use axum::extract::{FromRequestParts, MatchedPath, Request, State};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use nms_shared::config::AuthConfig;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::ApiJson;
use crate::limit::Client;
use crate::users::Role;

const ISSUER: &str = "nms";
const COOKIE: &str = "nms_refresh";
const COOKIE_PATH: &str = "/api/v1/auth";

pub struct AuthKeys {
    encoding: EncodingKey,
    decoding: DecodingKey,
    validation: Validation,
    access_ttl: Duration,
    refresh_ttl: Duration,
    cookie_secure: bool,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    sub: Uuid,
    iss: String,
    aud: String,
    iat: i64,
    exp: i64,
}

impl AuthKeys {
    pub fn new(config: AuthConfig) -> Result<Self, jsonwebtoken::errors::Error> {
        let secret = config.jwt_secret.expose_secret().as_bytes();
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&[ISSUER]);
        validation.set_audience(&[ISSUER]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        validation.leeway = 5;
        Ok(Self {
            encoding: EncodingKey::from_secret(secret)?,
            decoding: DecodingKey::from_secret(secret)?,
            validation,
            access_ttl: config.access_ttl,
            refresh_ttl: config.refresh_ttl,
            cookie_secure: config.cookie_secure,
        })
    }

    fn access_token(&self, user: Uuid) -> ApiResult<String> {
        let now = OffsetDateTime::now_utc();
        let claims = Claims {
            sub: user,
            iss: ISSUER.into(),
            aud: ISSUER.into(),
            iat: now.unix_timestamp(),
            exp: (now + self.access_ttl).unix_timestamp(),
        };
        jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &self.encoding)
            .map_err(ApiError::internal)
    }

    fn verify(&self, token: &str) -> Option<Uuid> {
        jsonwebtoken::decode::<Claims>(token, &self.decoding, &self.validation)
            .ok()
            .map(|data| data.claims.sub)
    }

    fn cookie(&self, value: String) -> Cookie<'static> {
        Cookie::build((COOKIE, value))
            .path(COOKIE_PATH)
            .http_only(true)
            .secure(self.cookie_secure)
            .same_site(SameSite::Strict)
            .max_age(self.refresh_ttl.try_into().unwrap_or(time::Duration::MAX))
            .build()
    }
}

/// User dari access token. Role dan status aktif dibaca dari DB pada setiap permintaan,
/// jadi penonaktifan dan perubahan role langsung berlaku.
#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
pub struct CurrentUser {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: Role,
}

/// Yang dibutuhkan dashboard teknisi. Route lain, termasuk yang ditambahkan nanti, ditolak. Jangan memasukkan
/// endpoint yang memuat alamat IP, akun SNMP, atau log perangkat.
fn technician_may(method: &Method, path: &str) -> bool {
    matches!(
        (method.as_str(), path),
        (
            "GET",
            "/api/v1/auth/me"
                | "/api/v1/dashboard/summary"
                | "/api/v1/dashboard/devices"
                | "/api/v1/links"
                | "/api/v1/alerts"
                | "/api/v1/optics"
                | "/api/v1/pons"
                | "/api/v1/devices/{id}/interfaces"
        ) | ("POST", "/api/v1/auth/ws-ticket")
    )
}

/// Middleware untuk semua route yang butuh login.
pub async fn require_login(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> ApiResult<Response> {
    let id = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|token| state.auth.verify(token))
        .ok_or(ApiError::Unauthorized)?;
    let user: CurrentUser =
        sqlx::query_as("SELECT id, username, email, role FROM users WHERE id = $1 AND is_active")
            .bind(id)
            .fetch_optional(&state.db)
            .await?
            .ok_or(ApiError::Unauthorized)?;
    if user.role == Role::Technician
        && !request
            .extensions()
            .get::<MatchedPath>()
            .is_some_and(|path| technician_may(request.method(), path.as_str()))
    {
        return Err(ApiError::Forbidden);
    }
    request.extensions_mut().insert(user);
    Ok(next.run(request).await)
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        // Tidak ada berarti route lupa dipasang di balik `require_login`: tetap tolak.
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or(ApiError::Unauthorized)
    }
}

/// Hanya admin.
pub struct Admin(pub CurrentUser);
/// Admin atau operator.
pub struct Operator(pub CurrentUser);

impl<S: Send + Sync> FromRequestParts<S> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        match user.role {
            Role::Admin => Ok(Self(user)),
            Role::Operator | Role::Viewer | Role::Technician => Err(ApiError::Forbidden),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Operator {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        match user.role {
            Role::Admin | Role::Operator => Ok(Self(user)),
            Role::Viewer | Role::Technician => Err(ApiError::Forbidden),
        }
    }
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Login {
    #[validate(length(min = 1, max = 64, message = "wajib diisi, maksimal 64 karakter"))]
    username: String,
    password: SecretString,
}

#[derive(Serialize)]
pub struct Session {
    access_token: String,
    token_type: &'static str,
    expires_in: u64,
    user: CurrentUser,
}

pub async fn login(
    State(state): State<AppState>,
    Client(client): Client,
    jar: CookieJar,
    ApiJson(input): ApiJson<Login>,
) -> ApiResult<(CookieJar, Json<Session>)> {
    state.limits.login.check(client)?;
    // Password sangat panjang tidak mungkin benar; jangan habiskan CPU untuk itu.
    if input.password.expose_secret().len() > 1024 {
        return Err(ApiError::Unauthorized);
    }
    let found: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT id, password_hash FROM users WHERE lower(username) = lower($1) AND is_active",
    )
    .bind(&input.username)
    .fetch_optional(&state.db)
    .await?;
    let (id, hash) = found.unzip();
    let matches = state.passwords.verify(input.password, hash).await?;
    let Some(id) = id.filter(|_| matches) else {
        tracing::warn!(username = ?input.username, "login gagal");
        return Err(ApiError::Unauthorized);
    };
    sqlx::query("DELETE FROM refresh_tokens WHERE user_id = $1 AND expires_at < now()")
        .bind(id)
        .execute(&state.db)
        .await?;
    tracing::info!(user = %id, "login berhasil");
    open_session(&state, jar, id).await
}

pub async fn refresh(
    State(state): State<AppState>,
    Client(client): Client,
    jar: CookieJar,
) -> ApiResult<(CookieJar, Json<Session>)> {
    state.limits.refresh.check(client)?;
    let hash = jar
        .get(COOKIE)
        .map(|c| token_hash(c.value()))
        .ok_or(ApiError::Unauthorized)?;
    // Satu pernyataan atomik: token yang sama hanya bisa ditukar sekali.
    let user: Option<Uuid> = sqlx::query_scalar(
        "UPDATE refresh_tokens SET revoked_at = now()
         WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now()
         RETURNING user_id",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await?;
    if let Some(user) = user {
        return open_session(&state, jar, user).await;
    }
    // Token yang sudah dipakai muncul lagi: mungkin dicuri, jadi tutup semua sesi user itu.
    let reused: Option<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM refresh_tokens WHERE token_hash = $1 AND revoked_at IS NOT NULL",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await?;
    if let Some(user) = reused {
        tracing::warn!(%user, "refresh token dipakai ulang; semua sesi user ditutup");
        revoke_sessions(&state.db, user).await?;
    }
    Err(ApiError::Unauthorized)
}

pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> ApiResult<(CookieJar, StatusCode)> {
    if let Some(cookie) = jar.get(COOKIE) {
        sqlx::query("DELETE FROM refresh_tokens WHERE token_hash = $1")
            .bind(token_hash(cookie.value()))
            .execute(&state.db)
            .await?;
    }
    let jar = jar.remove(Cookie::build(COOKIE).path(COOKIE_PATH));
    Ok((jar, StatusCode::NO_CONTENT))
}

pub async fn me(user: CurrentUser) -> Json<CurrentUser> {
    Json(user)
}

pub async fn revoke_sessions(db: impl sqlx::PgExecutor<'_>, user: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user)
    .execute(db)
    .await
    .map(drop)
}

async fn open_session(
    state: &AppState,
    jar: CookieJar,
    id: Uuid,
) -> ApiResult<(CookieJar, Json<Session>)> {
    let mut random = [0u8; 32];
    getrandom::fill(&mut random).map_err(ApiError::internal)?;
    let token = URL_SAFE_NO_PAD.encode(random);
    // Hanya user aktif yang mendapat sesi baru, termasuk saat refresh.
    let user: CurrentUser = sqlx::query_as(
        "WITH u AS (SELECT id, username, email, role FROM users WHERE id = $1 AND is_active),
              t AS (INSERT INTO refresh_tokens (user_id, token_hash, expires_at)
                    SELECT id, $2, $3 FROM u)
         SELECT * FROM u",
    )
    .bind(id)
    .bind(token_hash(&token))
    .bind(OffsetDateTime::now_utc() + state.auth.refresh_ttl)
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::Unauthorized)?;
    let session = Session {
        access_token: state.auth.access_token(id)?,
        token_type: "Bearer",
        expires_in: state.auth.access_ttl.as_secs(),
        user,
    };
    Ok((jar.add(state.auth.cookie(token)), Json(session)))
}

/// Token acak 256-bit, jadi SHA-256 tanpa salt sudah cukup.
fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}
