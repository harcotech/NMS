//! Laporan ketersediaan perangkat dari sampel polling yang masih disimpan.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, ApiResult};
use crate::extract::ApiQuery;

const MAX_RANGE: Duration = Duration::days(366);

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Period {
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Availability {
    device_id: Uuid,
    device_name: String,
    hostname_or_ip: String,
    /// Bagian polling yang dijawab; kosong bila tidak ada sampel.
    availability_percent: Option<f64>,
    samples: i64,
    /// Sampel tertua di periode ini, supaya cakupan yang tidak penuh terlihat.
    #[serde(with = "time::serde::rfc3339::option")]
    first_sample_at: Option<OffsetDateTime>,
    outages: i64,
    rtt_ms: Option<f64>,
}

#[derive(Serialize)]
pub struct Report {
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
    items: Vec<Availability>,
}

pub async fn availability(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(Period { from, to }): ApiQuery<Period>,
) -> ApiResult<Json<Report>> {
    if from >= to {
        return Err(ApiError::field("from", "harus sebelum `to`"));
    }
    if to - from > MAX_RANGE {
        return Err(ApiError::field("from", "rentang maksimal 366 hari"));
    }
    let items = sqlx::query_as(
        "SELECT d.id AS device_id, d.name AS device_name, d.hostname_or_ip,
                100.0::float8 * m.reachable / nullif(m.samples, 0) AS availability_percent,
                m.samples, m.first_sample_at, m.rtt_ms,
                (SELECT count(*) FROM alerts a
                 WHERE a.device_id = d.id AND a.rule_type = 'device_down'
                   AND a.triggered_at >= $1 AND a.triggered_at < $2) AS outages
         FROM devices d CROSS JOIN LATERAL (
             SELECT count(*) AS samples, count(*) FILTER (WHERE is_reachable) AS reachable,
                    min(collected_at) AS first_sample_at, avg(rtt_ms)::float8 AS rtt_ms
             FROM device_metrics
             WHERE device_id = d.id AND collected_at >= $1 AND collected_at < $2
         ) m
         ORDER BY availability_percent NULLS LAST, d.name",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Report { from, to, items }))
}
