use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use nms_shared::db;
use serde::Serialize;
use sqlx::PgPool;
use tokio::time::timeout;

use crate::AppState;

const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Serialize)]
pub struct Health {
    status: &'static str,
    database: &'static str,
    /// Tidak ada bila database mati, karena tidak bisa diketahui.
    #[serde(skip_serializing_if = "Option::is_none")]
    worker: Option<&'static str>,
}

/// 200 bila API dan DB sehat, 503 bila API hidup tetapi DB tidak menjawab. Worker yang berhenti tetap 200, supaya
/// container tidak dianggap rusak; penjaga dari luar (`deploy/watchdog.sh`) membacanya dari isi jawaban.
pub async fn health(State(state): State<AppState>) -> (StatusCode, Json<Health>) {
    let (code, status, database, worker) = match db::ping(&state.db, PATIENCE).await {
        Ok(()) => {
            let worker = if worker_alive(&state.db).await {
                "up"
            } else {
                "down"
            };
            (StatusCode::OK, "ok", "up", Some(worker))
        }
        Err(error) => {
            tracing::warn!(%error, "health check: database tidak menjawab");
            (StatusCode::SERVICE_UNAVAILABLE, "degraded", "down", None)
        }
    };
    let health = Health {
        status,
        database,
        worker,
    };
    (code, Json(health))
}

async fn worker_alive(db: &PgPool) -> bool {
    let beat = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM system_heartbeats
             WHERE component = 'worker' AND last_heartbeat_at > now() - interval '1 minute')",
    )
    .fetch_one(db);
    match timeout(PATIENCE, beat).await {
        Ok(Ok(alive)) => alive,
        Ok(Err(error)) => {
            tracing::warn!(%error, "health check: catatan worker tidak terbaca");
            false
        }
        Err(_) => {
            tracing::warn!("health check: catatan worker terlalu lama dibaca");
            false
        }
    }
}
