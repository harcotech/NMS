//! Simpan hasil polling dan perbarui alert dalam satu transaksi.

use std::collections::HashMap;
use std::time::Instant;

use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::snmp::InterfaceSample;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::poll::{DeviceState, Reading, Target};
use crate::rate::{self, Previous, Rates};
use crate::rules::{self, Rules, Verdict};

struct NewAlert {
    interface_id: Option<Uuid>,
    rule: &'static str,
    severity: String,
    message: String,
    key: String,
}

/// `reading` kosong berarti perangkat tidak menjawab.
pub async fn save(
    db: &PgPool,
    target: &Target,
    state: &mut DeviceState,
    reading: Option<Reading>,
    rules: &Rules,
) -> Result<(), AppError> {
    let now = OffsetDateTime::now_utc();
    let mut tx = db.begin().await?;
    // Perangkat bisa diubah, dimatikan, atau dihapus selama polling; hasilnya lalu tidak berlaku.
    let current: Option<(String, i32)> = sqlx::query_as(
        "SELECT d.status, d.consecutive_failures
         FROM devices d JOIN device_snmp_credentials c ON c.device_id = d.id
         WHERE d.id = $1 AND d.enabled AND d.hostname_or_ip = $2 AND d.snmp_port = $3
           AND c.updated_at = $4
         FOR UPDATE OF d",
    )
    .bind(target.id)
    .bind(&target.endpoint.hostname_or_ip)
    .bind(target.endpoint.snmp_port)
    .bind(target.endpoint.credentials_updated_at)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((old_status, failures)) = current else {
        tracing::debug!(device = %target.id, "perangkat berubah selama polling; hasil dibuang");
        return Ok(());
    };
    let limit = rules.failures_before_down(target.id);
    let (status, failures) = rules::availability(&old_status, failures, reading.is_some(), limit);

    let system = reading
        .as_ref()
        .map(|r| r.system.clone())
        .unwrap_or_default();
    let uptime = system.uptime_cs.map(i64::from);
    sqlx::query(
        "UPDATE devices SET status = $2, consecutive_failures = $3, last_polled_at = $4,
             last_seen_at = CASE WHEN $5 THEN $4 ELSE last_seen_at END,
             sys_descr = CASE WHEN $5 THEN $6 ELSE sys_descr END,
             sys_object_id = CASE WHEN $5 THEN $7 ELSE sys_object_id END,
             sys_uptime_cs = CASE WHEN $5 THEN $8 ELSE sys_uptime_cs END,
             sys_name = CASE WHEN $5 THEN $9 ELSE sys_name END,
             sys_location = CASE WHEN $5 THEN $10 ELSE sys_location END,
             sys_contact = CASE WHEN $5 THEN $11 ELSE sys_contact END
         WHERE id = $1",
    )
    .bind(target.id)
    .bind(status)
    .bind(failures)
    .bind(now)
    .bind(reading.is_some())
    .bind(system.descr)
    .bind(system.object_id)
    .bind(uptime)
    .bind(system.name)
    .bind(system.location)
    .bind(system.contact)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO device_metrics (device_id, collected_at, is_reachable, rtt_ms, sys_uptime_cs)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(target.id)
    .bind(now)
    .bind(reading.is_some())
    .bind(reading.as_ref().map(|r| r.rtt.as_secs_f32() * 1000.0))
    .bind(uptime)
    .execute(&mut *tx)
    .await?;

    let mut alerts_changed = device_alert(&mut tx, target, rules, &old_status, status).await?;
    let mut previous = None;
    if let Some(Reading {
        at,
        system,
        interfaces: Some(samples),
        ..
    }) = reading
    {
        let old = state.previous.as_ref();
        let reboot = rate::rebooted(old.and_then(|p| p.uptime_cs), system.uptime_cs);
        let old = old.filter(|_| !reboot);
        alerts_changed |= interfaces(&mut tx, target, rules, old, &samples, at, now).await?;
        previous = Some(Previous {
            at,
            uptime_cs: system.uptime_cs,
            interfaces: samples.into_iter().map(|s| (s.index, s)).collect(),
        });
    }

    let device_id = target.id;
    publish(&mut *tx, &Event::Metrics { device_id }).await?;
    if status != old_status {
        tracing::info!(device = %device_id, from = %old_status, to = status, "status berubah");
        let status = status.to_owned();
        publish(&mut *tx, &Event::DeviceStatus { device_id, status }).await?;
    }
    if alerts_changed {
        publish(&mut *tx, &Event::Alerts { device_id }).await?;
    }
    tx.commit().await?;
    // Setelah gagal, pembacaan lama tetap dipakai: laju rata-rata selama jeda masih benar.
    if previous.is_some() {
        state.previous = previous;
    }
    Ok(())
}

