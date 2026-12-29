//! Penjadwal: satu task per polling yang berjalan, jumlahnya dibatasi `limit`.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use sqlx::PgPool;
use tokio::task::{Id, JoinSet};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout};
use uuid::Uuid;

use crate::poll::{DeviceState, Poller, Target};
use crate::rules::Rules;

/// Seberapa cepat perubahan perangkat dan aturan dari API mulai berlaku.
const RELOAD: Duration = Duration::from_secs(5);
/// Mulai lebih lambat dari ini dicatat, supaya bisa dibedakan dari gangguan jaringan.
const LATE: Duration = Duration::from_secs(5);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(8);

struct Slot {
    target: Target,
    due: Instant,
    /// Kosong selama polling berjalan, jadi satu perangkat tidak pernah dipoll dobel.
    state: Option<DeviceState>,
}

pub async fn run(
    poller: Poller,
    limit: usize,
    heartbeat: Option<PathBuf>,
    shutdown: impl Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    let mut slots: HashMap<Uuid, Slot> = HashMap::new();
    let mut rules = Arc::new(Rules::default());
    let mut running: JoinSet<DeviceState> = JoinSet::new();
    let mut owners: HashMap<Id, Uuid> = HashMap::new();
    let mut reload = interval(RELOAD);
    reload.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let free = limit.saturating_sub(running.len());
        start_due(&poller, &rules, &mut slots, &mut running, &mut owners, free);
        // Bila semua slot terpakai, tunggu ada yang selesai dulu.
        let next = (running.len() < limit)
            .then(|| {
                slots
                    .values()
                    .filter(|s| s.state.is_some())
                    .map(|s| s.due)
                    .min()
            })
            .flatten();
        tokio::select! {
            () = &mut shutdown => break,
            _ = reload.tick() => match load(&poller.db).await {
                Ok((targets, fresh)) => {
                    rules = Arc::new(fresh);
                    merge(&mut slots, targets);
                    if let Err(error) = beat(&poller.db, slots.len(), running.len()).await {
                        tracing::error!(%error, "tanda hidup gagal disimpan");
                    }
                    if let Some(path) = &heartbeat
                        && let Err(error) = tokio::fs::write(path, []).await
                    {
                        tracing::error!(%error, "tanda hidup gagal ditulis");
                    }
                }
                Err(error) => tracing::error!(%error, "daftar perangkat gagal dimuat"),
            },
            Some(done) = running.join_next_with_id() => {
                let (task, state) = match done {
                    Ok((task, state)) => (task, state),
                    Err(error) => {
                        tracing::error!(%error, "task polling berhenti tidak wajar");
                        (error.id(), DeviceState::default())
                    }
                };
                if let Some(slot) = owners.remove(&task).and_then(|id| slots.get_mut(&id)) {
                    slot.state = Some(state);
                }
            }
            () = sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => {}
        }
    }
    let drain = async { while running.join_next().await.is_some() {} };
    if timeout(SHUTDOWN_GRACE, drain).await.is_err() {
        tracing::warn!("polling yang belum selesai dibatalkan");
    }
}

/// Untuk status sistem di dashboard; file `heartbeat` hanya untuk healthcheck container.
async fn beat(db: &sqlx::PgPool, devices: usize, polling: usize) -> Result<(), sqlx::Error> {
    let details = serde_json::json!({"devices": devices, "polling": polling});
    sqlx::query(
        "INSERT INTO system_heartbeats (component, status, details_json)
         VALUES ('worker', 'ok', $1::jsonb)
         ON CONFLICT (component) DO UPDATE SET status = excluded.status,
             last_heartbeat_at = now(), details_json = excluded.details_json",
    )
    .bind(details.to_string())
    .execute(db)
    .await
    .map(drop)
}

fn start_due(
    poller: &Poller,
    rules: &Arc<Rules>,
    slots: &mut HashMap<Uuid, Slot>,
    running: &mut JoinSet<DeviceState>,
    owners: &mut HashMap<Id, Uuid>,
    free: usize,
) {
    let now = Instant::now();
    let mut due: Vec<&mut Slot> = slots
        .values_mut()
        .filter(|s| s.state.is_some() && s.due <= now)
        .collect();
    // Yang paling lama menunggu didahulukan, supaya tidak ada yang terus tersisih.
    due.sort_by_key(|s| s.due);
    for slot in due.into_iter().take(free) {
        let Some(mut state) = slot.state.take() else {
            continue;
        };
        let late = now - slot.due;
        if late > LATE {
            tracing::warn!(
                device = %slot.target.id, late_ms = late.as_millis(), running = running.len(),
                "polling terlambat dimulai: slot polling penuh, atau polling sebelumnya terlalu lama"
            );
        }
        slot.due = next_due(slot.due, now, slot.target.interval());
        let (poller, target, rules) = (poller.clone(), slot.target.clone(), Arc::clone(rules));
        let task = running.spawn(async move {
            poller.poll(&target, &mut state, &rules).await;
            state
        });
        owners.insert(task.id(), slot.target.id);
    }
}

