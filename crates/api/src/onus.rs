//! ONU pelanggan per port PON di OLT.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiResult;
use crate::extract::ApiQuery;

#[derive(Deserialize, Validate)]
pub struct Filter {
    device_id: Option<Uuid>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Pon {
    device_id: Uuid,
    device_name: String,
    /// Status perangkatnya. Selain `up`, jumlah ONU di bawah adalah keadaan terakhir yang terbaca.
    device_status: String,
    name: String,
    /// `null` bila port PON-nya tidak dikenali.
    interface_id: Option<Uuid>,
    oper_status: Option<i16>,
    total: i64,
    online: i64,
    /// Yang paling baru putus lebih dulu.
    offline: sqlx::types::Json<Vec<Offline>>,
}

#[derive(Serialize, Deserialize)]
struct Offline {
    number: i32,
    /// `null`: sudah offline sejak pertama kali dipantau.
    #[serde(with = "time::serde::rfc3339::option")]
    since: Option<OffsetDateTime>,
}

/// Juga dibaca teknisi, jadi tanpa alamat dan pengaturan SNMP. PON dengan ONU offline terbanyak lebih dulu.
pub async fn pons(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<Vec<Pon>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT d.id AS device_id, d.name AS device_name, d.status AS device_status,
                    p.pon AS name, p.interface_id, i.oper_status, p.total, p.online, p.offline
             FROM (SELECT device_id, pon,
                          (array_agg(interface_id ORDER BY seen_at DESC))[1] AS interface_id,
                          count(*) AS total, count(*) FILTER (WHERE is_online) AS online,
                          coalesce(jsonb_agg(jsonb_build_object('number', number,
                                                                'since', changed_at)
                                             ORDER BY changed_at DESC NULLS LAST, number)
                                   FILTER (WHERE NOT is_online), '[]') AS offline
                   FROM onus WHERE $1::uuid IS NULL OR device_id = $1
                   GROUP BY device_id, pon) p
             JOIN devices d ON d.id = p.device_id AND d.enabled
             LEFT JOIN interfaces i ON i.id = p.interface_id
             ORDER BY p.total - p.online DESC, lower(d.name), d.id, i.if_index, p.pon",
        )
        .bind(filter.device_id)
        .fetch_all(&state.db)
        .await?,
    ))
}
