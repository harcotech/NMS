//! Netwatch di MikroTik: tujuan seperti 8.8.8.8 diperiksa dari sisi router, lalu hasilnya dibaca lewat SNMP.
//! Yang dipantau disimpan sebagai layanan berjenis `netwatch`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nms_shared::events::{Event, publish};
use nms_shared::snmp::netwatch::{Kind, Netwatch, Status};
use nms_shared::snmp::{Session, SnmpError};
use nms_shared::timezone::AppTimezone;
use nms_shared::{AppError, credentials};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};
use uuid::Uuid;

use crate::poll::{Endpoint, Poller};
use crate::services::{self, Current, Origin, Sample};

/// Seberapa cepat perubahan perangkat dari web mulai berlaku.
const RELOAD: Duration = Duration::from_secs(5);
/// Sama dengan interval bawaan Netwatch.
const READ_EVERY: Duration = Duration::from_secs(10);
/// Selama belum ada yang dipantau; hanya supaya daftarnya bisa dipilih di web.
const LIST_EVERY: Duration = Duration::from_secs(15);
const DEADLINE: Duration = Duration::from_secs(20);
const MAX_PARALLEL: usize = 20;
/// Riwayat cukup dari setiap bacaan kedua. Perubahan status selalu langsung disimpan.
const RECORD_EVERY: Duration = Duration::from_secs(15);
/// Paling lama menunggu pemeriksaan berikutnya untuk memastikan gangguan.
const CONFIRM_WITHIN: Duration = Duration::from_secs(15);
/// Tanpa hasil selama ini, status `up` tidak bisa dipercaya lagi.
const STALE: Duration = Duration::from_secs(60);
/// Netwatch menunggu 5 menit setelah router menyala, jadi gangguan baru ditutup jauh sesudahnya.
const GONE: Duration = Duration::from_secs(600);

const UNREACHABLE: &str = "MikroTik tidak menjawab SNMP";
const MISSING: &str = "Netwatch ini tidak ada di MikroTik";
const AMBIGUOUS: &str = "ada beberapa Netwatch dengan nama ini di MikroTik; beri nama berbeda";
const IDLE: &str = "Netwatch ini dimatikan, atau MikroTik baru menyala";

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Router {
    pub id: Uuid,
    pub name: String,
    #[sqlx(flatten)]
    pub endpoint: Endpoint,
}

/// MikroTik, dan perangkat lain yang terlanjur punya Netwatch terpantau.
pub async fn routers(db: &PgPool) -> Result<Vec<Router>, AppError> {
    sqlx::query_as(
        "SELECT d.id, d.name, d.hostname_or_ip, d.snmp_port, c.updated_at AS credentials_updated_at
         FROM devices d JOIN device_snmp_credentials c ON c.device_id = d.id
         WHERE d.enabled
           AND (d.sys_object_id = '1.3.6.1.4.1.14988' OR d.sys_object_id LIKE '1.3.6.1.4.1.14988.%'
                OR EXISTS (SELECT FROM services s WHERE s.device_id = d.id))",
    )
    .fetch_all(db)
    .await
    .map_err(Into::into)
}

/// Berjalan sampai dibatalkan. Tiap router dibaca task-nya sendiri, jadi yang lambat tidak menahan yang lain.
pub async fn run(poller: Poller) {
    let slots = Arc::new(Semaphore::new(MAX_PARALLEL));
    let mut tasks = JoinSet::new();
    let mut running: HashMap<Uuid, (Router, AbortHandle)> = HashMap::new();
    let mut reload = interval(RELOAD);
    reload.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        reload.tick().await;
        while let Some(done) = tasks.try_join_next() {
            if let Err(error) = done
                && !error.is_cancelled()
            {
                tracing::error!(%error, "pembacaan Netwatch berhenti tidak wajar");
            }
        }
        let mut wanted: HashMap<Uuid, Router> = match routers(&poller.db).await {
            Ok(list) => list.into_iter().map(|r| (r.id, r)).collect(),
            Err(error) => {
                tracing::error!(%error, "daftar MikroTik gagal dimuat");
                continue;
            }
        };
        running.retain(|id, (router, task)| {
            let keep = !task.is_finished() && wanted.get(id) == Some(router);
            if keep {
                wanted.remove(id);
            } else {
                task.abort();
            }
            keep
        });
        for (id, router) in wanted {
            let watch = watch(poller.clone(), router.clone(), Arc::clone(&slots));
            running.insert(id, (router, tasks.spawn(watch)));
        }
    }
}

