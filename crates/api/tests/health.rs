mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn healthy_with_database(db: PgPool) -> TestResult {
    let reply = app(db)?.call("GET", "/health", "", None).await?;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json, json!({"status": "ok", "database": "up"}));
    Ok(())
}

#[tokio::test]
async fn degraded_without_database() -> TestResult {
    // Port 1 tidak dilayani siapa pun.
    let db = PgPool::connect_lazy("postgres://nms:rahasia-db@127.0.0.1:1/nms")?;
    let reply = app(db)?.call("GET", "/health", "", None).await?;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        reply.json,
        json!({"status": "degraded", "database": "down"})
    );
    Ok(())
}
