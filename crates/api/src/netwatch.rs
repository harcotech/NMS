//! Netwatch yang terbaca worker di router MikroTik, dan pilihan mana yang dipantau sebagai layanan.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use nms_shared::events::{Event, publish};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult};
use crate::extract::ApiJson;

#[derive(Serialize)]
pub struct Router {
    id: Uuid,
    name: String,
    /// Kosong bila belum ada Netwatch, RouterOS-nya di bawah 7.25, atau belum sempat dibaca.
    probes: Vec<Probe>,
}

#[derive(Serialize)]
struct Probe {
    /// Pengenal di router itu, dipakai saat menambahkan.
    key: String,
    kind: String,
    host: String,
    status: String,
    /// Beberapa Netwatch memakai nama yang sama, jadi tidak bisa dipilih.
    ambiguous: bool,
    /// Layanan yang sudah memantaunya.
    service_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    key: Option<String>,
    kind: Option<String>,
    host: Option<String>,
    status: Option<String>,
    copies: Option<i32>,
    service_id: Option<Uuid>,
}

/// Semua MikroTik yang dipantau, juga yang belum punya Netwatch.
pub async fn list(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Router>>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.id, d.name, p.key, p.kind, p.host, p.status, p.copies, s.id AS service_id
         FROM devices d
         LEFT JOIN netwatch_probes p ON p.device_id = d.id
         LEFT JOIN services s ON s.device_id = p.device_id AND s.target = p.key
         WHERE d.enabled
           AND (d.sys_object_id = '1.3.6.1.4.1.14988' OR d.sys_object_id LIKE '1.3.6.1.4.1.14988.%')
         ORDER BY lower(d.name), d.id, lower(p.key), p.key",
    )
    .fetch_all(&state.db)
    .await?;
    let mut routers: Vec<Router> = Vec::new();
    for row in rows {
        if routers.last().is_none_or(|r| r.id != row.id) {
            routers.push(Router {
                id: row.id,
                name: row.name,
                probes: Vec::new(),
            });
        }
        if let (Some(router), Some(key), Some(kind), Some(host), Some(status)) =
            (routers.last_mut(), row.key, row.kind, row.host, row.status)
        {
            router.probes.push(Probe {
                key,
                kind,
                host,
                status,
                ambiguous: row.copies.is_some_and(|copies| copies > 1),
                service_id: row.service_id,
            });
        }
    }
    Ok(Json(routers))
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Add {
    device_id: Uuid,
    #[validate(length(min = 1, max = 100, message = "harus 1 sampai 100 pilihan"))]
    keys: Vec<String>,
}

#[derive(Serialize)]
pub struct Added {
    ids: Vec<Uuid>,
}

const MAX_NAME: usize = 128;

/// Nama layanan harus unik, jadi nama yang sudah dipakai ditambah nama routernya.
fn names(key: &str, router: &str) -> [String; 2] {
    let short = |text: &str| text.chars().take(MAX_NAME).collect();
    [short(key), short(&format!("{key} ({router})"))]
}

pub async fn add(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<Add>,
) -> ApiResult<(StatusCode, Json<Added>)> {
    let mut tx = state.db.begin().await?;
    let router: String = sqlx::query_scalar("SELECT name FROM devices WHERE id = $1 FOR SHARE")
        .bind(input.device_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::field("device_id", "perangkat tidak ditemukan"))?;
    let known: BTreeMap<String, i32> =
        sqlx::query_as("SELECT key, copies FROM netwatch_probes WHERE device_id = $1")
            .bind(input.device_id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    let mut ids = Vec::new();
    for key in &input.keys {
        match known.get(key) {
            None => {
                return Err(ApiError::field(
                    "keys",
                    "Netwatch tidak ada di MikroTik ini",
                ));
            }
            Some(1) => {}
            Some(_) => {
                return Err(ApiError::field(
                    "keys",
                    "ada beberapa Netwatch dengan nama yang sama; beri nama berbeda di MikroTik",
                ));
            }
        }
        let [name, longer] = names(key, &router);
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM services WHERE lower(name) = lower($1))",
        )
        .bind(&name)
        .fetch_one(&mut *tx)
        .await?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO services (name, kind, target, device_id) VALUES ($1, 'netwatch', $2, $3)
             RETURNING id",
        )
        .bind(if taken { longer } else { name })
        .bind(key)
        .bind(input.device_id)
        .fetch_one(&mut *tx)
        .await?;
        publish(&mut *tx, &Event::Service { service_id: id }).await?;
        ids.push(id);
    }
    tx.commit().await?;
    tracing::info!(actor = %actor.id, device = %input.device_id, count = ids.len(), "Netwatch dipantau");
    Ok((StatusCode::CREATED, Json(Added { ids })))
}
