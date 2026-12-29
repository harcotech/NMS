//! Jadwal pemeriksaan layanan, statusnya, dan pesan `[DOWN]`/`[UP]`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::timezone::AppTimezone;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tokio::task::{Id, JoinSet};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until};
use uuid::Uuid;

use crate::checks::{Checker, Probe, Verdict};
use crate::correlate::duration;
use crate::outbox;
use crate::scheduler::next_due;

/// Seberapa cepat perubahan dari web mulai berlaku.
const RELOAD: Duration = Duration::from_secs(5);
const MAX_RUNNING: usize = 20;
/// Jeda sebelum memastikan layanan yang tadinya up benar-benar down.
const RETRY_AFTER: Duration = Duration::from_secs(3);

const DOWN: &str = "service_down";
const CERTIFICATE: &str = "certificate_expiry";
/// Certbot memperpanjang 30 hari sebelum habis, jadi sisa ini berarti perpanjangannya gagal.
const CERT_WARNING_DAYS: i64 = 14;
const CERT_CRITICAL_DAYS: i64 = 7;

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Target {
    id: Uuid,
    name: String,
    kind: String,
    target: String,
    port: Option<i32>,
    keyword: Option<String>,
    expected_status: Option<i32>,
    ignore_tls: bool,
    interval_sec: i32,
    timeout_sec: i32,
    retries: i32,
}

macro_rules! columns {
    () => {
        "id, name, kind, target, port, keyword, expected_status, ignore_tls, interval_sec,
         timeout_sec, retries"
    };
}

impl Target {
    fn probe(&self) -> Result<Probe, AppError> {
        let small = |value: i32| {
            u16::try_from(value).map_err(|_| AppError::Inconsistent("angka layanan tidak valid"))
        };
        Ok(match (self.kind.as_str(), self.port) {
            ("http", _) => Probe::Http {
                url: self.target.clone(),
                keyword: self.keyword.clone(),
                expected: self.expected_status.map(small).transpose()?,
                ignore_tls: self.ignore_tls,
            },
            ("tcp", Some(port)) => Probe::Tcp {
                host: self.target.clone(),
                port: small(port)?,
            },
            ("ping", _) => Probe::Ping {
                host: self.target.clone(),
            },
            _ => return Err(AppError::Inconsistent("jenis layanan tidak dikenal")),
        })
    }

    fn period(&self) -> Duration {
        seconds(self.interval_sec)
    }
}

fn seconds(value: i32) -> Duration {
    Duration::from_secs(u64::try_from(value).unwrap_or(1).max(1))
}

struct Slot {
    target: Target,
    due: Instant,
    running: bool,
}

pub async fn load(db: &PgPool) -> Result<Vec<Target>, AppError> {
    sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM services WHERE enabled"
    ))
    .fetch_all(db)
    .await
    .map_err(Into::into)
}

pub async fn run(db: PgPool, zone: AppTimezone, checker: Checker) {
    let mut slots: HashMap<Uuid, Slot> = HashMap::new();
    let mut running: JoinSet<()> = JoinSet::new();
    let mut owners: HashMap<Id, Uuid> = HashMap::new();
    let mut reload = interval(RELOAD);
    reload.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let now = Instant::now();
        let mut due: Vec<&mut Slot> = slots
            .values_mut()
            .filter(|s| !s.running && s.due <= now)
            .collect();
        due.sort_by_key(|s| s.due);
        for slot in due.into_iter().take(MAX_RUNNING - running.len()) {
            slot.running = true;
            slot.due = next_due(slot.due, now, slot.target.period());
            let (db, zone, checker) = (db.clone(), zone.clone(), checker.clone());
            let target = slot.target.clone();
            let id = target.id;
            let task = running.spawn(async move {
                if let Err(error) = examine(&db, &zone, &checker, &target).await {
                    tracing::error!(%error, service = %target.id, "pemeriksaan layanan gagal disimpan");
                }
            });
            owners.insert(task.id(), id);
        }
        // Bila semua slot terpakai, tunggu ada yang selesai dulu.
        let next = (running.len() < MAX_RUNNING)
            .then(|| slots.values().filter(|s| !s.running).map(|s| s.due).min())
            .flatten();
        tokio::select! {
            _ = reload.tick() => {
                if let Err(error) = release_paused(&db, &zone).await {
                    tracing::error!(%error, "layanan yang dijeda gagal dirapikan");
                }
                match load(&db).await {
                    Ok(targets) => merge(&mut slots, targets, &owners.values().copied().collect()),
                    Err(error) => tracing::error!(%error, "daftar layanan gagal dimuat"),
                }
            }
            Some(done) = running.join_next_with_id() => {
                let task = match done {
                    Ok((task, ())) => task,
                    Err(error) => {
                        tracing::error!(%error, "pemeriksaan layanan berhenti tidak wajar");
                        error.id()
                    }
                };
                if let Some(slot) = owners.remove(&task).and_then(|id| slots.get_mut(&id)) {
                    slot.running = false;
                }
            }
            () = sleep_until(next.unwrap_or(now)), if next.is_some() => {}
        }
    }
}

