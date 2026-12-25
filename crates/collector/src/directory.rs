//! Perangkat terdaftar menurut alamat IP, dimuat ulang berkala dari database.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

use ipnet::IpNet;
use nms_shared::AppError;
use nms_shared::credentials;
use nms_shared::crypto::SecretCipher;
use nms_shared::snmp::trap::{Sender, Senders};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;

const DNS_TIMEOUT: Duration = Duration::from_secs(2);

/// Bila isinya sama dengan pemuatan sebelumnya, kredensial tidak perlu dibuka lagi.
#[derive(Clone, PartialEq, sqlx::FromRow)]
pub struct Row {
    id: Uuid,
    hostname_or_ip: String,
    enabled: bool,
    credentials_updated_at: Option<OffsetDateTime>,
}

#[derive(Default)]
pub struct Directory {
    addresses: HashMap<IpAddr, Vec<Uuid>>,
    enabled: HashMap<Uuid, bool>,
}

impl Directory {
    /// `None` bila tidak terdaftar, atau bila beberapa perangkat berbagi alamat itu.
    pub fn device(&self, ip: IpAddr) -> Option<Uuid> {
        match self.addresses.get(&ip)?.as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    }

    pub fn is_enabled(&self, device: Uuid) -> bool {
        self.enabled.get(&device).copied().unwrap_or(false)
    }

    pub fn contains(&self, device: &Uuid) -> bool {
        self.enabled.contains_key(device)
    }
}

pub async fn rows(db: &PgPool) -> Result<Vec<Row>, AppError> {
    sqlx::query_as(
        "SELECT d.id, d.hostname_or_ip, d.enabled, c.updated_at AS credentials_updated_at
         FROM devices d LEFT JOIN device_snmp_credentials c ON c.device_id = d.id
         ORDER BY d.id",
    )
    .fetch_all(db)
    .await
    .map_err(Into::into)
}

/// Satu perangkat yang bermasalah tidak menghalangi yang lain.
pub async fn build(
    db: &PgPool,
    cipher: &SecretCipher,
    allowed: &[IpNet],
    rows: &[Row],
) -> (Directory, Senders) {
    let mut directory = Directory::default();
    let mut senders = Senders::new();
    for row in rows {
        directory.enabled.insert(row.id, row.enabled);
        let ips = resolve(&row.hostname_or_ip).await;
        if ips.is_empty() {
            tracing::warn!(device = %row.id, "nama host tidak bisa diterjemahkan; kirimannya tidak dikenali");
        }
        let ips: Vec<IpAddr> = ips
            .into_iter()
            .filter(|ip| allowed.iter().any(|net| net.contains(ip)))
            .collect();
        if ips.is_empty() {
            continue;
        }
        let credentials = if row.credentials_updated_at.is_some() {
            credentials::load(db, cipher, row.id)
                .await
                .inspect_err(|error| {
                    tracing::error!(device = %row.id, %error, "kredensial tidak terbaca; trap ditolak");
                })
                .ok()
        } else {
            None
        };
        for ip in ips {
            directory.addresses.entry(ip).or_default().push(row.id);
            if let Some(credentials) = &credentials {
                senders.entry(ip).or_default().push(Sender {
                    device_id: row.id,
                    credentials: credentials.clone(),
                });
            }
        }
    }
    (directory, senders)
}

async fn resolve(host: &str) -> Vec<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![ip.to_canonical()];
    }
    let mut ips: Vec<IpAddr> = match timeout(DNS_TIMEOUT, tokio::net::lookup_host((host, 0))).await
    {
        Ok(Ok(found)) => found.map(|a| a.ip().to_canonical()).collect(),
        _ => Vec::new(),
    };
    ips.sort_unstable();
    ips.dedup();
    ips
}
