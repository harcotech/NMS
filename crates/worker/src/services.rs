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
    pub(crate) id: Uuid,
    pub(crate) name: String,
    kind: String,
    pub(crate) target: String,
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
        " FROM services WHERE enabled AND kind <> 'netwatch'"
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

/// Pengaturan dan status yang tersimpan. Barisnya sudah dikunci.
#[derive(sqlx::FromRow)]
pub(crate) struct Current {
    #[sqlx(flatten)]
    pub(crate) target: Target,
    pub(crate) status: String,
    status_since: Option<OffsetDateTime>,
    pub(crate) last_error: Option<String>,
}

/// Netwatch aktif di satu perangkat, dikunci.
pub(crate) async fn watched(
    tx: &mut PgConnection,
    device_id: Uuid,
) -> Result<Vec<Current>, AppError> {
    sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        ", status, status_since, last_error FROM services
         WHERE device_id = $1 AND enabled ORDER BY id FOR UPDATE"
    ))
    .bind(device_id)
    .fetch_all(tx)
    .await
    .map_err(Into::into)
}

/// Satu pemeriksaan yang siap disimpan. `error` kosong berarti berhasil.
#[derive(Debug, Default)]
pub(crate) struct Sample {
    pub(crate) error: Option<String>,
    pub(crate) latency_ms: Option<f64>,
    pub(crate) loss_percent: Option<f64>,
    pub(crate) cert_expires_at: Option<OffsetDateTime>,
}

/// Router yang memeriksa, dan berapa tujuannya yang sedang gagal. Membantu membedakan upstream yang mati dari
/// satu tujuan yang mati.
pub(crate) struct Origin<'a> {
    pub(crate) device: &'a str,
    pub(crate) down: usize,
    pub(crate) total: usize,
    /// Router sedang maintenance: pesannya ditahan sampai saat ini.
    pub(crate) muted_until: Option<OffsetDateTime>,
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
        ", status, status_since, last_error FROM services WHERE id = $1 AND enabled FOR UPDATE"
    ))
    .bind(service_id)
    .fetch_optional(&mut *tx)
    .await?;
    // Dijeda, dihapus, atau diubah selama diperiksa: hasilnya milik pengaturan lama.
    let Some(current) = current.filter(|c| c.target == *target) else {
        return Ok(());
    };
    let sample = match verdict {
        Verdict::Up {
            latency_ms,
            cert_expires_at,
        } => Sample {
            latency_ms: Some(latency_ms),
            cert_expires_at,
            ..Sample::default()
        },
        Verdict::Down(error) => Sample {
            error: Some(error),
            ..Sample::default()
        },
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
    apply(&mut tx, zone, &current, at, sample, None).await?;
    Ok(tx.commit().await?)
}

/// Simpan satu pemeriksaan beserta akibatnya: status, alert, dan pesannya.
pub(crate) async fn apply(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    current: &Current,
    at: OffsetDateTime,
    sample: Sample,
    origin: Option<&Origin<'_>>,
) -> Result<(), AppError> {
    let target = &current.target;
    let service_id = target.id;
    let Sample {
        error,
        latency_ms,
        loss_percent,
        cert_expires_at: cert,
    } = sample;
    let ok = error.is_none();
    sqlx::query(
        "INSERT INTO service_checks (service_id, checked_at, ok, latency_ms, error, loss_percent)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(service_id)
    .bind(at)
    .bind(ok)
    .bind(latency_ms)
    .bind(&error)
    .bind(loss_percent)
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
                last_error = $5, last_loss_percent = $8,
                status_since = CASE WHEN status = $2 THEN status_since ELSE $3 END,
                cert_expires_at = CASE WHEN $6 THEN $7 ELSE cert_expires_at END
         WHERE id = $1",
    )
    .bind(service_id)
    .bind(status)
    .bind(at)
    .bind(latency_ms)
    .bind(&error)
    .bind(ok)
    .bind(cert)
    .bind(loss_percent)
    .execute(&mut *tx)
    .await?;
    let mut alerted = false;
    if current.status != status {
        tracing::info!(service = %service_id, from = current.status, to = status, "status layanan berubah");
        if let Some(error) = &error {
            raise(tx, zone, target, at, error, origin).await?;
            alerted = true;
        } else if current.status == "down" {
            let since = current.status_since.unwrap_or(at);
            recover(tx, zone, target, at, since, origin).await?;
            alerted = true;
        }
    }
    if ok {
        let watched = cert.filter(|_| !target.ignore_tls);
        alerted |= certificate(tx, zone, target, at, watched).await?;
    }
    publish(&mut *tx, &Event::Service { service_id }).await?;
    if alerted {
        publish(&mut *tx, &Event::ServiceAlerts { service_id }).await?;
    }
    Ok(())
}

async fn raise(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    target: &Target,
    at: OffsetDateTime,
    error: &str,
    origin: Option<&Origin<'_>>,
) -> Result<(), AppError> {
    let alert: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO alerts (service_id, rule_type, severity, message, dedup_key, triggered_at)
         VALUES ($1, $2, 'critical', $3, 'service:' || $1 || ':down', $4)
         ON CONFLICT (dedup_key) WHERE status <> 'resolved' DO NOTHING RETURNING id",
    )
    .bind(target.id)
    .bind(DOWN)
    .bind(match origin {
        Some(from) => format!("{} dari {} down: {error}", target.name, from.device),
        None => format!("Layanan {} down: {error}", target.name),
    })
    .bind(at)
    .fetch_optional(&mut *tx)
    .await?;
    let muted = origin.is_some_and(|o| o.muted_until.is_some());
    if let Some(alert) = alert.filter(|_| !muted) {
        let text = down_text(zone, target, at, error, origin)?;
        outbox::queue(tx, alert, &format!("alert:{alert}:down"), "critical", &text).await?;
    }
    Ok(())
}