/// Layanan baru, atau yang pengaturannya berubah, langsung diperiksa. `busy`: yang pemeriksaannya masih
/// berjalan, termasuk layanan yang dijeda lalu dilanjutkan sebelum pemeriksaan lamanya selesai.
fn merge(slots: &mut HashMap<Uuid, Slot>, targets: Vec<Target>, busy: &HashSet<Uuid>) {
    let now = Instant::now();
    let mut old = std::mem::take(slots);
    for target in targets {
        let slot = match old.remove(&target.id) {
            Some(slot) if slot.target == target => slot,
            _ => Slot {
                running: busy.contains(&target.id),
                target,
                due: now,
            },
        };
        slots.insert(slot.target.id, slot);
    }
}

/// Periksa satu kali, lalu simpan hasilnya. Layanan yang tadinya tidak down dipastikan dulu.
pub async fn examine(
    db: &PgPool,
    zone: &AppTimezone,
    checker: &Checker,
    target: &Target,
) -> Result<(), AppError> {
    let probe = target.probe()?;
    let limit = seconds(target.timeout_sec);
    let at = OffsetDateTime::now_utc();
    let mut verdict = checker.check(&probe, limit).await;
    if matches!(verdict, Verdict::Down(_)) && target.retries > 0 {
        let known: Option<bool> =
            sqlx::query_scalar("SELECT status = 'down' FROM services WHERE id = $1")
                .bind(target.id)
                .fetch_optional(db)
                .await?;
        if known == Some(false) {
            for _ in 0..target.retries {
                sleep(RETRY_AFTER).await;
                verdict = checker.check(&probe, limit).await;
                if !matches!(verdict, Verdict::Down(_)) {
                    break;
                }
            }
        }
    }
    record(db, zone, target, at, verdict).await
}

#[derive(sqlx::FromRow)]
struct Current {
    #[sqlx(flatten)]
    target: Target,
    status: String,
    status_since: Option<OffsetDateTime>,
}

/// `at`: awal pemeriksaan, jadi pesan menyebut kapan gangguannya pertama terlihat.
pub async fn record(
    db: &PgPool,
    zone: &AppTimezone,
    target: &Target,
    at: OffsetDateTime,
    verdict: Verdict,
) -> Result<(), AppError> {
    let service_id = target.id;
    let mut tx = db.begin().await?;
    let current: Option<Current> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        ", status, status_since FROM services WHERE id = $1 AND enabled FOR UPDATE"
    ))
    .bind(service_id)
    .fetch_optional(&mut *tx)
    .await?;
    // Dijeda, dihapus, atau diubah selama diperiksa: hasilnya milik pengaturan lama.
    let Some(current) = current.filter(|c| c.target == *target) else {
        return Ok(());
    };
    let (ok, latency, cert, error) = match verdict {
        Verdict::Up {
            latency_ms,
            cert_expires_at,
        } => (true, Some(latency_ms), cert_expires_at, None),
        Verdict::Down(error) => (false, None, None, Some(error)),
        Verdict::Broken(error) => {
            tracing::error!(service = %service_id, %error, "layanan tidak bisa diperiksa");
            sqlx::query("UPDATE services SET last_checked_at = $2, last_error = $3 WHERE id = $1")
                .bind(service_id)
                .bind(at)
                .bind(error)
                .execute(&mut *tx)
                .await?;
            publish(&mut *tx, &Event::Service { service_id }).await?;
            return Ok(tx.commit().await?);
        }
    };
    sqlx::query(
        "INSERT INTO service_checks (service_id, checked_at, ok, latency_ms, error)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(service_id)
    .bind(at)
    .bind(ok)
    .bind(latency)
    .bind(&error)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO service_hours AS h (service_id, hour, checks, failures)
         VALUES ($1, date_trunc('hour', $2, 'UTC'), 1, $3)
         ON CONFLICT (service_id, hour) DO UPDATE
         SET checks = h.checks + 1, failures = h.failures + excluded.failures",
    )
    .bind(service_id)
    .bind(at)
    .bind(i32::from(!ok))
    .execute(&mut *tx)
    .await?;
    let status = if ok { "up" } else { "down" };
    sqlx::query(
        "UPDATE services SET status = $2, last_checked_at = $3, last_latency_ms = $4,
                last_error = $5,
                status_since = CASE WHEN status = $2 THEN status_since ELSE $3 END,
                cert_expires_at = CASE WHEN $6 THEN $7 ELSE cert_expires_at END
         WHERE id = $1",
    )
    .bind(service_id)
    .bind(status)
    .bind(at)
    .bind(latency)
    .bind(&error)
    .bind(ok)
    .bind(cert)
    .execute(&mut *tx)
    .await?;
    let mut alerted = false;
    if current.status != status {
        tracing::info!(service = %service_id, from = current.status, to = status, "status layanan berubah");
        if let Some(error) = &error {
            raise(&mut tx, zone, target, at, error).await?;
            alerted = true;
        } else if current.status == "down" {
            recover(
                &mut tx,
                zone,
                target,
                at,
                current.status_since.unwrap_or(at),
            )
            .await?;
            alerted = true;
        }
    }
    if ok {
        let watched = cert.filter(|_| !target.ignore_tls);
        alerted |= certificate(&mut tx, zone, target, at, watched).await?;
    }
    publish(&mut *tx, &Event::Service { service_id }).await?;
    if alerted {
        publish(&mut *tx, &Event::ServiceAlerts { service_id }).await?;
    }
    Ok(tx.commit().await?)
}