async fn watch(poller: Poller, router: Router, slots: Arc<Semaphore>) {
    let mut session = None;
    let mut memory = Memory::default();
    let mut answered = true;
    loop {
        let start = Instant::now();
        let done = async {
            let at = OffsetDateTime::now_utc();
            let rows = {
                let _slot = slots.acquire().await;
                read(&poller, &router, &mut session).await?
            };
            // Sekali per gangguan; perangkat yang mati sudah dicatat dan dikabarkan polling.
            if let Err(error) = &rows
                && answered
            {
                tracing::warn!(device = %router.id, %error, "Netwatch gagal dibaca");
            }
            answered = rows.is_ok();
            let rows = rows.ok();
            save(&poller.db, &poller.zone, &router, at, rows, &mut memory).await
        };
        let period = match done.await {
            Ok(true) => READ_EVERY,
            Ok(false) => LIST_EVERY,
            Err(error) => {
                tracing::error!(device = %router.id, %error, "hasil Netwatch gagal disimpan");
                LIST_EVERY
            }
        };
        sleep(period.saturating_sub(start.elapsed())).await;
    }
}

/// Galat luar: masalah di NMS sendiri. Galat dalam: router tidak bisa dibaca.
async fn read(
    poller: &Poller,
    router: &Router,
    session: &mut Option<Session>,
) -> Result<Result<Vec<Netwatch>, SnmpError>, AppError> {
    let port = router.endpoint.port()?;
    let secret = match session {
        Some(_) => None,
        None => Some(credentials::load(&poller.db, &poller.cipher, router.id).await?),
    };
    let work = async {
        let open = match (session.take(), secret) {
            (Some(open), _) => open,
            (None, Some(secret)) => {
                let host = &router.endpoint.hostname_or_ip;
                Session::connect(host, port, &secret, poller.policy).await?
            }
            (None, None) => return Err(SnmpError::Protocol("sesi tidak ada".into())),
        };
        let rows = open.netwatch().await?;
        *session = Some(open);
        Ok(rows)
    };
    Ok(timeout(DEADLINE, work)
        .await
        .unwrap_or(Err(SnmpError::Timeout)))
}

/// Yang perlu diingat di antara dua bacaan, per layanan.
#[derive(Debug, Default)]
pub struct Memory(HashMap<Uuid, Seen>);

#[derive(Debug, Default)]
struct Seen {
    /// Nomor pemeriksaan router yang terakhir disimpan, dan kapan.
    recorded: Option<(u32, Instant)>,
    /// Pemeriksaan pertama yang gagal, selama belum dipastikan.
    doubt: Option<(u32, Instant)>,
    /// Sejak kapan tidak ada hasil.
    silent: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Nothing,
    Record,
    /// Belum pernah ada hasil: cukup tulis sebabnya.
    Explain,
    /// Statusnya tidak bisa dipercaya lagi.
    Forget,
    /// Gangguannya tidak akan pernah pulih sendiri.
    Close,
}

impl Seen {
    fn decide(
        &mut self,
        status: &str,
        found: Result<&Netwatch, &'static str>,
        now: Instant,
    ) -> Action {
        let reason = match found {
            Ok(row) => {
                // Ping mengirim beberapa paket sekaligus. Jenis lain hanya mencoba sekali, jadi satu paket yang
                // hilang sudah membuatnya down.
                if row.status == Status::Down && status != "down" && row.kind != Kind::Icmp {
                    let (tests, since) = *self.doubt.get_or_insert((row.tests, now));
                    if tests == row.tests && now.duration_since(since) < CONFIRM_WITHIN {
                        return Action::Nothing;
                    }
                } else {
                    self.doubt = None;
                }
                let changed = row.status.as_str() != status;
                let fresh = self.recorded.is_none_or(|(tests, at)| {
                    tests != row.tests && now.duration_since(at) >= RECORD_EVERY
                });
                return if changed || fresh || self.silent.take().is_some() {
                    *self = Self {
                        recorded: Some((row.tests, now)),
                        ..Self::default()
                    };
                    Action::Record
                } else {
                    Action::Nothing
                };
            }
            Err(reason) => reason,
        };
        let silence = now.duration_since(*self.silent.get_or_insert(now));
        match status {
            "up" if silence >= STALE => Action::Forget,
            // Router yang tidak terjangkau bisa saja masih melihat gangguan yang sama.
            "down" if silence >= GONE && reason != UNREACHABLE => Action::Close,
            "up" | "down" => Action::Nothing,
            _ => Action::Explain,
        }
    }
}

