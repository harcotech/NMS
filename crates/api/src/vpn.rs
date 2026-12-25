//! VPN ke jaringan site. Kunci privat server tidak pernah dikembalikan; kunci site hanya lewat export config.

use std::net::Ipv4Addr;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderName, StatusCode, header};
use ipnet::IpNet;
use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::vpn::{self, CONNECTED_WITHIN_SECS, Field, KeyPair, SiteConfig};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;
use validator::{Validate, ValidationError};

use crate::AppState;
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery};

#[derive(Serialize, sqlx::FromRow)]
pub struct Server {
    public_key: String,
    /// `null` sampai diisi; config site belum bisa dibuat tanpanya.
    endpoint_host: Option<String>,
    listen_port: i32,
    tunnel_cidr: String,
    server_ip: String,
    /// `null` bila vpn-gateway belum pernah berjalan.
    gateway_status: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    gateway_seen_at: Option<OffsetDateTime>,
    /// Site atau jaringan yang tidak bisa dipasang gateway.
    problems: Vec<String>,
}

async fn load_server(db: impl sqlx::PgExecutor<'_>) -> ApiResult<Server> {
    Ok(sqlx::query_as(
        "SELECT s.public_key, s.endpoint_host, s.listen_port, s.tunnel_cidr::text AS tunnel_cidr,
                host(s.server_ip) AS server_ip, h.last_heartbeat_at AS gateway_seen_at,
                CASE WHEN h.last_heartbeat_at > now() - interval '1 minute' THEN h.status
                     WHEN h.component IS NOT NULL THEN 'down' END AS gateway_status,
                ARRAY(SELECT jsonb_array_elements_text(
                          coalesce(h.details_json -> 'skipped', '[]'))) AS problems
         FROM vpn_server s LEFT JOIN system_heartbeats h ON h.component = 'vpn_gateway'",
    )
    .fetch_one(db)
    .await?)
}

