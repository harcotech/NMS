//! ONU pelanggan di OLT: keadaan terbarunya, dan alert bila banyak yang putus bersamaan di satu PON.
//! Satu modem yang dimatikan pelanggannya tidak dikabarkan.

use std::time::Duration;

use nms_shared::AppError;
use nms_shared::snmp::UP;
use nms_shared::snmp::onu::Onu;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::poll::Target;
use crate::rules::{self, Drops, Rules, Verdict};
use crate::store::{NewAlert, raise, resolve};

/// Sesudah OLT menyala ulang, ONU mendaftar lagi satu per satu. Selama itu yang belum kembali tidak dianggap putus.
const SETTLE_CS: u32 = 10 * 60 * 100;

#[derive(sqlx::FromRow)]
struct Pon {
    pon: String,
    interface_id: Option<Uuid>,
    total: i64,
    online: i64,
    fresh: i64,
    recent: i64,
    affected: i64,
    port_down: bool,
}

/// `onus` adalah semua ONU yang dicantumkan perangkat. Yang tidak lagi dicantumkan dianggap offline: sebagian OLT
/// menghapus ONU yang putus dari tabelnya. Mengembalikan apakah ada alert yang berubah.
pub async fn save(
    tx: &mut PgConnection,
    target: &Target,
    rules: &Rules,
    onus: &[Onu],
    uptime_cs: Option<u32>,
    now: OffsetDateTime,
) -> Result<bool, AppError> {
    sqlx::query(
        "INSERT INTO onus (device_id, pon, number, interface_id, is_online, was_online, seen_at)
         SELECT DISTINCT ON (t.pon, t.number) $1, t.pon, t.number, i.id, t.online, t.online, $2
         FROM unnest($3::text[], $4::int[], $5::bool[], $6::int[]) AS t (pon, number, online, port)
         LEFT JOIN interfaces i ON i.device_id = $1 AND i.if_index = t.port
         ORDER BY t.pon, t.number, t.online DESC
         ON CONFLICT (device_id, pon, number) DO UPDATE SET
             interface_id = excluded.interface_id, is_online = excluded.is_online,
             seen_at = excluded.seen_at,
             changed_at = CASE WHEN onus.is_online <> excluded.is_online
                               THEN excluded.seen_at ELSE onus.changed_at END",
    )
    .bind(target.id)
    .bind(now)
    .bind(onus.iter().map(|o| o.pon.as_str()).collect::<Vec<_>>())
    .bind(onus.iter().map(|o| o.number).collect::<Vec<_>>())
    .bind(onus.iter().map(|o| o.online).collect::<Vec<_>>())
    .bind(onus.iter().map(|o| o.port).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE onus SET is_online = false, changed_at = $2
         WHERE device_id = $1 AND is_online AND seen_at <> $2",
    )
    .bind(target.id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    if uptime_cs.is_some_and(|uptime| uptime < SETTLE_CS) {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE onus SET was_online = is_online, dropped_at = CASE WHEN NOT is_online THEN $2 END
         WHERE device_id = $1 AND was_online <> is_online",
    )
    .bind(target.id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let window = rules::onu_window(target.interval());
    let watched = rules.get(target.id, rules::INTERFACE_DOWN).is_some();
    let pons = pons(tx, target.id, now, window, watched).await?;
    let rule = rules.get(target.id, rules::ONU_DROP);
    let mut changed = false;
    let mut raised = Vec::new();
    for pon in pons {
        let key = format!("onu:{}:{}", target.id, pon.pon);
        let drops = Drops {
            fresh: pon.fresh,
            recent: pon.recent,
            affected: pon.affected,
            online: pon.online,
        };
        match (
            rules::onu_drop(&drops, rule.and_then(|r| r.threshold)),
            rule,
        ) {
            (Verdict::Clear, _) => changed |= resolve(tx, &key).await?,
            // Port PON-nya sendiri putus: itu sudah dikabarkan lewat alert port.
            (Verdict::Raise, Some(rule)) if !pon.port_down => raised.push(NewAlert {
                interface_id: pon.interface_id,
                rule: rules::ONU_DROP,
                severity: rule.severity.clone(),
                message: format!(
                    "{} {}: {} ONU putus bersamaan, {} dari {} masih online",
                    target.name, pon.pon, pon.recent, pon.online, pon.total
                ),
                key,
            }),
            _ => {}
        }
    }
    Ok(raise(tx, target.id, raised).await? || changed)
}

/// `affected`: ONU yang putus di sekitar waktu alert yang masih terbuka, dan belum kembali.
async fn pons(
    tx: &mut PgConnection,
    device: Uuid,
    now: OffsetDateTime,
    window: Duration,
    watched: bool,
) -> Result<Vec<Pon>, sqlx::Error> {
    sqlx::query_as(
        "SELECT p.*, coalesce($4 AND i.is_monitored AND i.admin_status = $5
                              AND i.oper_status <> $5, false) AS port_down
         FROM (SELECT o.pon, (array_agg(o.interface_id ORDER BY o.seen_at DESC))[1] AS interface_id,
                      count(*) AS total, count(*) FILTER (WHERE o.is_online) AS online,
                      count(*) FILTER (WHERE o.dropped_at = $2) AS fresh,
                      count(*) FILTER (WHERE o.dropped_at > $2 - $3) AS recent,
                      count(*) FILTER (WHERE o.dropped_at BETWEEN a.triggered_at - $3
                                                              AND a.triggered_at + $3) AS affected
               FROM onus o
               LEFT JOIN alerts a ON a.dedup_key = 'onu:' || o.device_id || ':' || o.pon
                                 AND a.status <> 'resolved'
               WHERE o.device_id = $1 GROUP BY o.pon) p
         LEFT JOIN interfaces i ON i.id = p.interface_id
         ORDER BY p.pon",
    )
    .bind(device)
    .bind(now)
    .bind(window)
    .bind(watched)
    .bind(UP)
    .fetch_all(tx)
    .await
}