/// `rows` kosong berarti router tidak menjawab. `true` bila ada yang dipantau di router ini.
pub async fn save(
    db: &PgPool,
    zone: &AppTimezone,
    router: &Router,
    at: OffsetDateTime,
    rows: Option<Vec<Netwatch>>,
    memory: &mut Memory,
) -> Result<bool, AppError> {
    let found = rows.map(|rows| {
        let mut found: BTreeMap<String, Vec<Netwatch>> = BTreeMap::new();
        for row in rows {
            found.entry(row.key()).or_default().push(row);
        }
        found
    });
    let mut tx = db.begin().await?;
    if let Some(found) = &found {
        list(&mut tx, router.id, found).await?;
    }
    let muted_until: Option<Option<OffsetDateTime>> = sqlx::query_scalar(
        "SELECT CASE WHEN maintenance_until > now() THEN maintenance_until END
         FROM devices WHERE id = $1 AND enabled",
    )
    .bind(router.id)
    .fetch_optional(&mut *tx)
    .await?;
    // Baru saja dihapus atau dimatikan.
    let Some(muted_until) = muted_until else {
        return Ok(false);
    };
    let watched = services::watched(&mut tx, router.id).await?;
    memory
        .0
        .retain(|id, _| watched.iter().any(|w| w.target.id == *id));
    let verdicts: Vec<(&Current, Result<&Netwatch, &'static str>)> = watched
        .iter()
        .map(|w| (w, judge(found.as_ref(), &w.target.target)))
        .collect();
    let failing = |found: &Result<&Netwatch, _>| found.is_ok_and(|n| n.status == Status::Down);
    let origin = Origin {
        device: &router.name,
        down: verdicts.iter().filter(|(_, found)| failing(found)).count(),
        total: watched.len(),
        muted_until,
    };
    let now = Instant::now();
    for (current, found) in verdicts {
        let service_id = current.target.id;
        let seen = memory.0.entry(service_id).or_default();
        let action = seen.decide(&current.status, found, now);
        if current.status == "down"
            && muted_until.is_none()
            && let Ok(row) = found
            && row.status == Status::Down
        {
            let error = row.failure();
            services::announce(&mut tx, zone, &current.target, &error, &origin).await?;
        }
        match (action, found) {
            (Action::Record, Ok(row)) => {
                let sample = Sample {
                    error: (row.status == Status::Down).then(|| row.failure()),
                    latency_ms: row.latency_ms,
                    loss_percent: row.loss_percent,
                    cert_expires_at: None,
                };
                services::apply(&mut tx, zone, current, at, sample, Some(&origin)).await?;
            }
            (Action::Explain | Action::Forget | Action::Close, Err(reason)) => {
                if action == Action::Close {
                    let reason = format!("Tidak dipantau lagi: {reason}.");
                    services::release(&mut tx, zone, &[service_id], &reason).await?;
                }
                if action == Action::Explain && current.last_error.as_deref() == Some(reason) {
                    continue;
                }
                sqlx::query(
                    "UPDATE services SET status = 'unknown', status_since = NULL, last_error = $2
                     WHERE id = $1",
                )
                .bind(service_id)
                .bind(reason)
                .execute(&mut *tx)
                .await?;
                publish(&mut *tx, &Event::Service { service_id }).await?;
            }
            _ => {}
        }
    }
    tx.commit().await?;
    Ok(!watched.is_empty())
}

fn judge<'a>(
    found: Option<&'a BTreeMap<String, Vec<Netwatch>>>,
    key: &str,
) -> Result<&'a Netwatch, &'static str> {
    match found.ok_or(UNREACHABLE)?.get(key).map(Vec::as_slice) {
        None | Some([]) => Err(MISSING),
        Some([row]) if row.status == Status::Unknown => Err(IDLE),
        Some([row]) => Ok(row),
        Some(_) => Err(AMBIGUOUS),
    }
}