async fn raise(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    target: &Target,
    at: OffsetDateTime,
    error: &str,
) -> Result<(), AppError> {
    let alert: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO alerts (service_id, rule_type, severity, message, dedup_key, triggered_at)
         VALUES ($1, $2, 'critical', $3, 'service:' || $1 || ':down', $4)
         ON CONFLICT (dedup_key) WHERE status <> 'resolved' DO NOTHING RETURNING id",
    )
    .bind(target.id)
    .bind(DOWN)
    .bind(format!("Layanan {} down: {error}", target.name))
    .bind(at)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(alert) = alert {
        let text = format!(
            "[DOWN] {}\nWaktu: {}\nSebab: {error}",
            target.name,
            zone.date_time(at)?
        );
        outbox::queue(tx, alert, &format!("alert:{alert}:down"), "critical", &text).await?;
    }
    Ok(())
}

async fn recover(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    target: &Target,
    at: OffsetDateTime,
    since: OffsetDateTime,
) -> Result<(), AppError> {
    // Juga bila alert-nya sudah diselesaikan pengguna: grup tetap menunggu kabar pulihnya.
    let alert: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM alerts WHERE service_id = $1 AND rule_type = $2
         ORDER BY triggered_at DESC LIMIT 1",
    )
    .bind(target.id)
    .bind(DOWN)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(alert) = alert else { return Ok(()) };
    sqlx::query(
        "UPDATE alerts SET status = 'resolved', resolved_at = $2
         WHERE id = $1 AND status <> 'resolved'",
    )
    .bind(alert)
    .bind(at)
    .execute(&mut *tx)
    .await?;
    let text = format!(
        "[UP] {}\nWaktu: {}\nDurasi Down: {}",
        target.name,
        zone.date_time(at)?,
        duration(at - since)
    );
    outbox::queue_followup(tx, alert, &format!("alert:{alert}:up"), &text, None).await?;
    Ok(())
}

fn cert_severity(left: time::Duration) -> Option<&'static str> {
    let days = left.whole_days();
    if days <= CERT_CRITICAL_DAYS {
        Some("critical")
    } else {
        (days <= CERT_WARNING_DAYS).then_some("warning")
    }
}

