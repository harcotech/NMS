mod alerts;
pub mod auth;
mod credentials;
mod devices;
pub mod error;
mod extract;
mod health;
pub mod limit;
mod monitoring;
pub mod password;
mod reports;
pub mod users;
pub mod ws;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, Method, header};
use axum::middleware::from_fn_with_state;
use axum::routing::{get, patch, post};
use nms_shared::AppError;
use nms_shared::crypto::SecretCipher;
use sqlx::PgPool;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::auth::AuthKeys;
use crate::error::ApiError;
use crate::limit::Limits;
use crate::password::Passwords;
use crate::ws::Hub;

const MAX_BODY: usize = 64 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub cipher: SecretCipher,
    pub auth: Arc<AuthKeys>,
    pub passwords: Passwords,
    pub hub: Arc<Hub>,
    pub limits: Arc<Limits>,
}

/// Route baru yang butuh login harus masuk ke `private`.
pub fn router(state: AppState, cors: CorsLayer) -> Router {
    let private = Router::new()
        .route("/auth/me", get(auth::me))
        .route("/users", get(users::list).post(users::create))
        .route("/users/{id}", patch(users::update).delete(users::delete))
        .route("/devices", get(devices::list).post(devices::create))
        .route(
            "/devices/{id}",
            get(devices::get)
                .patch(devices::update)
                .delete(devices::delete),
        )
        .route("/devices/{id}/interfaces", get(monitoring::interfaces))
        .route("/devices/{id}/metrics", get(monitoring::device_metrics))
        .route("/interfaces/{id}", patch(monitoring::set_monitored))
        .route(
            "/interfaces/{id}/metrics",
            get(monitoring::interface_metrics),
        )
        .route("/dashboard/summary", get(monitoring::summary))
        .route("/reports/availability", get(reports::availability))
        .route("/alerts", get(alerts::list))
        .route("/alerts/{id}/acknowledge", post(alerts::acknowledge))
        .route("/alerts/{id}/resolve", post(alerts::resolve))
        .route("/auth/ws-ticket", post(ws::ticket))
        .route("/devices/{id}/test-snmp", post(devices::test_snmp))
        .route_layer(from_fn_with_state(state.clone(), auth::require_login));
    let public = Router::new()
        .route("/health", get(health::health))
        // Diautentikasi lewat tiket sekali pakai dari `/auth/ws-ticket`.
        .route("/ws", get(ws::connect))
        .route("/auth/login", post(auth::login))
        .route("/auth/refresh", post(auth::refresh))
        .route("/auth/logout", post(auth::logout));
    Router::new()
        .nest("/api/v1", public.merge(private))
        .fallback(async || ApiError::NotFound)
        .method_not_allowed_fallback(async || ApiError::MethodNotAllowed)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Hanya origin yang terdaftar di `CORS_ALLOWED_ORIGINS`; `*` ditolak karena cookie dipakai.
pub fn cors(origins: &[String]) -> Result<CorsLayer, AppError> {
    let origins = origins
        .iter()
        .map(|origin| {
            let scheme = origin.starts_with("http://") || origin.starts_with("https://");
            HeaderValue::from_str(origin)
                .ok()
                .filter(|_| scheme && !origin.ends_with('/'))
                .ok_or_else(|| AppError::Config {
                    name: "CORS_ALLOWED_ORIGINS",
                    reason: format!("origin tidak valid: {origin}"),
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]))
}
