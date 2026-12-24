use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use nms_shared::db;
use serde::Serialize;

use crate::AppState;

#[derive(Serialize)]
pub struct Health {
    status: &'static str,
    database: &'static str,
}

/// 200 bila API dan DB sehat, 503 bila API hidup tetapi DB tidak menjawab.
pub async fn health(State(state): State<AppState>) -> (StatusCode, Json<Health>) {
    let (code, status, database) = match db::ping(&state.db, Duration::from_secs(2)).await {
        Ok(()) => (StatusCode::OK, "ok", "up"),
        Err(error) => {
            tracing::warn!(%error, "health check: database tidak menjawab");
            (StatusCode::SERVICE_UNAVAILABLE, "degraded", "down")
        }
    };
    (code, Json(Health { status, database }))
}
