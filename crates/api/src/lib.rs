mod addresses;
mod alerts;
pub mod auth;
mod credentials;
mod cursor;
mod device_health;
mod devices;
pub mod error;
mod extract;
mod feed;
mod health;
pub mod limit;
mod links;
pub mod logs;
mod maintenance;
mod monitoring;
mod netwatch;
mod notifications;
mod onus;
mod optics;
pub mod password;
mod pops;
mod port_control;
mod reports;
mod services;
mod system_update;
pub mod users;
mod vpn;
pub mod ws;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, Method, header};
use axum::middleware::from_fn_with_state;
use axum::routing::{get, patch, post, put};
use nms_shared::AppError;
use nms_shared::crypto::SecretCipher;
use nms_shared::timezone::AppTimezone;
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
    pub timezone: AppTimezone,
    /// Folder bersama dengan `deploy.sh`; `None` mematikan pembaruan dari web.
    pub update_dir: Option<PathBuf>,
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
        .route("/devices/{id}/health", patch(device_health::set_limits))
        .route(
            "/devices/{id}/maintenance",
            post(maintenance::start_device).delete(maintenance::stop_device),
        )
        .route(
            "/devices/{id}/port-control",
            get(port_control::get).delete(port_control::remove),
        )
        .route(
            "/devices/{id}/port-control/login",
            put(port_control::save_login),
        )
        .route(
            "/devices/{id}/port-control/login/test",
            post(port_control::test_login),
        )
        .route(
            "/devices/{id}/port-control/ports",
            put(port_control::set_ports),
        )
        .route("/interfaces/{id}/disable", post(port_control::disable))
        .route("/interfaces/{id}/enable", post(port_control::enable))
        .route("/pops", get(pops::list).post(pops::create))
        .route(
            "/pops/{id}",
            get(pops::get).patch(pops::update).delete(pops::delete),
        )
        .route(
            "/ip-networks",
            get(addresses::networks).post(addresses::create_network),
        )
        .route(
            "/ip-networks/{id}",
            patch(addresses::update_network).delete(addresses::delete_network),
        )
        .route("/ip-networks/{id}/addresses", get(addresses::list))
        .route("/ip-addresses", post(addresses::create))
        .route(
            "/ip-addresses/{id}",
            patch(addresses::update).delete(addresses::delete),
        )
        .route("/links", get(links::list).post(links::create))
        .route(
            "/links/{id}",
            get(links::get).patch(links::update).delete(links::delete),
        )
        .route(
            "/links/{id}/maintenance",
            post(maintenance::start_link).delete(maintenance::stop_link),
        )
        .route("/links/{id}/events", get(links::events))
        .route("/logs", get(logs::list))
        .route("/optics", get(optics::list))
        .route("/optics/normals", get(optics::normals))
        .route("/pons", get(onus::pons))
        .route(
            "/interfaces/{id}/optics",
            get(optics::get).patch(optics::set_limits),
        )
        .route("/devices/{id}/interfaces", get(monitoring::interfaces))
        .route("/devices/{id}/metrics", get(monitoring::device_metrics))
        .route("/interfaces/{id}", patch(monitoring::set_monitored))
        .route(
            "/interfaces/{id}/metrics",
            get(monitoring::interface_metrics),
        )
        .route("/dashboard/summary", get(monitoring::summary))
        .route("/dashboard/devices", get(monitoring::board_devices))
        .route("/dashboard/traffic", get(monitoring::traffic))
        .route("/dashboard/link-history", get(links::history))
        .route("/dashboard/services", get(services::board))
        .route("/reports/availability", get(reports::availability))
        .route("/services", get(services::list).post(services::create))
        .route("/services/netwatch", post(netwatch::add))
        .route("/netwatch", get(netwatch::list))
        .route(
            "/services/{id}",
            get(services::get)
                .patch(services::update)
                .delete(services::delete),
        )
        .route("/services/{id}/checks", get(services::checks))
        .route("/alerts", get(alerts::list))
        .route("/alerts/{id}/acknowledge", post(alerts::acknowledge))
        .route("/alerts/{id}/resolve", post(alerts::resolve))
        .route(
            "/notifications/channels",
            get(notifications::list).post(notifications::create),
        )
        .route(
            "/notifications/channels/{id}",
            patch(notifications::update).delete(notifications::delete),
        )
        .route("/notifications/test", post(notifications::test))
        .route("/notifications/outbox", get(notifications::history))
        .route(
            "/notifications/outbox/{id}/retry",
            post(notifications::retry),
        )
        .route(
            "/system/update",
            get(system_update::get).post(system_update::start),
        )
        .route("/system/update/check", post(system_update::check))
        .route("/vpn/server", get(vpn::server).patch(vpn::update_server))
        .route("/vpn/peers", get(vpn::list).post(vpn::create))
        .route("/vpn/peers/{id}", patch(vpn::update).delete(vpn::delete))
        .route("/vpn/peers/{id}/config", get(vpn::config))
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
