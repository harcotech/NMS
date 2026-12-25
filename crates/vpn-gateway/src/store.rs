//! Bagian gateway yang memakai database.

use std::collections::{BTreeSet, HashMap};
use std::net::Ipv4Addr;

use ipnet::{IpNet, Ipv4Net};
use nms_shared::AppError;
use nms_shared::crypto::SecretCipher;
use nms_shared::events::{Event, publish};
use nms_shared::vpn::{self, Field};
use secrecy::SecretString;
use sqlx::PgPool;
use uuid::Uuid;

use crate::kernel::{Peer, Usage};

pub struct Server {
    pub private_key: SecretString,
    pub address: Ipv4Addr,
    pub tunnel: Ipv4Net,
}

pub async fn server(
    db: &PgPool,
    cipher: &SecretCipher,
    listen_port: u16,
) -> Result<Server, AppError> {
    vpn::ensure_server(db, cipher).await?;
    let (key, address, tunnel): (Vec<u8>, String, String) = sqlx::query_as(
        "UPDATE vpn_server SET listen_port = $1
         RETURNING private_key_enc, host(server_ip), tunnel_cidr::text",
    )
    .bind(i32::from(listen_port))
    .fetch_one(db)
    .await?;
    let bad = |_| AppError::Inconsistent("alamat server VPN");
    Ok(Server {
        private_key: Field::ServerKey.open(cipher, &key)?,
        address: address.parse().map_err(|_| bad(()))?,
        tunnel: tunnel.parse().map_err(|_| bad(()))?,
    })
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    public_key: String,
    preshared_key_enc: Vec<u8>,
    address: String,
    subnets: Vec<String>,
}

#[derive(Default)]
pub struct Wanted {
    pub peers: Vec<Peer>,
    /// Site atau jaringan yang tidak dipasang, beserta alasannya.
    pub skipped: Vec<String>,
}

/// Satu site yang bermasalah tidak menghalangi yang lain.
pub async fn peers(
    db: &PgPool,
    cipher: &SecretCipher,
    local: &[IpNet],
) -> Result<Wanted, AppError> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, public_key, preshared_key_enc, host(tunnel_ip) AS address,
                allowed_subnets::text[] AS subnets
         FROM vpn_peers WHERE enabled ORDER BY tunnel_ip",
    )
    .fetch_all(db)
    .await?;
    let mut wanted = Wanted::default();
    for row in rows {
        let Ok(preshared_key) = Field::Preshared(row.id).open(cipher, &row.preshared_key_enc)
        else {
            wanted
                .skipped
                .push(format!("{}: kunci tidak bisa dibuka", row.name));
            continue;
        };
        let address = row
            .address
            .parse()
            .map_err(|_| AppError::Inconsistent("alamat site VPN"))?;
        let mut subnets = Vec::new();
        for text in &row.subnets {
            let net: IpNet = text
                .parse()
                .map_err(|_| AppError::Inconsistent("jaringan site VPN"))?;
            if local.iter().any(|own| vpn::overlaps(own, &net)) {
                wanted
                    .skipped
                    .push(format!("{}: {net} dipakai jaringan internal NMS", row.name));
            } else {
                subnets.push(net);
            }
        }
        wanted.peers.push(Peer {
            name: row.name,
            public_key: row.public_key,
            preshared_key,
            address,
            subnets,
        });
    }
    Ok(wanted)
}

/// Simpan statistik. Site yang sudah tersambung pasti memegang kuncinya, jadi salinan di sini dihapus.
pub async fn save_usage(
    db: &PgPool,
    usage: &HashMap<String, Usage>,
) -> Result<BTreeSet<String>, AppError> {
    for (key, usage) in usage {
        sqlx::query(
            "UPDATE vpn_peers SET rx_bytes = $2, tx_bytes = $3,
                 last_handshake_at = CASE WHEN $4 > 0 THEN to_timestamp($4) ELSE last_handshake_at END,
                 client_private_key_enc = CASE WHEN $4 > 0 THEN NULL ELSE client_private_key_enc END
             WHERE public_key = $1 AND (rx_bytes, tx_bytes) IS DISTINCT FROM ($2, $3)",
        )
        .bind(key)
        .bind(usage.rx)
        .bind(usage.tx)
        .bind(usage.handshake as f64)
        .execute(db)
        .await?;
    }
    let connected: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM vpn_peers
         WHERE enabled AND last_handshake_at > now() - make_interval(secs => $1)",
    )
    .bind(vpn::CONNECTED_WITHIN_SECS as f64)
    .fetch_all(db)
    .await?;
    Ok(connected.into_iter().collect())
}

pub async fn beat(db: &PgPool, ok: bool, details: &serde_json::Value) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO system_heartbeats (component, status, details_json)
         VALUES ('vpn_gateway', $1, $2::jsonb)
         ON CONFLICT (component) DO UPDATE SET status = excluded.status,
             last_heartbeat_at = now(), details_json = excluded.details_json",
    )
    .bind(if ok { "ok" } else { "degraded" })
    .bind(details.to_string())
    .execute(db)
    .await?;
    Ok(())
}

pub async fn announce(db: &PgPool) -> Result<(), AppError> {
    publish(db, &Event::Vpn).await
}