pub async fn server(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Server>> {
    vpn::ensure_server(&state.db, &state.cipher).await?;
    load_server(&state.db).await.map(Json)
}

fn invalid(message: &'static str) -> ValidationError {
    ValidationError::new("format").with_message(message.into())
}

fn check_endpoint(raw: &str) -> Result<(), ValidationError> {
    if vpn::is_endpoint_host(raw) {
        Ok(())
    } else {
        Err(invalid(
            "harus alamat IP publik atau nama domain, tanpa http:// dan port",
        ))
    }
}

fn check_name(raw: &str) -> Result<(), ValidationError> {
    if vpn::is_site_name(raw) {
        Ok(())
    } else {
        Err(invalid(
            "harus 1 sampai 64 karakter: huruf, angka, spasi, titik, - dan _",
        ))
    }
}

fn check_key(raw: &str) -> Result<(), ValidationError> {
    if vpn::is_public_key(raw) {
        Ok(())
    } else {
        Err(invalid("bukan public key WireGuard"))
    }
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ServerPatch {
    #[validate(custom(function = check_endpoint))]
    endpoint_host: String,
}

pub async fn update_server(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<ServerPatch>,
) -> ApiResult<Json<Server>> {
    vpn::ensure_server(&state.db, &state.cipher).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE vpn_server SET endpoint_host = $1")
        .bind(input.endpoint_host)
        .execute(&mut *tx)
        .await?;
    publish(&mut *tx, &Event::Vpn).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, "alamat publik VPN diubah");
    load_server(&state.db).await.map(Json)
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Peer {
    id: Uuid,
    name: String,
    public_key: String,
    /// NMS masih menyimpan kunci privat site untuk export config.
    has_private_key: bool,
    tunnel_ip: String,
    allowed_subnets: Vec<String>,
    enabled: bool,
    connected: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    last_handshake_at: Option<OffsetDateTime>,
    /// Diterima dari site, sejak gateway terakhir menyala.
    rx_bytes: i64,
    tx_bytes: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    config_exported_at: Option<OffsetDateTime>,
    config_exported_by: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

macro_rules! select_peer {
    ($tail:literal) => {
        concat!(
            "SELECT p.id, p.name, p.public_key,
                    p.client_private_key_enc IS NOT NULL AS has_private_key,
                    host(p.tunnel_ip) AS tunnel_ip, p.allowed_subnets::text[] AS allowed_subnets,
                    p.enabled, p.last_handshake_at, p.rx_bytes, p.tx_bytes,
                    coalesce(p.enabled
                             AND p.last_handshake_at > now() - make_interval(secs => $1), false)
                        AS connected,
                    p.config_exported_at, u.username AS config_exported_by,
                    p.created_at, p.updated_at
             FROM vpn_peers p LEFT JOIN users u ON u.id = p.config_exported_by ",
            $tail
        )
    };
}

async fn find(db: impl sqlx::PgExecutor<'_>, id: Uuid) -> ApiResult<Peer> {
    sqlx::query_as(select_peer!("WHERE p.id = $2"))
        .bind(CONNECTED_WITHIN_SECS as f64)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

#[derive(Serialize)]
pub struct PeerList {
    items: Vec<Peer>,
    total: usize,
}

/// Paling banyak sebanyak alamat di terowongan, jadi tanpa halaman.
pub async fn list(_: Admin, State(state): State<AppState>) -> ApiResult<Json<PeerList>> {
    let items: Vec<Peer> = sqlx::query_as(select_peer!("ORDER BY lower(p.name)"))
        .bind(CONNECTED_WITHIN_SECS as f64)
        .fetch_all(&state.db)
        .await?;
    let total = items.len();
    Ok(Json(PeerList { items, total }))
}

/// Jaringan yang tidak boleh dipakai site `except`, beserta pemiliknya.
async fn taken(tx: &mut PgConnection, except: Option<Uuid>) -> ApiResult<Vec<(IpNet, String)>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT tunnel_cidr::text, 'terowongan VPN' FROM vpn_server
         UNION ALL
         SELECT unnest(allowed_subnets)::text, name FROM vpn_peers WHERE id IS DISTINCT FROM $1
         UNION ALL
         SELECT jsonb_array_elements_text(coalesce(details_json -> 'networks', '[]')),
                'jaringan internal NMS'
         FROM system_heartbeats WHERE component = 'vpn_gateway'",
    )
    .bind(except)
    .fetch_all(tx)
    .await?;
    rows.into_iter()
        .map(|(net, owner)| Ok((net.parse().map_err(ApiError::internal)?, owner)))
        .collect()
}

fn check_subnets(raw: &[String], taken: &[(IpNet, String)]) -> ApiResult<Vec<String>> {
    vpn::parse_subnets(raw, taken)
        .map(|nets| nets.iter().map(ToString::to_string).collect())
        .map_err(|message| ApiError::field("allowed_subnets", &message))
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewPeer {
    #[validate(custom(function = check_name))]
    name: String,
    #[validate(length(max = 32, message = "maksimal 32 jaringan"))]
    allowed_subnets: Vec<String>,
    /// Diisi bila site membuat kuncinya sendiri; NMS lalu tidak pernah memegang kunci privatnya.
    #[validate(custom(function = check_key))]
    public_key: Option<String>,
    #[serde(default = "enabled")]
    enabled: bool,
}

fn enabled() -> bool {
    true
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewPeer>,
) -> ApiResult<(StatusCode, Json<Peer>)> {
    vpn::ensure_server(&state.db, &state.cipher).await?;
    let id = Uuid::new_v4();
    let mut tx = state.db.begin().await?;
    vpn::lock(&mut tx).await?;
    let subnets = check_subnets(&input.allowed_subnets, &taken(&mut tx, None).await?)?;
    let server = load_server(&mut *tx).await?;
    let used: Vec<String> = sqlx::query_scalar("SELECT host(tunnel_ip) FROM vpn_peers")
        .fetch_all(&mut *tx)
        .await?;
    let used = used
        .iter()
        .map(|ip| ip.parse().map_err(ApiError::internal))
        .collect::<ApiResult<Vec<Ipv4Addr>>>()?;
    let address = vpn::next_address(
        server.tunnel_cidr.parse().map_err(ApiError::internal)?,
        server.server_ip.parse().map_err(ApiError::internal)?,
        &used,
    )
    .ok_or(ApiError::Conflict("alamat di terowongan VPN sudah habis"))?;
    let (public, private) = match input.public_key {
        Some(key) => (key, None),
        None => {
            let KeyPair { public, private } = vpn::generate_keys();
            (public, Some(private))
        }
    };
    sqlx::query(
        "INSERT INTO vpn_peers (id, name, public_key, client_private_key_enc, preshared_key_enc,
                                tunnel_ip, allowed_subnets, enabled)
         VALUES ($1, $2, $3, $4, $5, $6::inet, $7::text[]::cidr[], $8)",
    )
    .bind(id)
    .bind(input.name)
    .bind(public)
    .bind(seal_client(&state, id, private.as_ref())?)
    .bind(
        Field::Preshared(id)
            .seal(&state.cipher, &vpn::generate_preshared())
            .map_err(AppError::from)?,
    )
    .bind(address.to_string())
    .bind(subnets)
    .bind(input.enabled)
    .execute(&mut *tx)
    .await?;
    let peer = find(&mut *tx, id).await?;
    publish(&mut *tx, &Event::Vpn).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, peer = %id, "site VPN dibuat");
    Ok((StatusCode::CREATED, Json(peer)))
}

fn seal_client(
    state: &AppState,
    id: Uuid,
    key: Option<&SecretString>,
) -> Result<Option<Vec<u8>>, AppError> {
    key.map(|key| Field::ClientKey(id).seal(&state.cipher, key))
        .transpose()
        .map_err(AppError::from)
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct PeerPatch {
    #[validate(custom(function = check_name))]
    name: Option<String>,
    #[validate(length(max = 32, message = "maksimal 32 jaringan"))]
    allowed_subnets: Option<Vec<String>>,
    enabled: Option<bool>,
    #[validate(custom(function = check_key))]
    public_key: Option<String>,
    /// Ganti semua kunci site ini, misalnya saat routernya diganti. Sambungan lama putus.
    #[serde(default)]
    regenerate_keys: bool,
}

pub async fn update(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<PeerPatch>,
) -> ApiResult<Json<Peer>> {
    if input.regenerate_keys && input.public_key.is_some() {
        return Err(ApiError::field(
            "public_key",
            "tidak bisa diisi bersama regenerate_keys",
        ));
    }
    let mut tx = state.db.begin().await?;
    vpn::lock(&mut tx).await?;
    find(&mut *tx, id).await?;
    let subnets = match &input.allowed_subnets {
        Some(raw) => Some(check_subnets(raw, &taken(&mut tx, Some(id)).await?)?),
        None => None,
    };
    sqlx::query(
        "UPDATE vpn_peers SET
             name = coalesce($2, name),
             allowed_subnets = coalesce($3::text[]::cidr[], allowed_subnets),
             enabled = coalesce($4, enabled)
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.name)
    .bind(subnets)
    .bind(input.enabled)
    .execute(&mut *tx)
    .await?;
    let keys = if input.regenerate_keys {
        let KeyPair { public, private } = vpn::generate_keys();
        Some((public, Some(private)))
    } else {
        input.public_key.map(|public| (public, None))
    };
    if let Some((public, private)) = keys {
        // Kunci yang sama dikirim ulang tidak mengubah apa pun.
        let changed = sqlx::query(
            "UPDATE vpn_peers SET public_key = $2, client_private_key_enc = $3,
                 preshared_key_enc = coalesce($4, preshared_key_enc), last_handshake_at = NULL,
                 rx_bytes = 0, tx_bytes = 0, config_exported_at = NULL, config_exported_by = NULL
             WHERE id = $1 AND public_key <> $2",
        )
        .bind(id)
        .bind(public)
        .bind(seal_client(&state, id, private.as_ref())?)
        .bind(if input.regenerate_keys {
            let key = vpn::generate_preshared();
            Some(
                Field::Preshared(id)
                    .seal(&state.cipher, &key)
                    .map_err(AppError::from)?,
            )
        } else {
            None
        })
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() > 0 {
            tracing::warn!(actor = %actor.id, peer = %id, "kunci site VPN diganti");
        }
    }
    let peer = find(&mut *tx, id).await?;
    publish(&mut *tx, &Event::Vpn).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, peer = %id, "site VPN diubah");
    Ok(Json(peer))
}

pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let deleted = sqlx::query("DELETE FROM vpn_peers WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    publish(&mut *tx, &Event::Vpn).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, peer = %id, "site VPN dihapus");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Wg,
    Mikrotik,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ConfigQuery {
    format: Format,
}

#[derive(Serialize)]
pub struct Config {
    format: Format,
    /// Selalu `true`: isinya memuat kunci.
    sensitive: bool,
    /// `false`: kunci privat harus diisi di sisi site.
    has_private_key: bool,
    content: String,
}

#[derive(sqlx::FromRow)]
struct Keys {
    client_private_key_enc: Option<Vec<u8>>,
    preshared_key_enc: Vec<u8>,
}

/// Setiap pengambilan dicatat di log dan di baris site-nya.
pub async fn config(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<ConfigQuery>,
) -> ApiResult<([(HeaderName, &'static str); 1], Json<Config>)> {
    let mut tx = state.db.begin().await?;
    let peer = find(&mut *tx, id).await?;
    let server = load_server(&mut *tx).await?;
    let endpoint_host = server
        .endpoint_host
        .as_deref()
        .ok_or(ApiError::Conflict("isi alamat publik server VPN dulu"))?;
    let keys: Keys = sqlx::query_as(
        "UPDATE vpn_peers SET config_exported_at = now(), config_exported_by = $2 WHERE id = $1
         RETURNING client_private_key_enc, preshared_key_enc",
    )
    .bind(id)
    .bind(actor.id)
    .fetch_one(&mut *tx)
    .await?;
    let private_key = keys
        .client_private_key_enc
        .map(|key| Field::ClientKey(id).open(&state.cipher, &key))
        .transpose()
        .map_err(AppError::from)?;
    let preshared_key = Field::Preshared(id)
        .open(&state.cipher, &keys.preshared_key_enc)
        .map_err(AppError::from)?;
    let subnets = peer
        .allowed_subnets
        .iter()
        .map(|net| net.parse().map_err(ApiError::internal))
        .collect::<ApiResult<Vec<IpNet>>>()?;
    let site = SiteConfig {
        name: &peer.name,
        private_key: private_key.as_ref(),
        preshared_key: &preshared_key,
        address: peer.tunnel_ip.parse().map_err(ApiError::internal)?,
        tunnel: server.tunnel_cidr.parse().map_err(ApiError::internal)?,
        subnets: &subnets,
        server_public_key: &server.public_key,
        server_ip: server.server_ip.parse().map_err(ApiError::internal)?,
        endpoint_host,
        endpoint_port: u16::try_from(server.listen_port).map_err(ApiError::internal)?,
    };
    let content = match query.format {
        Format::Wg => site.wireguard(),
        Format::Mikrotik => site.mikrotik(),
    }
    .map_err(ApiError::internal)?;
    tx.commit().await?;
    tracing::warn!(
        audit = true, actor = %actor.id, peer = %id, format = ?query.format,
        private_key = private_key.is_some(), "config VPN berisi kunci diambil"
    );
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Config {
            format: query.format,
            sensitive: true,
            has_private_key: private_key.is_some(),
            content: content.expose_secret().to_owned(),
        }),
    ))
}
