//! Dokumentasi alamat IP: jaringan, catatan pengguna, perangkat yang dipantau, dan alamat yang terlihat aktif.

use std::net::Ipv4Addr;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::{Admin, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, nullable};

#[derive(Serialize, sqlx::FromRow)]
pub struct Network {
    id: Uuid,
    cidr: String,
    name: String,
    notes: Option<String>,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewNetwork {
    cidr: String,
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: String,
    #[validate(length(max = 2000, message = "maksimal 2000 karakter"))]
    notes: Option<String>,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NetworkPatch {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(max = 2000, message = "maksimal 2000 karakter"))]
    notes: Option<Option<String>>,
}

/// Alamat yang terpakai. Yang tidak tercantum berarti kosong.
#[derive(Serialize, sqlx::FromRow)]
pub struct Address {
    address: String,
    /// `monitored` lebih dulu dari `recorded`, lalu `unrecorded` (hanya terlihat aktif).
    state: String,
    /// Catatan pengguna; juga bisa ada untuk perangkat yang dipantau.
    record_id: Option<Uuid>,
    device_id: Option<Uuid>,
    device_enabled: Option<bool>,
    name: Option<String>,
    kind: Option<String>,
    pop_id: Option<Uuid>,
    pop_name: Option<String>,
    notes: Option<String>,
    mac: Option<String>,
    /// Terakhir terlihat di tabel ARP, paling lama 7 hari lalu.
    #[serde(with = "time::serde::rfc3339::option")]
    seen_at: Option<OffsetDateTime>,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewAddress {
    address: String,
    /// Kosong hanya untuk perangkat yang dipantau: namanya mengikuti menu Perangkat.
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: Option<String>,
    #[validate(length(min = 1, max = 64, message = "harus 1 sampai 64 karakter"))]
    kind: Option<String>,
    pop_id: Option<Uuid>,
    #[validate(length(max = 2000, message = "maksimal 2000 karakter"))]
    notes: Option<String>,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct AddressPatch {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(min = 1, max = 64, message = "harus 1 sampai 64 karakter"))]
    kind: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pop_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(length(max = 2000, message = "maksimal 2000 karakter"))]
    notes: Option<Option<String>>,
}

macro_rules! select_network {
    ($tail:literal) => {
        concat!(
            "SELECT id, cidr::text AS cidr, name, notes FROM ip_networks ",
            $tail
        )
    };
}

/// Alamat milik tiap perangkat yang dipantau: yang dipakai NMS, dan yang dilaporkan perangkatnya sendiri.
macro_rules! owners {
    ($filter:literal) => {
        concat!(
            "SELECT x.address, (array_agg(x.id ORDER BY lower(x.name), x.id))[1] AS device_id,
                    string_agg(x.name, ', ' ORDER BY lower(x.name), x.id) AS name
             FROM (SELECT id, name, CASE WHEN pg_input_is_valid(hostname_or_ip, 'inet')
                                         THEN hostname_or_ip::inet END AS address
                   FROM devices
                   UNION
                   SELECT d.id, d.name, a.address
                   FROM device_addresses a JOIN devices d ON d.id = a.device_id) x
             WHERE x.address ",
            $filter,
            " GROUP BY x.address"
        )
    };
}

pub async fn networks(_: Operator, State(state): State<AppState>) -> ApiResult<Json<Vec<Network>>> {
    let networks = sqlx::query_as(select_network!("ORDER BY cidr"))
        .fetch_all(&state.db)
        .await?;
    Ok(Json(networks))
}