fn down_text(
    zone: &AppTimezone,
    target: &Target,
    at: OffsetDateTime,
    error: &str,
    origin: Option<&Origin<'_>>,
) -> Result<String, AppError> {
    let mut text = format!(
        "[DOWN] {}\nWaktu: {}\nSebab: {error}",
        target.name,
        zone.date_time(at)?
    );
    if let Some(from) = origin {
        text.push_str(&format!(
            "\nDari: {}\nTujuan down: {} dari {}",
            from.device, from.down, from.total
        ));
    }
    Ok(text)
}

/// Gangguan yang mulai selama maintenance baru dikabarkan setelahnya, bila belum diakui.
pub(crate) async fn announce(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    target: &Target,
    error: &str,
    origin: &Origin<'_>,
) -> Result<(), AppError> {
    let held: Option<(Uuid, OffsetDateTime)> = sqlx::query_as(
        "SELECT id, triggered_at FROM alerts a
         WHERE service_id = $1 AND rule_type = $2 AND status = 'open'
           AND NOT EXISTS (SELECT FROM notification_outbox o WHERE o.alert_id = a.id)",
    )
    .bind(target.id)
    .bind(DOWN)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((alert, at)) = held {
        let text = down_text(zone, target, at, error, Some(origin))?;
        outbox::queue_late(tx, alert, &format!("alert:{alert}:down"), "critical", &text).await?;
    }
    Ok(())
}

async fn recover(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    target: &Target,
    at: OffsetDateTime,
    since: OffsetDateTime,
    origin: Option<&Origin<'_>>,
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
    let mut text = format!(
        "[UP] {}\nWaktu: {}\nDurasi Down: {}",
        target.name,
        zone.date_time(at)?,
        duration(at - since)
    );
    if let Some(from) = origin {
        text.push_str(&format!("\nDari: {}", from.device));
    }
    let held = origin.and_then(|o| o.muted_until);
    outbox::queue_followup(tx, alert, &format!("alert:{alert}:up"), &text, held).await?;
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

/// Layanan yang dijeda, juga Netwatch di perangkat yang dimatikan, tidak diperiksa lagi. Jadi status dan
/// alert-nya tidak boleh menggantung.
pub async fn release_paused(db: &PgPool, zone: &AppTimezone) -> Result<(), AppError> {
    let mut tx = db.begin().await?;
    let paused: Vec<Uuid> = sqlx::query_scalar(
        "SELECT s.id FROM services s LEFT JOIN devices d ON d.id = s.device_id
         WHERE NOT (s.enabled AND coalesce(d.enabled, true))
           AND (s.status <> 'unknown'
                OR EXISTS (SELECT FROM alerts a
                           WHERE a.service_id = s.id AND a.status <> 'resolved'))
         ORDER BY s.id FOR UPDATE OF s",
    )
    .fetch_all(&mut *tx)
    .await?;
    if !paused.is_empty() {
        release(&mut tx, zone, &paused, "Pemantauan dijeda.").await?;
    }
    Ok(tx.commit().await?)
}

/// Kembalikan ke belum diketahui, tutup alert-nya, dan kabari grup yang masih menunggu.
pub(crate) async fn release(
    tx: &mut PgConnection,
    zone: &AppTimezone,
    services: &[Uuid],
    reason: &str,
) -> Result<(), AppError> {
    let down: Vec<Uuid> = sqlx::query_scalar::<_, Option<Uuid>>(
        "UPDATE services s SET status = 'unknown', status_since = NULL
         FROM (SELECT id, status = 'down' AS was_down FROM services WHERE id = ANY($1)) old
         WHERE s.id = old.id RETURNING CASE WHEN old.was_down THEN s.id END",
    )
    .bind(services)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .flatten()
    .collect();
    let mut closed: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "UPDATE alerts a SET status = 'resolved', resolved_at = now()
         FROM services s WHERE s.id = a.service_id AND s.id = ANY($1) AND a.status <> 'resolved'
         RETURNING a.id, s.id, s.name",
    )
    .bind(services)
    .fetch_all(&mut *tx)
    .await?;
    // Alert yang sudah diselesaikan pengguna: grup tetap menunggu kabar penutupnya.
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
    let at = zone.date_time(OffsetDateTime::now_utc())?;
    // Alert yang sama bisa ada dua kali; kuncinya mencegah pesan dobel.
    for (alert, service_id, name) in closed {
        let text = format!("[SELESAI] {name}\n{reason}\nWaktu: {at}");
        outbox::queue_followup(tx, alert, &format!("alert:{alert}:up"), &text, None).await?;
        publish(&mut *tx, &Event::ServiceAlerts { service_id }).await?;
    }
    for service_id in services {
        let service_id = *service_id;
        publish(&mut *tx, &Event::Service { service_id }).await?;
    }
    Ok(())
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