/// `expires` kosong bila tidak ada sertifikat yang perlu dijaga. `true` bila ada alert yang berubah.
async fn certificate(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    target: &Target,
    now: OffsetDateTime,
    expires: Option<OffsetDateTime>,
) -> Result<bool, AppError> {
    let due = expires.and_then(|at| Some((at, cert_severity(at - now)?)));
    // Satu kunci per sertifikat, jadi sertifikat baru menyelesaikan alert yang lama.
    let key = due.map(|(at, _)| format!("service:{}:cert:{}", target.id, at.unix_timestamp()));
    let renewed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE alerts SET status = 'resolved', resolved_at = now()
         WHERE service_id = $1 AND rule_type = $2 AND status <> 'resolved'
           AND dedup_key IS DISTINCT FROM $3 RETURNING id",
    )
    .bind(target.id)
    .bind(CERTIFICATE)
    .bind(&key)
    .fetch_all(&mut *tx)
    .await?;
    for alert in &renewed {
        let state = match expires {
            Some(at) => format!("Berlaku sampai: {}", zone.date_time(at)?),
            None => "Sertifikat tidak lagi dipantau.".to_owned(),
        };
        let text = format!("[SELESAI] Sertifikat {}\n{state}", target.name);
        outbox::queue_followup(tx, *alert, &format!("alert:{alert}:up"), &text, None).await?;
    }
    let (Some((at, severity)), Some(key)) = (due, key) else {
        return Ok(!renewed.is_empty());
    };
    let days = (at - now).whole_days().max(0);
    // Yang sudah ditangani pengguna tidak dibuka lagi untuk tingkat yang sama. Yang tertutup sendiri, karena
    // dijeda atau server lain di alamat ini memakai sertifikat berbeda, dibuka lagi paling sering sekali sehari.
    let alert: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO alerts (service_id, rule_type, severity, message, dedup_key)
         SELECT $1, $2, $3, $4, $5
         WHERE NOT EXISTS (SELECT FROM alerts
                           WHERE dedup_key = $5 AND severity IN ('critical', $3)
                             AND (status <> 'resolved' OR acknowledged_at IS NOT NULL
                                  OR triggered_at > now() - interval '1 day'))
         ON CONFLICT (dedup_key) WHERE status <> 'resolved'
         DO UPDATE SET severity = excluded.severity, message = excluded.message
         RETURNING id",
    )
    .bind(target.id)
    .bind(CERTIFICATE)
    .bind(severity)
    .bind(format!(
        "Sertifikat {} berakhir {}",
        target.name,
        zone.date_time(at)?
    ))
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(alert) = alert {
        let text = format!(
            "[SERTIFIKAT] {}\nBerakhir: {}\nSisa: {days} hari",
            target.name,
            zone.date_time(at)?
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
    Ok(alert.is_some() || !renewed.is_empty())
}

/// Layanan yang dijeda tidak diperiksa lagi, jadi status dan alert-nya tidak boleh menggantung.
pub async fn release_paused(db: &PgPool, zone: &AppTimezone) -> Result<(), AppError> {
    let mut tx = db.begin().await?;
    let paused: Vec<(Uuid, bool)> = sqlx::query_as(
        "UPDATE services s SET status = 'unknown', status_since = NULL
         FROM (SELECT id, status = 'down' AS was_down FROM services
               WHERE NOT enabled AND status <> 'unknown' FOR UPDATE) old
         WHERE s.id = old.id RETURNING s.id, old.was_down",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut closed: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "UPDATE alerts a SET status = 'resolved', resolved_at = now()
         FROM services s WHERE s.id = a.service_id AND NOT s.enabled AND a.status <> 'resolved'
         RETURNING a.id, s.id, s.name",
    )
    .fetch_all(&mut *tx)
    .await?;
    // Alert yang sudah diselesaikan pengguna: grup tetap menunggu kabar penutupnya.
    let down: Vec<Uuid> = paused.iter().filter(|p| p.1).map(|p| p.0).collect();
    let silent: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT DISTINCT ON (s.id) a.id, s.id, s.name
         FROM alerts a JOIN services s ON s.id = a.service_id
         WHERE s.id = ANY($1) AND a.rule_type = $2 ORDER BY s.id, a.triggered_at DESC",
    )
    .bind(&down)
    .bind(DOWN)
    .fetch_all(&mut *tx)
    .await?;
    closed.extend(silent);
    let now = OffsetDateTime::now_utc();
    // Alert yang sama bisa ada dua kali; kuncinya mencegah pesan dobel.
    for (alert, service_id, name) in closed {
        let at = zone.date_time(now)?;
        let text = format!("[SELESAI] {name}\nPemantauan dijeda.\nWaktu: {at}");
        outbox::queue_followup(&mut tx, alert, &format!("alert:{alert}:up"), &text, None).await?;
        publish(&mut *tx, &Event::ServiceAlerts { service_id }).await?;
    }
    for (service_id, _) in paused {
        publish(&mut *tx, &Event::Service { service_id }).await?;
    }
    Ok(tx.commit().await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resumed_service_waits_for_its_running_check() {
        let target = Target {
            id: Uuid::from_u128(1),
            name: "Web".into(),
            kind: "http".into(),
            target: "https://contoh.id".into(),
            port: None,
            keyword: None,
            expected_status: None,
            ignore_tls: false,
            interval_sec: 60,
            timeout_sec: 10,
            retries: 1,
        };
        let id = target.id;
        let running = |slots: &HashMap<Uuid, Slot>| slots.get(&id).map(|s| s.running);
        let mut slots = HashMap::new();
        merge(&mut slots, vec![target.clone()], &HashSet::new());
        assert_eq!(running(&slots), Some(false));
        // Dijeda, lalu dilanjutkan selagi pemeriksaan lamanya masih berjalan.
        let busy = HashSet::from([id]);
        merge(&mut slots, Vec::new(), &busy);
        assert_eq!(running(&slots), None);
        merge(&mut slots, vec![target], &busy);
        assert_eq!(running(&slots), Some(true));
    }

    #[test]
    fn certificates_warn_before_they_expire() {
        for (days, expected) in [
            (60, None),
            (15, None),
            (14, Some("warning")),
            (8, Some("warning")),
            (7, Some("critical")),
            (-1, Some("critical")),
        ] {
            let left = time::Duration::days(days) + time::Duration::HOUR;
            assert_eq!(cert_severity(left), expected, "{days}");
        }
    }
}