/// Samakan daftar pilihan di web dengan isi router. Baris yang tidak berubah tidak ditulis ulang.
async fn list(
    tx: &mut PgConnection,
    device_id: Uuid,
    found: &BTreeMap<String, Vec<Netwatch>>,
) -> Result<(), AppError> {
    let mut keys = Vec::new();
    let mut kinds = Vec::new();
    let mut hosts = Vec::new();
    let mut states = Vec::new();
    let mut copies = Vec::new();
    for (key, rows) in found {
        let Some(row) = rows.first() else { continue };
        keys.push(key.as_str());
        kinds.push(row.kind.as_str());
        hosts.push(row.host.as_str());
        states.push(row.status.as_str());
        copies.push(i32::try_from(rows.len()).unwrap_or(i32::MAX));
    }
    sqlx::query("DELETE FROM netwatch_probes WHERE device_id = $1 AND key <> ALL($2)")
        .bind(device_id)
        .bind(&keys)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO netwatch_probes AS p (device_id, key, kind, host, status, copies)
         SELECT $1, * FROM unnest($2::text[], $3::text[], $4::text[], $5::text[], $6::int[])
         ON CONFLICT (device_id, key) DO UPDATE
         SET kind = excluded.kind, host = excluded.host, status = excluded.status,
             copies = excluded.copies
         WHERE (p.kind, p.host, p.status, p.copies)
               IS DISTINCT FROM (excluded.kind, excluded.host, excluded.status, excluded.copies)",
    )
    .bind(device_id)
    .bind(&keys)
    .bind(&kinds)
    .bind(&hosts)
    .bind(&states)
    .bind(&copies)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(status: Status, tests: u32) -> Netwatch {
        Netwatch {
            name: Some("Google DNS".into()),
            host: "8.8.8.8".into(),
            kind: Kind::Icmp,
            status,
            tests,
            loss_percent: Some(0.0),
            latency_ms: Some(18.0),
            http_status: None,
        }
    }

    #[test]
    fn changes_are_saved_at_once_and_the_rest_every_second_read() {
        let start = Instant::now();
        let mut seen = Seen::default();
        let mut at = |status: &str, row: &Netwatch, seconds| {
            seen.decide(status, Ok(row), start + Duration::from_secs(seconds))
        };
        assert_eq!(at("unknown", &row(Status::Up, 1), 0), Action::Record);
        assert_eq!(at("up", &row(Status::Up, 2), 10), Action::Nothing);
        assert_eq!(at("up", &row(Status::Up, 3), 20), Action::Record);
        // Pemeriksaan yang sama tidak dihitung dua kali, selama apa pun.
        assert_eq!(at("up", &row(Status::Up, 3), 90), Action::Nothing);
        assert_eq!(at("up", &row(Status::Down, 4), 91), Action::Record);
        // Router mulai ulang: hitungannya mulai dari awal.
        assert_eq!(at("down", &row(Status::Down, 1), 120), Action::Record);
    }

    #[test]
    fn a_single_failed_try_is_checked_again() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let dns = |status, tests| Netwatch {
            kind: Kind::Dns,
            ..row(status, tests)
        };
        let mut seen = Seen::default();
        let mut at =
            |status: &str, row: &Netwatch, seconds| seen.decide(status, Ok(row), after(seconds));
        assert_eq!(at("up", &dns(Status::Up, 1), 0), Action::Record);
        assert_eq!(at("up", &dns(Status::Down, 2), 10), Action::Nothing);
        assert_eq!(at("up", &dns(Status::Up, 3), 20), Action::Record);
        // Gagal dua kali berturut-turut.
        assert_eq!(at("up", &dns(Status::Down, 4), 30), Action::Nothing);
        assert_eq!(at("up", &dns(Status::Down, 5), 40), Action::Record);
        assert_eq!(at("down", &dns(Status::Down, 6), 50), Action::Nothing);
        assert_eq!(at("down", &dns(Status::Up, 7), 60), Action::Record);
        // Intervalnya panjang di router: tidak ditunggu.
        assert_eq!(at("up", &dns(Status::Down, 8), 70), Action::Nothing);
        assert_eq!(at("up", &dns(Status::Down, 8), 80), Action::Nothing);
        assert_eq!(at("up", &dns(Status::Down, 8), 90), Action::Record);
    }

    #[test]
    fn missing_results_are_not_an_outage() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut seen = Seen::default();
        assert_eq!(seen.decide("up", Err(IDLE), start), Action::Nothing);
        assert_eq!(seen.decide("up", Err(IDLE), after(59)), Action::Nothing);
        assert_eq!(seen.decide("up", Err(IDLE), after(60)), Action::Forget);
        assert_eq!(
            seen.decide("unknown", Err(IDLE), after(70)),
            Action::Explain
        );
        assert_eq!(
            seen.decide("up", Ok(&row(Status::Up, 1)), after(80)),
            Action::Record
        );
        assert_eq!(seen.decide("up", Err(IDLE), after(90)), Action::Nothing);

        let mut seen = Seen::default();
        assert_eq!(seen.decide("down", Err(IDLE), start), Action::Nothing);
        // Lebih lama dari jeda 5 menit setelah router menyala.
        assert_eq!(seen.decide("down", Err(IDLE), after(400)), Action::Nothing);
        assert_eq!(seen.decide("down", Err(IDLE), after(600)), Action::Close);
        assert_eq!(
            seen.decide("down", Err(UNREACHABLE), after(9000)),
            Action::Nothing
        );
    }

    #[test]
    fn a_shared_name_is_not_guessed() {
        let rows = |list: Vec<Netwatch>| Some(BTreeMap::from([("Google DNS".to_owned(), list)]));
        let two = rows(vec![row(Status::Up, 1), row(Status::Down, 1)]);
        assert_eq!(judge(two.as_ref(), "Google DNS"), Err(AMBIGUOUS));
        assert_eq!(judge(two.as_ref(), "Meta"), Err(MISSING));
        assert_eq!(judge(None, "Meta"), Err(UNREACHABLE));
        let idle = rows(vec![row(Status::Unknown, 0)]);
        assert_eq!(judge(idle.as_ref(), "Google DNS"), Err(IDLE));
    }
}
