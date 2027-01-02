//! Alamat IP yang terlihat di jaringan yang didokumentasikan, untuk menu Alamat IP.

use ipnet::Ipv4Net;
use nms_shared::AppError;
use nms_shared::snmp::addresses::{Addresses, Mac};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// Kosong: belum ada yang didokumentasikan, jadi perangkat tidak perlu ditanya.
pub async fn networks(db: &PgPool) -> Result<Vec<Ipv4Net>, AppError> {
    let rows: Vec<String> = sqlx::query_scalar("SELECT cidr::text FROM ip_networks")
        .fetch_all(db)
        .await?;
    rows.iter()
        .map(|cidr| {
            cidr.parse()
                .map_err(|_| AppError::Inconsistent("jaringan di dokumentasi IP tidak terbaca"))
        })
        .collect()
}

fn mac(mac: &Mac) -> String {
    mac.map(|byte| format!("{byte:02x}")).join(":")
}

pub async fn save(
    tx: &mut PgConnection,
    device: Uuid,
    found: &Addresses,
    now: OffsetDateTime,
) -> Result<(), sqlx::Error> {
    let own: Vec<String> = found.own.iter().map(ToString::to_string).collect();
    sqlx::query(
        "DELETE FROM device_addresses WHERE device_id = $1 AND address <> ALL ($2::text[]::inet[])",
    )
    .bind(device)
    .bind(&own)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO device_addresses (device_id, address)
         SELECT $1, unnest($2::text[]::inet[]) ON CONFLICT DO NOTHING",
    )
    .bind(device)
    .bind(&own)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO ip_sightings (device_id, address, mac, seen_at)
         SELECT DISTINCT ON (t.address) $1, t.address, t.mac, $4
         FROM unnest($2::text[]::inet[], $3::text[]::macaddr[]) AS t (address, mac)
         ON CONFLICT (device_id, address) DO UPDATE SET mac = excluded.mac, seen_at = excluded.seen_at",
    )
    .bind(device)
    .bind(found.neighbours.iter().map(|(ip, _)| ip.to_string()).collect::<Vec<_>>())
    .bind(found.neighbours.iter().map(|(_, m)| mac(m)).collect::<Vec<_>>())
    .bind(now)
    .execute(&mut *tx)
    .await?;
    // API juga tidak lagi menampilkan yang lebih lama dari ini.
    sqlx::query(
        "DELETE FROM ip_sightings WHERE device_id = $1 AND seen_at < now() - interval '7 days'",
    )
    .bind(device)
    .execute(tx)
    .await?;
    Ok(())
}
