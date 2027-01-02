//! Simpan hasil polling dan perbarui alert dalam satu transaksi.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::snmp::health::Health;
use nms_shared::snmp::optics::Optics;
use nms_shared::snmp::{InterfaceSample, NOT_PRESENT};
use nms_shared::timezone::AppTimezone;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::poll::{DeviceState, Reading, Target};
use crate::rate::{self, Loss, Previous, Rates};
use crate::rules::{self, Rules, Verdict};
use crate::{addresses, onus, outbox};

pub(crate) struct NewAlert {
    pub interface_id: Option<Uuid>,
    pub rule: &'static str,
    pub severity: String,
    pub message: String,
    pub key: String,
}

/// Kunci perangkat dan kembalikan status serta jumlah kegagalannya. Kosong bila perangkat diubah, dimatikan,
/// atau dihapus selama dibaca; hasilnya lalu tidak berlaku.
async fn lock(
    tx: &mut PgConnection,
    target: &Target,
) -> Result<Option<(String, i32)>, sqlx::Error> {
    sqlx::query_as(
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
    .fetch_optional(tx)
    .await
}

/// `reading` kosong berarti perangkat tidak menjawab. Sampel dicatat pada `started`, awal polling, supaya jarak
/// antar-sampel mengikuti jadwal dan bukan lama perangkat menjawab.
pub async fn save(
    db: &PgPool,
    target: &Target,
    state: &mut DeviceState,
    reading: Option<Reading>,
    rules: &Rules,
    zone: &AppTimezone,
    started: OffsetDateTime,
) -> Result<(), AppError> {
    let now = OffsetDateTime::now_utc();
    let mut tx = db.begin().await?;
    let Some((old_status, failures)) = lock(&mut tx, target).await? else {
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
    let health = reading.as_ref().and_then(|r| r.health.clone());
    let (cpu, memory, celsius) = health.as_ref().map_or((None, None, None), |h| {
        let heat = h.temperature.as_ref().map(|t| t.celsius);
        (h.cpu_percent, h.memory_percent, heat)
    });
    sqlx::query(
        "UPDATE devices SET status = $2, consecutive_failures = $3, last_polled_at = $4,
             last_seen_at = CASE WHEN $5 THEN $4 ELSE last_seen_at END,
             sys_descr = CASE WHEN $5 THEN $6 ELSE sys_descr END,
             sys_object_id = CASE WHEN $5 THEN $7 ELSE sys_object_id END,
             sys_uptime_cs = CASE WHEN $5 THEN $8 ELSE sys_uptime_cs END,
             sys_name = CASE WHEN $5 THEN $9 ELSE sys_name END,
             sys_location = CASE WHEN $5 THEN $10 ELSE sys_location END,
             sys_contact = CASE WHEN $5 THEN $11 ELSE sys_contact END,
             cpu_percent = CASE WHEN $12 THEN $13 ELSE cpu_percent END,
             memory_percent = CASE WHEN $12 THEN $14 ELSE memory_percent END,
             temperature_c = CASE WHEN $12 THEN $15 ELSE temperature_c END,
             health_at = CASE WHEN $12 THEN $4 ELSE health_at END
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
    .bind(health.is_some())
    .bind(cpu)
    .bind(memory)
    .bind(celsius)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO device_metrics (device_id, collected_at, is_reachable, rtt_ms, sys_uptime_cs,
                                     cpu_percent, memory_percent, temperature_c)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(target.id)
    .bind(started)
    .bind(reading.is_some())
    .bind(reading.as_ref().map(|r| r.rtt.as_secs_f32() * 1000.0))
    .bind(uptime)
    .bind(cpu)
    .bind(memory)
    .bind(celsius)
    .execute(&mut *tx)
    .await?;

    let mut alerts_changed = device_alert(&mut tx, target, rules, &old_status, status).await?;
    if let Some(health) = &health {
        alerts_changed |= health_alerts(&mut tx, target, rules, health, started).await?;
    }
    if let Some(found) = reading.as_ref().and_then(|r| r.addresses.as_ref()) {
        addresses::save(&mut tx, target.id, found, started).await?;
    }
    let mut previous = None;
    if let Some(Reading {
        at,
        system,
        interfaces: Some(mut samples),
        status_at,
        optics,
        onus,
        ..
    }) = reading
    {
        let old = state.previous.as_ref();
        let reboot = rate::rebooted(old.and_then(|p| p.uptime_cs), system.uptime_cs);
        let old = old.filter(|_| !reboot);
        alerts_changed |= interfaces(
            &mut tx,
            target,
            rules,
            old,
            &mut samples,
            at,
            status_at,
            started,
        )
        .await?;
        // Sesudah port disimpan: status port PON-nya ikut dinilai.
        if let Some(onus) = onus {
            alerts_changed |=
                onus::save(&mut tx, target, rules, &onus, system.uptime_cs, started).await?;
        }
        if let Some(optics) = optics {
            alerts_changed |= save_optics(&mut tx, target, zone, &optics, started).await?;
        }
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

/// Alert CPU, RAM, dan suhu. Nilai yang tidak dilaporkan perangkat tidak mengubah alert yang ada.
async fn health_alerts(
    tx: &mut PgConnection,
    target: &Target,
    rules: &Rules,
    health: &Health,
    started: OffsetDateTime,
) -> Result<bool, AppError> {
    let name = &target.name;
    let interval = Duration::from_secs(target.poll_interval_sec.unsigned_abs().into());
    let window = rules::cpu_window(interval);
    let cpu = match health.cpu_percent {
        Some(_) => average_cpu(tx, target.id, started, interval, window).await?,
        None => None,
    };
    let memory = health.memory_percent.map(f64::from);
    let heat = health.temperature.as_ref();
    let celsius = heat.map(|h| f64::from(h.celsius));
    let sensor = heat
        .and_then(|h| h.sensor.as_ref())
        .map_or_else(String::new, |sensor| format!(" di {sensor}"));
    let minutes = window.as_secs() / 60;
    // Aturan, nama di kunci alert, nilai, awal pesan, keterangan nilainya, dan satuannya.
    let checks = [
        (
            rules::HIGH_CPU,
            "cpu",
            cpu,
            "CPU",
            format!(" rata-rata {minutes} menit"),
            "%",
        ),
        (
            rules::HIGH_MEMORY,
            "memory",
            memory,
            "RAM",
            String::new(),
            "%",
        ),
        (
            rules::HIGH_TEMPERATURE,
            "temperature",
            celsius,
            "Suhu",
            sensor,
            " °C",
        ),
    ];
    let mut raised = Vec::new();
    let mut changed = false;
    for (kind, short, value, label, detail, unit) in checks {
        let key = format!("device:{}:{short}", target.id);
        let rule = rules.get(target.id, kind);
        let limit = rule.and_then(|r| r.threshold);
        match (rules::level(value, limit), rule, value, limit) {
            (Verdict::Raise, Some(rule), Some(value), Some(limit)) => raised.push(NewAlert {
                interface_id: None,
                rule: kind,
                severity: rule.severity.clone(),
                message: format!(
                    "{label} {name} tinggi: {value:.0}{unit}{detail} (batas {limit}{unit})"
                ),
                key,
            }),
            (Verdict::Clear, ..) => changed |= resolve(tx, &key).await?,
            _ => {}
        }
    }
    Ok(raise(tx, target.id, raised).await? || changed)
}

/// `None` bila sampelnya belum mencakup seluruh rentang.
async fn average_cpu(
    tx: &mut PgConnection,
    device: Uuid,
    now: OffsetDateTime,
    interval: Duration,
    window: Duration,
) -> Result<Option<f64>, sqlx::Error> {
    let (average, oldest): (Option<f64>, Option<OffsetDateTime>) = sqlx::query_as(
        "SELECT avg(cpu_percent), min(collected_at) FROM device_metrics
         WHERE device_id = $1 AND collected_at > $2 AND collected_at <= $3
           AND cpu_percent IS NOT NULL",
    )
    .bind(device)
    .bind(now - window)
    .bind(now)
    .fetch_one(tx)
    .await?;
    let covered = oldest
        .and_then(|oldest| Duration::try_from(now - oldest).ok())
        .is_some_and(|age| rules::covers(window, interval, age));
    Ok(average.filter(|_| covered))
}

/// Alert yang kondisinya masih berlangsung tidak dibuat dua kali (indeks unik `dedup_key`).
pub(crate) async fn raise(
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

#[allow(clippy::too_many_arguments)]
async fn interfaces(
    tx: &mut PgConnection,
    target: &Target,
    rules: &Rules,
    previous: Option<&Previous>,
    samples: &mut [InterfaceSample],
    at: Instant,
    status_at: OffsetDateTime,
    started: OffsetDateTime,
) -> Result<bool, AppError> {
    // Tabel kosong bukan berarti semua interface hilang, jadi alert yang ada dibiarkan.
    if samples.is_empty() {
        return Ok(false);
    }
    type Known = (i32, Option<i16>, Option<i16>, Option<OffsetDateTime>);
    let known: Vec<Known> = sqlx::query_as(
        "SELECT if_index, admin_status, oper_status, status_read_at
         FROM interfaces WHERE device_id = $1",
    )
    .bind(target.id)
    .fetch_all(&mut *tx)
    .await?;
    let known: HashMap<i32, Known> = known.into_iter().map(|row| (row.0, row)).collect();
    // Verifikasi seketika bisa selesai selagi tabel ini masih dibaca; hasilnya lebih baru.
    let mut read_at = Vec::with_capacity(samples.len());
    for sample in samples.iter_mut() {
        match known.get(&sample.index) {
            Some((_, admin, oper, Some(verified))) if *verified > status_at => {
                (sample.admin_status, sample.oper_status) = (*admin, *oper);
                read_at.push(*verified);
            }
            _ => read_at.push(status_at),
        }
    }
    let samples = &*samples;
    let ids = upsert(tx, target.id, samples, &read_at, started).await?;
    // Port yang hilang dari perangkat, mis. modulnya dicabut, tidak boleh tetap tampak up.
    sqlx::query(
        "UPDATE interfaces SET oper_status = $4, status_read_at = $3, last_state_change_at = $3
         WHERE device_id = $1 AND NOT if_index = ANY($2) AND oper_status IS DISTINCT FROM $4
           AND coalesce(status_read_at <= $3, true)",
    )
    .bind(target.id)
    .bind(samples.iter().map(|s| s.index).collect::<Vec<_>>())
    .bind(status_at)
    .bind(NOT_PRESENT)
    .execute(&mut *tx)
    .await?;
    link_sessions(tx, target.id).await?;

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
        // Tidak dinilai berarti alert-nya, bila ada, diselesaikan di bawah.
        let replaced = || {
            samples.iter().any(|other| {
                other.index != sample.index
                    && other.oper_status != Some(NOT_PRESENT)
                    && port_name(other).is_some()
                    && port_name(other) == port_name(sample)
            })
        };
        if sample.oper_status == Some(NOT_PRESENT) && replaced() {
            continue;
        }
        let before = known.get(&sample.index).and_then(|k| k.2);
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
    metrics.insert(tx, started).await?;
    for (id, sample, before) in missing(tx, target.id, samples).await? {
        let judged = evaluate(target, rules, id, &sample, before, Rates::default());
        for (verdict, alert) in judged {
            if alert.rule == rules::INTERFACE_DOWN {
                keep.push(alert.key.clone());
                if verdict == Verdict::Raise {
                    raised.push(alert);
                }
            }
        }
    }
    // Termasuk interface yang sudah digantikan atau tidak lagi dipantau.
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

fn port_name(sample: &InterfaceSample) -> Option<&String> {
    sample.name.as_ref().or(sample.descr.as_ref())
}

/// Interface terpantau yang tidak ada lagi di perangkat, beserta status di sampel terakhirnya. MikroTik menghapus
/// interface VPN dan PPP saat kliennya putus, jadi hilang berarti down, kecuali sudah ada interface lain bernama
/// sama: itu sambungan ulang dengan ifIndex baru.
async fn missing(
    tx: &mut PgConnection,
    device: Uuid,
    samples: &[InterfaceSample],
) -> Result<Vec<(Uuid, InterfaceSample, Option<i16>)>, sqlx::Error> {
    type Row = (Uuid, i32, Option<String>, Option<String>, Option<i16>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.if_index, i.if_name, i.if_descr,
                (SELECT m.oper_status FROM interface_metrics m WHERE m.interface_id = i.id
                 ORDER BY m.collected_at DESC LIMIT 1)
         FROM interfaces i
         WHERE i.device_id = $1 AND i.is_monitored AND i.oper_status = $3
           AND NOT i.if_index = ANY($2)
           AND NOT EXISTS (
               SELECT FROM interfaces n
               WHERE n.device_id = i.device_id AND n.id <> i.id
                 AND coalesce(n.session_name, n.if_name, n.if_descr)
                     = coalesce(i.session_name, i.if_name, i.if_descr)
                 AND (n.oper_status IS DISTINCT FROM $3
                      OR (coalesce(n.last_seen_at, '-infinity'), n.if_index)
                         > (coalesce(i.last_seen_at, '-infinity'), i.if_index)))",
    )
    .bind(device)
    .bind(samples.iter().map(|s| s.index).collect::<Vec<_>>())
    .bind(NOT_PRESENT)
    .fetch_all(tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, index, name, descr, before)| {
            let sample = InterfaceSample {
                index,
                name,
                descr,
                oper_status: Some(NOT_PRESENT),
                ..InterfaceSample::default()
            };
            (id, sample, before)
        })
        .collect())
}

fn place(target: &Target, sample: &InterfaceSample) -> String {
    match port_name(sample) {
        Some(name) => format!("{} {name}", target.name),
        None => format!("{} #{}", target.name, sample.index),
    }
}

/// Putusan untuk kedua arah, dan pesan untuk arah yang lebih parah. Tiap arah berisi counter yang dilaporkan perangkat
/// dan lajunya; arah yang tidak dilaporkan dilewati, supaya alert dari arah lain tetap bisa selesai.
fn judge_loss(
    place: &str,
    what: &str,
    received: (Option<u32>, Option<Loss>),
    sent: (Option<u32>, Option<Loss>),
    limit: Option<f64>,
) -> (Verdict, String) {
    let sides = [("masuk", received), ("keluar", sent)];
    let verdicts = sides.map(|(_, (count, loss))| match count {
        Some(_) => rules::loss(loss, limit),
        None => Verdict::Clear,
    });
    let verdict = if verdicts.contains(&Verdict::Raise) {
        Verdict::Raise
    } else if verdicts.contains(&Verdict::Keep) {
        Verdict::Keep
    } else {
        Verdict::Clear
    };
    let worst = sides
        .into_iter()
        .zip(verdicts)
        .filter(|(_, verdict)| *verdict == Verdict::Raise)
        .filter_map(|((side, (_, loss)), _)| Some((side, loss?)))
        .max_by(|(_, a), (_, b)| {
            a.percent
                .unwrap_or_default()
                .total_cmp(&b.percent.unwrap_or_default())
        });
    let message = worst.map_or_else(String::new, |(side, loss)| {
        let count = loss.per_minute;
        match loss.percent {
            Some(percent) => {
                let percent = format!("{percent:.2}").replace('.', ",");
                format!("{place}: {percent}% paket {side} {what} ({count:.0} per menit)")
            }
            None => format!("{place}: {count:.0} paket {side} {what} per menit"),
        }
    });
    (verdict, message)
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
    let place = place(target, sample);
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
    let names = [&sample.name, &sample.descr];
    if names
        .into_iter()
        .flatten()
        .any(|name| rules::is_vlan_interface(name))
    {
        return found;
    }
    // Kuncinya berbeda dari versi lama, supaya alert yang masih memakai hitungan lama selesai sendiri.
    check(rules::INTERFACE_ERRORS, "damaged", &|limit| {
        let received = (sample.rx_errors, rates.rx_errors);
        let sent = (sample.tx_errors, rates.tx_errors);
        judge_loss(&place, "rusak", received, sent, limit)
    });
    check(rules::INTERFACE_DISCARDS, "discarded", &|limit| {
        let received = (sample.rx_discards, rates.rx_discards);
        let sent = (sample.tx_discards, rates.tx_discards);
        judge_loss(&place, "dibuang", received, sent, limit)
    });
    found
}

/// Kembalikan ifIndex -> (id, is_monitored). Interface baru yang menggantikan interface bernama sama mewarisi
/// pilihan pantaunya.
async fn upsert(
    tx: &mut PgConnection,
    device: Uuid,
    samples: &[InterfaceSample],
    read_at: &[OffsetDateTime],
    now: OffsetDateTime,
) -> Result<HashMap<i32, (Uuid, bool)>, AppError> {
    let mac = |s: &InterfaceSample| s.mac.map(|m| m.map(|b| format!("{b:02x}")).join(":"));
    let rows: Vec<(i32, Uuid, bool)> = sqlx::query_as(
        "INSERT INTO interfaces (device_id, if_index, if_name, if_descr, if_alias, mac_address,
                                 speed_bps, admin_status, oper_status, last_seen_at,
                                 status_read_at, is_monitored, session_name, appeared_at)
         SELECT $1, i, name, descr, alias, mac::macaddr, speed, admin, oper, $2, read_at,
                coalesce(old.is_monitored, true), session.session_name, $2
         FROM unnest($3::int[], $4::text[], $5::text[], $6::text[], $7::text[], $8::bigint[],
                     $9::smallint[], $10::smallint[], $11::timestamptz[])
              AS t (i, name, descr, alias, mac, speed, admin, oper, read_at)
         -- Dibaca sekali untuk semua port: router dengan banyak sesi VPN bisa punya ribuan baris lama.
         LEFT JOIN (SELECT DISTINCT ON (1) coalesce(session_name, if_name, if_descr) AS label,
                           is_monitored
                    FROM interfaces WHERE device_id = $1 AND NOT if_index = ANY($3)
                    ORDER BY 1, last_seen_at DESC NULLS LAST, if_index DESC) old
           ON old.label = coalesce(name, descr)
         LEFT JOIN (SELECT DISTINCT ON (1) coalesce(if_name, if_descr) AS label, session_name
                    FROM interfaces WHERE device_id = $1 AND session_name IS NOT NULL
                    ORDER BY 1, last_seen_at DESC NULLS LAST, if_index DESC) session
           ON session.label = coalesce(name, descr)
         ON CONFLICT (device_id, if_index) DO UPDATE SET
             if_name = excluded.if_name, if_descr = excluded.if_descr,
             if_alias = excluded.if_alias, mac_address = excluded.mac_address,
             speed_bps = excluded.speed_bps, admin_status = excluded.admin_status,
             oper_status = excluded.oper_status, last_seen_at = excluded.last_seen_at,
             status_read_at = excluded.status_read_at,
             -- ifIndex yang dipakai ulang untuk interface lain, mis. setelah router menyala ulang.
             session_name = CASE
                 WHEN coalesce(interfaces.if_name, interfaces.if_descr)
                      IS DISTINCT FROM coalesce(excluded.if_name, excluded.if_descr)
                 THEN excluded.session_name ELSE interfaces.session_name END,
             appeared_at = CASE
                 WHEN interfaces.oper_status = 6
                      OR coalesce(interfaces.if_name, interfaces.if_descr)
                         IS DISTINCT FROM coalesce(excluded.if_name, excluded.if_descr)
                 THEN excluded.appeared_at ELSE interfaces.appeared_at END,
             last_state_change_at = CASE
                 WHEN interfaces.oper_status IS DISTINCT FROM excluded.oper_status
                 THEN excluded.status_read_at ELSE interfaces.last_state_change_at END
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
    .bind(read_at)
    .fetch_all(tx)
    .await?;
    Ok(rows.into_iter().map(|(i, id, on)| (i, (id, on))).collect())
}

/// Hasil verifikasi satu port sebagai (admin, oper). `None` berarti perangkat tidak menjawab.
pub async fn save_port(
    db: &PgPool,
    target: &Target,
    rules: &Rules,
    port: Uuid,
    reading: Option<(Option<i16>, Option<i16>)>,
    read_at: OffsetDateTime,
) -> Result<(), AppError> {
    let mut tx = db.begin().await?;
    let Some((old_status, failures)) = lock(&mut tx, target).await? else {
        return Ok(());
    };
    let device_id = target.id;
    let Some((admin, oper)) = reading else {
        // Cukup menandai tidak terjangkau. Hitungan menuju status down tetap milik polling terjadwal.
        sqlx::query(
            "UPDATE devices SET consecutive_failures = greatest(consecutive_failures, 1)
             WHERE id = $1",
        )
        .bind(device_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(());
    };
    let mut alerts_changed = false;
    if old_status != "up" || failures > 0 {
        sqlx::query(
            "UPDATE devices SET status = 'up', consecutive_failures = 0, last_seen_at = $2
             WHERE id = $1",
        )
        .bind(device_id)
        .bind(read_at)
        .execute(&mut *tx)
        .await?;
        alerts_changed |= device_alert(&mut tx, target, rules, &old_status, "up").await?;
        if old_status != "up" {
            let status = "up".to_owned();
            publish(&mut *tx, &Event::DeviceStatus { device_id, status }).await?;
        }
    }
    type Row = (i32, Option<String>, Option<String>, Option<i16>, bool);
    let row: Option<Row> = sqlx::query_as(
        "SELECT if_index, if_name, if_descr, oper_status, is_monitored FROM interfaces
         WHERE id = $1 AND coalesce(status_read_at <= $2, true)",
    )
    .bind(port)
    .bind(read_at)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((index, name, descr, before, monitored)) = row {
        sqlx::query(
            "UPDATE interfaces SET admin_status = coalesce($2, admin_status), oper_status = $3,
                 status_read_at = $4,
                 last_state_change_at = CASE WHEN oper_status IS DISTINCT FROM $3
                                             THEN $4 ELSE last_state_change_at END
             WHERE id = $1",
        )
        .bind(port)
        .bind(admin)
        .bind(oper)
        .bind(read_at)
        .execute(&mut *tx)
        .await?;
        let sample = InterfaceSample {
            index,
            name,
            descr,
            admin_status: admin,
            oper_status: oper,
            ..InterfaceSample::default()
        };
        if oper == Some(NOT_PRESENT) {
            link_sessions(&mut tx, device_id).await?;
        }
        let gone = oper == Some(NOT_PRESENT) && is_replaced(&mut tx, port).await?;
        // Harus di sini: polling berikutnya tidak lagi melihat perubahannya.
        let judged = evaluate(target, rules, port, &sample, before, Rates::default())
            .into_iter()
            .find(|(_, alert)| monitored && alert.rule == rules::INTERFACE_DOWN)
            .map(|(verdict, alert)| (if gone { Verdict::Clear } else { verdict }, alert));
        match judged {
            Some((Verdict::Raise, alert)) => {
                alerts_changed |= raise(&mut tx, device_id, vec![alert]).await?;
            }
            Some((Verdict::Clear, alert)) => {
                alerts_changed |= resolve(&mut tx, &alert.key).await?;
            }
            _ => {}
        }
        if before != oper {
            publish(&mut *tx, &Event::Metrics { device_id }).await?;
        }
    }
    if alerts_changed {
        publish(&mut *tx, &Event::Alerts { device_id }).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Ada interface lain bernama sama di perangkat ini yang masih ada.
/// Kenali `<l2tp-NAMA-1>` sebagai pengganti `<l2tp-NAMA>` yang baru hilang. MikroTik memberi akhiran itu bila user
/// yang sama tersambung lagi sebelum sesi lamanya ditutup. User lain bisa saja memang bernama `NAMA-1`, jadi sesi
/// itu harus muncul di sekitar waktu sesi lama hilang, dan bukan sambungan ulang dari `NAMA-1` yang sudah ada.
async fn link_sessions(tx: &mut PgConnection, device: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE interfaces n SET session_name = m.session, is_monitored = m.is_monitored
         FROM (SELECT DISTINCT ON (n.id) n.id, o.is_monitored,
                      coalesce(o.session_name, o.if_name, o.if_descr) AS session
               FROM interfaces n JOIN interfaces o
                 ON o.device_id = n.device_id AND o.id <> n.id AND o.oper_status = $2
                AND coalesce(o.session_name, o.if_name, o.if_descr)
                    = regexp_replace(coalesce(n.if_name, n.if_descr), '-[0-9]+>$', '>')
                AND n.appeared_at BETWEEN o.last_seen_at - interval '10 minutes'
                    AND greatest(o.last_seen_at, o.last_state_change_at) + interval '10 minutes'
               WHERE n.device_id = $1 AND n.session_name IS NULL
                 AND coalesce(n.if_name, n.if_descr) ~ '^<.+-[0-9]+>$'
                 AND NOT EXISTS (
                     SELECT FROM interfaces p
                     WHERE p.device_id = n.device_id AND p.id <> n.id AND p.session_name IS NULL
                       AND coalesce(p.if_name, p.if_descr) = coalesce(n.if_name, n.if_descr)
                       AND p.last_seen_at > o.last_seen_at - interval '10 minutes')
               ORDER BY n.id, o.last_seen_at DESC) m
         WHERE n.id = m.id",
    )
    .bind(device)
    .bind(NOT_PRESENT)
    .execute(tx)
    .await?;
    Ok(())
}

async fn is_replaced(tx: &mut PgConnection, port: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM interfaces old JOIN interfaces n ON n.device_id = old.device_id
             AND n.id <> old.id AND n.oper_status IS DISTINCT FROM $2
             AND coalesce(n.session_name, n.if_name, n.if_descr)
                 = coalesce(old.session_name, old.if_name, old.if_descr)
         WHERE old.id = $1)",
    )
    .bind(port)
    .bind(NOT_PRESENT)
    .fetch_one(tx)
    .await
}

pub(crate) async fn resolve(tx: &mut PgConnection, key: &str) -> Result<bool, sqlx::Error> {
    let resolved = sqlx::query(
        "UPDATE alerts SET status = 'resolved', resolved_at = now()
         WHERE dedup_key = $1 AND status <> 'resolved'",
    )
    .bind(key)
    .execute(tx)
    .await?;
    Ok(resolved.rows_affected() > 0)
}

#[derive(sqlx::FromRow)]
struct OpticalPort {
    id: Uuid,
    port: String,
    oper_status: Option<i16>,
    rx_power_dbm: Option<f32>,
    rx_warn_low_dbm: Option<f32>,
    rx_crit_low_dbm: Option<f32>,
    muted: bool,
}

/// Simpan keadaan SFP terbaru, riwayatnya, dan alert redaman. Batas yang sudah diatur tidak diubah.
async fn save_optics(
    tx: &mut PgConnection,
    target: &Target,
    zone: &AppTimezone,
    optics: &[Optics],
    now: OffsetDateTime,
) -> Result<bool, AppError> {
    fn column<T>(optics: &[Optics], pick: impl Fn(&Optics) -> T) -> Vec<T> {
        optics.iter().map(pick).collect()
    }
    // SFP yang dicabut: nilainya dikosongkan, bukan dibiarkan seolah masih terpasang.
    sqlx::query(
        "UPDATE interface_optics o SET sfp_vendor = NULL, sfp_part_number = NULL, sfp_serial = NULL,
             wavelength_nm = NULL, temperature_c = NULL, voltage_v = NULL, tx_bias_ma = NULL,
             tx_power_dbm = NULL, rx_power_dbm = NULL, is_supported = false
         FROM interfaces i
         WHERE i.id = o.interface_id AND i.device_id = $1 AND NOT i.if_index = ANY($2)
           AND (o.is_supported OR o.sfp_vendor IS NOT NULL OR o.sfp_serial IS NOT NULL)",
    )
    .bind(target.id)
    .bind(column(optics, |o| o.if_index))
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "WITH input AS (
             SELECT i.id, t.* FROM unnest($2::int[], $3::text[], $4::text[], $5::text[],
                 $6::real[], $7::real[], $8::real[], $9::real[], $10::real[], $11::real[],
                 $12::bool[])
                 AS t (if_index, vendor, part, serial, wave, temp, volt, bias, tx, rx, supported)
             JOIN interfaces i ON i.device_id = $1 AND i.if_index = t.if_index AND i.is_monitored
         ), marked AS (
             UPDATE interfaces SET is_sfp = true
             WHERE id IN (SELECT id FROM input) AND NOT is_sfp
         ), history AS (
             INSERT INTO interface_optics_metrics (interface_id, collected_at, temperature_c,
                 voltage_v, tx_bias_ma, tx_power_dbm, rx_power_dbm)
             SELECT id, $13, temp, volt, bias, tx, rx FROM input WHERE supported
         )
         INSERT INTO interface_optics (interface_id, sfp_vendor, sfp_part_number, sfp_serial,
             wavelength_nm, temperature_c, voltage_v, tx_bias_ma, tx_power_dbm, rx_power_dbm,
             is_supported)
         SELECT id, vendor, part, serial, wave, temp, volt, bias, tx, rx, supported FROM input
         ON CONFLICT (interface_id) DO UPDATE SET sfp_vendor = excluded.sfp_vendor,
             sfp_part_number = excluded.sfp_part_number, sfp_serial = excluded.sfp_serial,
             wavelength_nm = excluded.wavelength_nm, temperature_c = excluded.temperature_c,
             voltage_v = excluded.voltage_v, tx_bias_ma = excluded.tx_bias_ma,
             tx_power_dbm = excluded.tx_power_dbm, rx_power_dbm = excluded.rx_power_dbm,
             is_supported = excluded.is_supported",
    )
    .bind(target.id)
    .bind(column(optics, |o| o.if_index))
    .bind(column(optics, |o| o.vendor.clone()))
    .bind(column(optics, |o| o.part_number.clone()))
    .bind(column(optics, |o| o.serial.clone()))
    .bind(column(optics, |o| o.wavelength_nm))
    .bind(column(optics, |o| o.temperature_c))
    .bind(column(optics, |o| o.voltage_v))
    .bind(column(optics, |o| o.tx_bias_ma))
    .bind(column(optics, |o| o.tx_power_dbm))
    .bind(column(optics, |o| o.rx_power_dbm))
    .bind(column(optics, Optics::is_supported))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let ports: Vec<OpticalPort> = sqlx::query_as(
        "SELECT i.id, coalesce(i.if_name, i.if_descr, '#' || i.if_index) AS port, i.oper_status,
                o.rx_power_dbm, o.rx_warn_low_dbm, o.rx_crit_low_dbm,
                coalesce(greatest(d.maintenance_until, l.maintenance_until) > now(), false)
                    AS muted
         FROM interface_optics o
         JOIN interfaces i ON i.id = o.interface_id
         JOIN devices d ON d.id = i.device_id
         LEFT JOIN network_links l ON i.id IN (l.a_interface_id, l.b_interface_id)
         WHERE d.id = $1 AND i.is_monitored",
    )
    .bind(target.id)
    .fetch_all(&mut *tx)
    .await?;
    let mut changed = false;
    for port in ports {
        let key = format!("optic:{}:rx", port.id);
        let (verdict, severity) = rules::optical(
            port.rx_power_dbm,
            port.rx_warn_low_dbm,
            port.rx_crit_low_dbm,
        );
        match (verdict, port.rx_power_dbm) {
            (Verdict::Clear, _) => changed |= resolve(tx, &key).await?,
            // Port yang putus memang tidak menerima cahaya; itu sudah punya alert sendiri.
            (Verdict::Raise, Some(rx)) if port.oper_status == Some(1) => {
                let limit = if severity == "critical" {
                    port.rx_crit_low_dbm
                } else {
                    port.rx_warn_low_dbm
                }
                .unwrap_or_default();
                let detail = format!("RX: {rx:.1} dBm (Batas: {limit:.1} dBm)");
                changed |=
                    raise_optical(tx, target, zone, &port, severity, &key, &detail, now).await?;
            }
            _ => {}
        }
    }
    Ok(changed)
}

/// Alert baru, atau naikkan yang aktif dari `warning` ke `critical`.
#[allow(clippy::too_many_arguments)]
async fn raise_optical(
    tx: &mut PgConnection,
    target: &Target,
    zone: &AppTimezone,
    port: &OpticalPort,
    severity: &str,
    key: &str,
    detail: &str,
    now: OffsetDateTime,
) -> Result<bool, AppError> {
    let place = format!("{} - {}", target.name, port.port);
    let changed = sqlx::query(
        "INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key)
         VALUES ($1, $2, 'optical_power', $3, $4, $5)
         ON CONFLICT (dedup_key) WHERE status <> 'resolved'
         DO UPDATE SET severity = excluded.severity, message = excluded.message
         WHERE alerts.severity = 'warning' AND excluded.severity = 'critical'",
    )
    .bind(target.id)
    .bind(port.id)
    .bind(severity)
    .bind(format!("Redaman {place} | {detail}"))
    .bind(key)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    let open: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM alerts WHERE dedup_key = $1 AND status = 'open'")
            .bind(key)
            .fetch_optional(&mut *tx)
            .await?;
    // Dicoba di tiap pembacaan, jadi yang tertahan maintenance menyusul setelahnya.
    if let Some(alert) = open.filter(|_| !port.muted) {
        let text = format!(
            "[OPTIC {}] {place} | {detail} | {}",
            severity.to_uppercase(),
            zone.date_time(now)?
        );
        outbox::queue(
            tx,
            alert,
            &format!("alert:{alert}:{severity}"),
            severity,
            &text,
        )
        .await?;
    }
    Ok(changed)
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