/// Jadwal berikutnya tetap pada kelipatan interval dari jadwal pertama, seberapa pun terlambatnya polling ini.
/// Yang jaraknya kurang dari seperempat interval dilewati, supaya laju tidak dihitung dari jeda yang terlalu pendek.
pub(crate) fn next_due(due: Instant, now: Instant, period: Duration) -> Instant {
    let mut next = due + period;
    while next < now + period / 4 {
        next += period;
    }
    next
}

fn merge(slots: &mut HashMap<Uuid, Slot>, targets: Vec<Target>) {
    let mut old = std::mem::take(slots);
    for target in targets {
        let slot = match old.remove(&target.id) {
            Some(mut slot) => {
                // Tujuan baru langsung dipoll; interval yang diperpendek juga langsung berlaku.
                if slot.target.endpoint != target.endpoint {
                    slot.due = Instant::now();
                }
                if slot.target.poll_interval_sec != target.poll_interval_sec {
                    slot.due = slot.due.min(Instant::now() + target.interval());
                }
                slot.target = target;
                slot
            }
            None => Slot {
                target,
                due: Instant::now(),
                state: Some(DeviceState::default()),
            },
        };
        slots.insert(slot.target.id, slot);
    }
}

async fn load(db: &PgPool) -> Result<(Vec<Target>, Rules), AppError> {
    release_disabled(db).await?;
    Ok((Target::all(db).await?, Rules::load(db).await?))
}

/// Perangkat yang dimatikan tidak dipoll lagi, jadi status dan alert-nya tidak boleh menggantung.
async fn release_disabled(db: &PgPool) -> Result<(), AppError> {
    let mut tx = db.begin().await?;
    let devices: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE devices SET status = 'unknown', consecutive_failures = 0
         WHERE NOT enabled AND status <> 'unknown' RETURNING id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let resolved: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE alerts a SET status = 'resolved', resolved_at = now()
         FROM devices d WHERE d.id = a.device_id AND NOT d.enabled AND a.status <> 'resolved'
         RETURNING a.device_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for device_id in devices {
        let status = "unknown".to_owned();
        publish(&mut *tx, &Event::DeviceStatus { device_id, status }).await?;
    }
    for device_id in resolved {
        publish(&mut *tx, &Event::Alerts { device_id }).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, next_due};

    const MINUTE: Duration = Duration::from_secs(60);

    /// Jarak antar-awal polling bila polling ke-n dimulai `late[n]` detik setelah jadwalnya.
    fn gaps(late: &[u64]) -> Vec<u64> {
        let mut due = Instant::now();
        let mut starts = Vec::new();
        for late in late {
            let now = due + Duration::from_secs(*late);
            starts.push(now);
            due = next_due(due, now, MINUTE);
        }
        starts.windows(2).map(|w| (w[1] - w[0]).as_secs()).collect()
    }

    #[test]
    fn small_delays_do_not_accumulate() {
        let start = Instant::now();
        let mut due = start;
        for turn in 0..1440 {
            due = next_due(due, due + Duration::from_millis(turn % 5000), MINUTE);
        }
        assert_eq!(due - start, MINUTE * 1440);
    }

    #[test]
    fn one_delay_neither_shifts_nor_skips_a_minute() {
        assert_eq!(gaps(&[0, 5, 0, 0]), [65, 55, 60]);
        assert_eq!(gaps(&[0, 40, 0, 0]), [100, 20, 60]);
        // Terlambat 50 detik: 10 detik lagi terlalu dekat, jadi lanjut 70 detik kemudian.
        assert_eq!(gaps(&[0, 50, 0, 0]), [110, 70, 60]);
    }

    #[test]
    fn a_long_stall_does_not_cause_a_burst() {
        assert_eq!(gaps(&[0, 600, 0, 0]), [660, 60, 60]);
    }
}