async fn device_alert(
    tx: &mut PgConnection,
    target: &Target,
    rules: &Rules,
    old: &str,
    new: &str,
) -> Result<bool, AppError> {
    let key = format!("device:{}:down", target.id);
    let rule = rules.get(target.id, rules::DEVICE_DOWN);
    if new == "up" || rule.is_none() {
        let resolved = sqlx::query(
            "UPDATE alerts SET status = 'resolved', resolved_at = now()
             WHERE dedup_key = $1 AND status <> 'resolved'",
        )
        .bind(key)
        .execute(tx)
        .await?;
        return Ok(resolved.rows_affected() > 0);
    }
    match rule {
        Some(rule) if new == "down" && old != "down" => {
            let alert = NewAlert {
                interface_id: None,
                rule: rules::DEVICE_DOWN,
                severity: rule.severity.clone(),
                message: format!("{} tidak menjawab SNMP", target.name),
                key,
            };
            raise(tx, target.id, vec![alert]).await
        }
        _ => Ok(false),
    }
}

/// Alert yang kondisinya masih berlangsung tidak dibuat dua kali (indeks unik `dedup_key`).
async fn raise(
    tx: &mut PgConnection,
    device: Uuid,
    alerts: Vec<NewAlert>,
) -> Result<bool, AppError> {
    let mut created = 0;
    for alert in alerts {
        created += sqlx::query(
            "INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (dedup_key) WHERE status <> 'resolved' DO NOTHING",
        )
        .bind(device)
        .bind(alert.interface_id)
        .bind(alert.rule)
        .bind(alert.severity)
        .bind(alert.message)
        .bind(alert.key)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    Ok(created > 0)
}

async fn interfaces(
    tx: &mut PgConnection,
    target: &Target,
    rules: &Rules,
    previous: Option<&Previous>,
    samples: &[InterfaceSample],
    at: Instant,
    now: OffsetDateTime,
) -> Result<bool, AppError> {
    let old_status: HashMap<i32, Option<i16>> =
        sqlx::query_as("SELECT if_index, oper_status FROM interfaces WHERE device_id = $1")
            .bind(target.id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    let ids = upsert(tx, target.id, samples, now).await?;

    let mut metrics = Metrics::default();
    let mut raised = Vec::new();
    let mut keep = Vec::new();
    for sample in samples {
        let Some((id, true)) = ids.get(&sample.index).copied() else {
            continue;
        };
        let rates = previous
            .and_then(|p| {
                let seconds = at.saturating_duration_since(p.at).as_secs_f64();
                Some(rate::rates(
                    p.interfaces.get(&sample.index)?,
                    sample,
                    seconds,
                ))
            })
            .unwrap_or_default();
        metrics.push(id, sample, rates);
        let before = old_status.get(&sample.index).copied().flatten();
        for (verdict, alert) in evaluate(target, rules, id, sample, before, rates) {
            match verdict {
                Verdict::Clear => {}
                Verdict::Keep => keep.push(alert.key),
                Verdict::Raise => {
                    keep.push(alert.key.clone());
                    raised.push(alert);
                }
            }
        }
    }
    metrics.insert(tx, now).await?;
    // Termasuk interface yang hilang dari perangkat atau tidak lagi dipantau.
    let resolved = sqlx::query(
        "UPDATE alerts SET status = 'resolved', resolved_at = now()
         WHERE device_id = $1 AND dedup_key LIKE 'iface:%' AND status <> 'resolved'
           AND NOT (dedup_key = ANY($2))",
    )
    .bind(target.id)
    .bind(keep)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    Ok(raise(tx, target.id, raised).await? || resolved > 0)
}

/// Semua aturan interface yang aktif beserta putusannya.
fn evaluate(
    target: &Target,
    rules: &Rules,
    id: Uuid,
    sample: &InterfaceSample,
    before: Option<i16>,
    rates: Rates,
) -> Vec<(Verdict, NewAlert)> {
    let label = sample
        .name
        .as_ref()
        .or(sample.descr.as_ref())
        .cloned()
        .unwrap_or_else(|| format!("#{}", sample.index));
    let place = format!("{} {label}", target.name);
    let mut found = Vec::new();
    let mut check =
        |rule: &'static str, suffix: &str, judge: &dyn Fn(Option<f64>) -> (Verdict, String)| {
            if let Some(active) = rules.get(target.id, rule) {
                let (verdict, message) = judge(active.threshold);
                found.push((
                    verdict,
                    NewAlert {
                        interface_id: Some(id),
                        rule,
                        severity: active.severity.clone(),
                        message,
                        key: format!("iface:{id}:{suffix}"),
                    },
                ));
            }
        };
    check(rules::INTERFACE_DOWN, "link_down", &|_| {
        let verdict = rules::link(before, sample.admin_status, sample.oper_status);
        (verdict, format!("{place} down"))
    });
    let busiest = rates.rx_bps.max(rates.tx_bps);
    let percent = busiest
        .zip(sample.speed_bps.filter(|s| *s > 0))
        .map(|(bps, speed)| bps as f64 * 100.0 / speed as f64);
    check(rules::HIGH_UTILIZATION, "utilization", &|threshold| {
        let message = format!("{place} terpakai {:.0}%", percent.unwrap_or_default());
        (rules::level(percent, threshold), message)
    });
    let errors = rates.errors_per_minute;
    check(rules::INTERFACE_ERRORS, "errors", &|threshold| {
        let count = errors.unwrap_or_default();
        let message = format!("{place}: {count:.0} error dan discard per menit");
        (rules::level(errors, threshold), message)
    });
    found
}

/// Kembalikan ifIndex -> (id, is_monitored).
async fn upsert(
    tx: &mut PgConnection,
    device: Uuid,
    samples: &[InterfaceSample],
    now: OffsetDateTime,
) -> Result<HashMap<i32, (Uuid, bool)>, AppError> {
    let mac = |s: &InterfaceSample| s.mac.map(|m| m.map(|b| format!("{b:02x}")).join(":"));
    let rows: Vec<(i32, Uuid, bool)> = sqlx::query_as(
        "INSERT INTO interfaces (device_id, if_index, if_name, if_descr, if_alias, mac_address,
                                 speed_bps, admin_status, oper_status, last_seen_at)
         SELECT $1, i, name, descr, alias, mac::macaddr, speed, admin, oper, $2
         FROM unnest($3::int[], $4::text[], $5::text[], $6::text[], $7::text[], $8::bigint[],
                     $9::smallint[], $10::smallint[])
              AS t (i, name, descr, alias, mac, speed, admin, oper)
         ON CONFLICT (device_id, if_index) DO UPDATE SET
             if_name = excluded.if_name, if_descr = excluded.if_descr,
             if_alias = excluded.if_alias, mac_address = excluded.mac_address,
             speed_bps = excluded.speed_bps, admin_status = excluded.admin_status,
             oper_status = excluded.oper_status, last_seen_at = excluded.last_seen_at
         RETURNING if_index, id, is_monitored",
    )
    .bind(device)
    .bind(now)
    .bind(samples.iter().map(|s| s.index).collect::<Vec<_>>())
    .bind(samples.iter().map(|s| s.name.clone()).collect::<Vec<_>>())
    .bind(samples.iter().map(|s| s.descr.clone()).collect::<Vec<_>>())
    .bind(samples.iter().map(|s| s.alias.clone()).collect::<Vec<_>>())
    .bind(samples.iter().map(mac).collect::<Vec<_>>())
    .bind(samples.iter().map(|s| s.speed_bps).collect::<Vec<_>>())
    .bind(samples.iter().map(|s| s.admin_status).collect::<Vec<_>>())
    .bind(samples.iter().map(|s| s.oper_status).collect::<Vec<_>>())
    .fetch_all(tx)
    .await?;
    Ok(rows.into_iter().map(|(i, id, on)| (i, (id, on))).collect())
}