async fn find_network(db: &PgPool, id: Uuid) -> ApiResult<Network> {
    sqlx::query_as(select_network!("WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

pub async fn create_network(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewNetwork>,
) -> ApiResult<(StatusCode, Json<Network>)> {
    let cidr: Ipv4Net = input
        .cidr
        .trim()
        .parse()
        .map_err(|_| ApiError::field("cidr", "harus seperti 192.168.10.0/24"))?;
    if !(24..=30).contains(&cidr.prefix_len()) {
        return Err(ApiError::field(
            "cidr",
            "harus /24 sampai /30; jaringan yang lebih besar dicatat per /24",
        ));
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO ip_networks (id, cidr, name, notes) VALUES ($1, $2::cidr, $3, $4)")
        .bind(id)
        // `192.168.10.1/24` dicatat sebagai jaringannya.
        .bind(cidr.trunc().to_string())
        .bind(input.name)
        .bind(input.notes)
        .execute(&state.db)
        .await?;
    tracing::info!(actor = %actor.id, network = %id, "jaringan IP dibuat");
    let network = find_network(&state.db, id).await?;
    Ok((StatusCode::CREATED, Json(network)))
}

pub async fn update_network(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<NetworkPatch>,
) -> ApiResult<Json<Network>> {
    sqlx::query(
        "UPDATE ip_networks SET name = coalesce($2, name),
                                notes = CASE WHEN $3 THEN $4 ELSE notes END
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.name)
    .bind(input.notes.is_some())
    .bind(input.notes.flatten())
    .execute(&state.db)
    .await?;
    let network = find_network(&state.db, id).await?;
    tracing::info!(actor = %actor.id, network = %id, "jaringan IP diubah");
    Ok(Json(network))
}

pub async fn delete_network(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let deleted = sqlx::query("DELETE FROM ip_networks WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(actor = %actor.id, network = %id, "jaringan IP dihapus");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list(
    _: Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<Vec<Address>>> {
    const ADDRESSES: &str = concat!(
        "SELECT host(coalesce(o.address, r.address, s.address)) AS address,
                CASE WHEN o.device_id IS NOT NULL THEN 'monitored'
                     WHEN r.id IS NOT NULL THEN 'recorded' ELSE 'unrecorded' END AS state,
                r.id AS record_id, o.device_id, d.enabled AS device_enabled,
                coalesce(o.name, r.name) AS name,
                CASE WHEN o.device_id IS NULL THEN r.kind
                     ELSE nullif(concat_ws(' ', d.vendor, d.model), '') END AS kind,
                p.id AS pop_id, p.name AS pop_name, r.notes, upper(s.mac::text) AS mac, s.seen_at
         FROM (",
        owners!("<<= $1::cidr"),
        ") o
         FULL JOIN (SELECT * FROM ip_addresses WHERE network_id = $2) r ON r.address = o.address
         FULL JOIN (SELECT DISTINCT ON (address) address, mac, seen_at FROM ip_sightings
                    WHERE address <<= $1::cidr AND seen_at > now() - interval '7 days'
                    ORDER BY address, seen_at DESC) s ON s.address = coalesce(o.address, r.address)
         LEFT JOIN devices d ON d.id = o.device_id
         LEFT JOIN pops p ON p.id = CASE WHEN o.device_id IS NULL THEN r.pop_id ELSE d.pop_id END
         ORDER BY coalesce(o.address, r.address, s.address)"
    );
    let network = find_network(&state.db, id).await?;
    let addresses = sqlx::query_as(ADDRESSES)
        .bind(network.cidr)
        .bind(id)
        .fetch_all(&state.db)
        .await?;
    Ok(Json(addresses))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Record {
    id: Uuid,
    address: String,
    name: String,
    kind: Option<String>,
    pop_id: Option<Uuid>,
    notes: Option<String>,
}

async fn find_record(db: &PgPool, id: Uuid) -> ApiResult<Record> {
    sqlx::query_as(
        "SELECT id, host(address) AS address, name, kind, pop_id, notes
         FROM ip_addresses WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewAddress>,
) -> ApiResult<(StatusCode, Json<Record>)> {
    let wrong = |message: &str| ApiError::field("address", message);
    let address: Ipv4Addr = input
        .address
        .trim()
        .parse()
        .map_err(|_| wrong("harus seperti 192.168.10.5"))?;
    let text = address.to_string();
    let network: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, cidr::text FROM ip_networks WHERE cidr >> $1::inet")
            .bind(&text)
            .fetch_optional(&state.db)
            .await?;
    let Some((network_id, cidr)) = network else {
        return Err(wrong("belum ada jaringan yang memuat alamat ini"));
    };
    let net: Ipv4Net = cidr.parse().map_err(ApiError::internal)?;
    if address == net.network() || address == net.broadcast() {
        return Err(wrong("alamat jaringan dan broadcast tidak bisa dipakai"));
    }
    let taken: Option<String> =
        sqlx::query_scalar("SELECT name FROM ip_addresses WHERE address = $1::inet")
            .bind(&text)
            .fetch_optional(&state.db)
            .await?;
    if let Some(name) = taken {
        return Err(wrong(&format!("sudah dicatat untuk {name}")));
    }
    const OWNER: &str = concat!("SELECT o.name FROM (", owners!("= $1::inet"), ") o");
    let owner: Option<String> = sqlx::query_scalar(OWNER)
        .bind(&text)
        .fetch_optional(&state.db)
        .await?;
    let name = match (owner, input.name) {
        (Some(owner), None) if input.kind.is_none() && input.pop_id.is_none() => {
            owner.chars().take(128).collect()
        }
        (Some(owner), _) => {
            return Err(wrong(&format!("dipakai {owner}, yang dipantau NMS")));
        }
        (None, Some(name)) => name,
        (None, None) => return Err(ApiError::field("name", "wajib diisi")),
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ip_addresses (id, network_id, address, name, kind, pop_id, notes)
         VALUES ($1, $2, $3::inet, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(network_id)
    .bind(text)
    .bind(name)
    .bind(input.kind)
    .bind(input.pop_id)
    .bind(input.notes)
    .execute(&state.db)
    .await?;
    tracing::info!(actor = %actor.id, record = %id, "catatan IP dibuat");
    let record = find_record(&state.db, id).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

pub async fn update(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<AddressPatch>,
) -> ApiResult<Json<Record>> {
    sqlx::query(
        "UPDATE ip_addresses SET
             name = coalesce($2, name),
             kind = CASE WHEN $3 THEN $4 ELSE kind END,
             pop_id = CASE WHEN $5 THEN $6 ELSE pop_id END,
             notes = CASE WHEN $7 THEN $8 ELSE notes END
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.name)
    .bind(input.kind.is_some())
    .bind(input.kind.flatten())
    .bind(input.pop_id.is_some())
    .bind(input.pop_id.flatten())
    .bind(input.notes.is_some())
    .bind(input.notes.flatten())
    .execute(&state.db)
    .await?;
    let record = find_record(&state.db, id).await?;
    tracing::info!(actor = %actor.id, record = %id, "catatan IP diubah");
    Ok(Json(record))
}

pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let deleted = sqlx::query("DELETE FROM ip_addresses WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(actor = %actor.id, record = %id, "catatan IP dihapus");
    Ok(StatusCode::NO_CONTENT)
}
