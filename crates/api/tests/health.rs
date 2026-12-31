mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn a_stopped_worker_is_reported_without_failing(db: PgPool) -> TestResult {
    for (age, worker) in [(None, "down"), (Some(5), "up"), (Some(90), "down")] {
        if let Some(seconds) = age {
            sqlx::query(
                "INSERT INTO system_heartbeats (component, status, last_heartbeat_at)
                 VALUES ('worker', 'ok', now() - make_interval(secs => $1))
                 ON CONFLICT (component) DO UPDATE SET last_heartbeat_at = excluded.last_heartbeat_at",
            )
            .bind(f64::from(seconds))
            .execute(&db)
            .await?;
        }
        let reply = app(db.clone())?.call("GET", "/health", "", None).await?;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(
            reply.json,
            json!({"status": "ok", "database": "up", "worker": worker})
        );
    }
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