/// Kolom-kolom `interface_metrics` untuk satu INSERT.
#[derive(Default)]
struct Metrics {
    ids: Vec<Uuid>,
    /// Counter64 melebihi bigint, jadi dikirim sebagai teks lalu di-cast ke numeric.
    octets: [Vec<Option<String>>; 2],
    bps: [Vec<Option<i64>>; 2],
    errors: [Vec<Option<i64>>; 4],
    oper: Vec<Option<i16>>,
}

impl Metrics {
    fn push(&mut self, id: Uuid, sample: &InterfaceSample, rates: Rates) {
        self.ids.push(id);
        self.oper.push(sample.oper_status);
        for (column, counter) in self.octets.iter_mut().zip([sample.rx, sample.tx]) {
            column.push(counter.map(|c| c.value.to_string()));
        }
        for (column, bps) in self.bps.iter_mut().zip([rates.rx_bps, rates.tx_bps]) {
            column.push(bps);
        }
        let errors = [
            sample.rx_errors,
            sample.tx_errors,
            sample.rx_discards,
            sample.tx_discards,
        ];
        for (column, count) in self.errors.iter_mut().zip(errors) {
            column.push(count.map(i64::from));
        }
    }

    async fn insert(self, tx: &mut PgConnection, now: OffsetDateTime) -> Result<(), AppError> {
        let [rx_octets, tx_octets] = self.octets;
        let [rx_bps, tx_bps] = self.bps;
        let [rx_errors, tx_errors, rx_discards, tx_discards] = self.errors;
        sqlx::query(
            "INSERT INTO interface_metrics (interface_id, collected_at, rx_octets, tx_octets,
                 rx_bps, tx_bps, rx_errors, tx_errors, rx_discards, tx_discards, oper_status)
             SELECT id, $1, rxo::numeric, txo::numeric, rxb, txb, rxe, txe, rxd, txd, oper
             FROM unnest($2::uuid[], $3::text[], $4::text[], $5::bigint[], $6::bigint[],
                         $7::bigint[], $8::bigint[], $9::bigint[], $10::bigint[], $11::smallint[])
                  AS t (id, rxo, txo, rxb, txb, rxe, txe, rxd, txd, oper)",
        )
        .bind(now)
        .bind(self.ids)
        .bind(rx_octets)
        .bind(tx_octets)
        .bind(rx_bps)
        .bind(tx_bps)
        .bind(rx_errors)
        .bind(tx_errors)
        .bind(rx_discards)
        .bind(tx_discards)
        .bind(self.oper)
        .execute(tx)
        .await?;
        Ok(())
    }
}
