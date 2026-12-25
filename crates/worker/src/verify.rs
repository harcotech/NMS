//! Verifikasi seketika: begitu perangkat melaporkan port putus atau tersambung, baca langsung status port
//! itu dan port di ujung lain jalurnya, tanpa menunggu polling terjadwal.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use nms_shared::events::{CHANNEL, Event, LinkSource, LinkState};
use nms_shared::snmp::{Policy, Session, SnmpError};
use nms_shared::{AppError, credentials};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use time::OffsetDateTime;
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};
use uuid::Uuid;

use crate::correlate::{self, Cause, Link};
use crate::poll::{Poller, Target};
use crate::rules::Rules;
use crate::store;

/// Jaring pengaman untuk perubahan yang ditemukan polling dan event yang hilang.
const SWEEP: Duration = Duration::from_secs(5);
const MAX_PARALLEL: usize = 20;
/// Switch yang ikut mati bersama jalurnya tidak boleh menahan kabar lebih lama dari ini.
const DEADLINE: Duration = Duration::from_secs(4);
const TIMEOUT: Duration = Duration::from_millis(1500);
/// Jeda baca ulang: sisi lain sering menyusul sesaat, dan sebagian switch telat memperbarui statusnya.
const RECHECK: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Subject {
    Link(Uuid),
    /// Port yang bukan bagian dari jalur.
    Port(Uuid),
}

#[derive(Debug, Clone, Copy, Default)]
struct Report {
    /// Port yang dilaporkan dan statusnya menurut laporan itu.
    claim: Option<(Uuid, LinkState)>,
    source: Option<LinkSource>,
    at: Option<OffsetDateTime>,
}

impl Report {
    /// Laporan sisi kedua untuk kejadian yang sama tidak menggeser waktu kejadiannya.
    fn followed_by(self, next: Self) -> Self {
        match (self.claim, next.claim) {
            (Some((_, a)), Some((_, b))) if a == b => Self {
                claim: next.claim,
                ..self
            },
            _ => next,
        }
    }
}

#[derive(Clone)]
struct Verifier {
    poller: Poller,
    slots: Arc<Semaphore>,
}

/// Berjalan sampai dibatalkan.
pub async fn run(poller: Poller) {
    let (sender, mut events) = mpsc::channel(1000);
    // Berhenti bersama fungsi ini.
    let mut listener = JoinSet::new();
    listener.spawn(listen(poller.db.clone(), sender));
    let verifier = Verifier {
        poller,
        slots: Arc::new(Semaphore::new(MAX_PARALLEL)),
    };
    let mut running: HashMap<Subject, mpsc::Sender<Report>> = HashMap::new();
    let mut jobs = JoinSet::new();
    let mut sweep = interval(SWEEP);
    sweep.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let mut wanted: Vec<(Subject, Report)> = Vec::new();
        tokio::select! {
            Some((device, port, report)) = events.recv() => {
                match subjects(&verifier.poller.db, device, port).await {
                    Ok(found) => wanted.extend(found.into_iter().map(|s| (s, report))),
                    Err(error) => tracing::error!(%device, %error, "laporan port gagal diproses"),
                }
            }
            _ = sweep.tick() => match correlate::tend(&verifier.poller.db, &verifier.poller.zone).await {
                // Yang sedang diverifikasi tidak perlu diganggu.
                Ok(stale) => wanted.extend(
                    stale
                        .into_iter()
                        .map(|id| (Subject::Link(id), Report::default()))
                        .filter(|(subject, _)| !running.contains_key(subject)),
                ),
                Err(error) => tracing::error!(%error, "status jalur gagal diperiksa"),
            },
            Some(done) = jobs.join_next() => match done {
                Ok((subject, queue)) => {
                    running.remove(&subject);
                    let mut queue: mpsc::Receiver<Report> = queue;
                    // Laporan yang masuk tepat saat pekerjaan selesai.
                    if let Ok(report) = queue.try_recv() {
                        wanted.push((subject, report));
                    }
                }
                Err(error) => {
                    tracing::error!(%error, "verifikasi berhenti tidak wajar");
                    running.retain(|_, queue| !queue.is_closed());
                }
            },
        }
        for (subject, report) in wanted {
            if let Some(queue) = running.get(&subject) {
                // Penuh berarti pembacaan ulang memang sudah dijadwalkan.
                let _ = queue.try_send(report);
                continue;
            }
            let (sender, queue) = mpsc::channel(4);
            running.insert(subject, sender);
            jobs.spawn(verifier.clone().work(subject, report, queue));
        }
    }
}

type Reported = (Uuid, Option<Uuid>, Report);

async fn listen(db: PgPool, sender: mpsc::Sender<Reported>) {
    loop {
        if let Err(error) = forward(&db, &sender).await {
            tracing::warn!(%error, "LISTEN terputus; mencoba lagi");
        }
        sleep(Duration::from_secs(1)).await;
    }
}

async fn forward(db: &PgPool, sender: &mpsc::Sender<Reported>) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(db).await?;
    listener.listen(CHANNEL).await?;
    loop {
        let message = listener.recv().await?;
        if let Ok(Event::LinkEvent {
            device_id,
            interface_id,
            state,
            source,
            at,
        }) = serde_json::from_str(message.payload())
        {
            let report = Report {
                claim: interface_id.map(|id| (id, state)),
                source: Some(source),
                at: Some(at),
            };
            if sender.try_send((device_id, interface_id, report)).is_err() {
                tracing::error!("antrean verifikasi penuh; menunggu pemeriksaan berkala");
            }
        }
    }
}

/// Port yang tidak dikenali bisa berada di jalur mana pun milik perangkat itu, jadi semuanya diperiksa.
async fn subjects(
    db: &PgPool,
    device: Uuid,
    port: Option<Uuid>,
) -> Result<Vec<Subject>, sqlx::Error> {
    let links: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM network_links
         WHERE enabled AND CASE WHEN $2::uuid IS NULL THEN $1 IN (a_device_id, b_device_id)
                                ELSE $2 IN (a_interface_id, b_interface_id) END",
    )
    .bind(device)
    .bind(port)
    .fetch_all(db)
    .await?;
    if let (true, Some(port)) = (links.is_empty(), port) {
        return Ok(vec![Subject::Port(port)]);
    }
    Ok(links.into_iter().map(Subject::Link).collect())
}

impl Verifier {
    async fn work(
        self,
        subject: Subject,
        first: Report,
        mut queue: mpsc::Receiver<Report>,
    ) -> (Subject, mpsc::Receiver<Report>) {
        let mut report = first;
        loop {
            if let Err(error) = self.settle(subject, &mut report, &mut queue).await {
                tracing::error!(?subject, %error, "verifikasi gagal");
            }
            match queue.try_recv() {
                Ok(next) => report = next,
                Err(_) => return (subject, queue),
            }
        }
    }

    /// Baca sampai laporan perangkat dan statusnya cocok, atau kesempatan habis.
    async fn settle(
        &self,
        subject: Subject,
        report: &mut Report,
        queue: &mut mpsc::Receiver<Report>,
    ) -> Result<(), AppError> {
        for pause in RECHECK.into_iter().map(Some).chain([None]) {
            let first = pause == Some(RECHECK[0]);
            let ports = self.ports(subject).await?;
            self.read(&ports).await;
            let disputed = match report.claim {
                Some((port, state)) => self.disputes(port, state).await?,
                None => false,
            };
            if let Subject::Link(id) = subject {
                let link = Link::find(&self.poller.db, id).await?;
                let hasty = disputed || link.is_some_and(|l| l.is_newly_degraded());
                if !(first && hasty) {
                    let cause = Cause {
                        source: report.source,
                        at: report.at,
                    };
                    correlate::apply(&self.poller.db, &self.poller.zone, id, cause).await?;
                    if !disputed {
                        return Ok(());
                    }
                }
            } else if !disputed {
                return Ok(());
            }
            let Some(pause) = pause else { break };
            if let Ok(Some(next)) = timeout(pause, queue.recv()).await {
                *report = report.followed_by(next);
            }
        }
        Ok(())
    }

    async fn ports(&self, subject: Subject) -> Result<Vec<(Uuid, Uuid)>, sqlx::Error> {
        match subject {
            Subject::Link(id) => Ok(Link::find(&self.poller.db, id)
                .await?
                .map_or_else(Vec::new, |link| link.ports().to_vec())),
            Subject::Port(id) => {
                sqlx::query_as("SELECT device_id, id FROM interfaces WHERE id = $1")
                    .bind(id)
                    .fetch_all(&self.poller.db)
                    .await
            }
        }
    }

    async fn disputes(&self, port: Uuid, claimed: LinkState) -> Result<bool, sqlx::Error> {
        let up: Option<bool> =
            sqlx::query_scalar("SELECT oper_status = 1 FROM interfaces WHERE id = $1")
                .bind(port)
                .fetch_optional(&self.poller.db)
                .await?
                .flatten();
        Ok(up.is_some_and(|up| up != (claimed == LinkState::Up)))
    }

    /// Kedua sisi dibaca bersamaan. Kegagalan satu sisi tidak menghalangi sisi lain.
    async fn read(&self, ports: &[(Uuid, Uuid)]) {
        let one = async |port: &(Uuid, Uuid)| {
            if let Err(error) = self.read_port(port.0, port.1).await {
                tracing::error!(device = %port.0, %error, "port gagal diverifikasi");
            }
        };
        match ports {
            [a, b] => {
                tokio::join!(one(a), one(b));
            }
            _ => {
                for port in ports {
                    one(port).await;
                }
            }
        }
    }

    async fn read_port(&self, device: Uuid, port: Uuid) -> Result<(), AppError> {
        let db = &self.poller.db;
        let Some(target) = Target::find(db, device).await? else {
            return Ok(());
        };
        let index: Option<i32> =
            sqlx::query_scalar("SELECT if_index FROM interfaces WHERE id = $1")
                .bind(port)
                .fetch_optional(db)
                .await?;
        let Some(index) = index else { return Ok(()) };
        let snmp_port = target.endpoint.port()?;
        let access = credentials::load(db, &self.poller.cipher, device).await?;
        let policy = Policy {
            timeout: self.poller.policy.timeout.min(TIMEOUT),
            retries: self.poller.policy.retries.min(1),
        };
        let _slot = self.slots.acquire().await;
        let read_at = OffsetDateTime::now_utc();
        let result = timeout(DEADLINE, async {
            Session::connect(&target.endpoint.hostname_or_ip, snmp_port, &access, policy)
                .await?
                .port_status(&[index])
                .await
        })
        .await
        .unwrap_or(Err(SnmpError::Timeout));
        if let Err(error) = &result {
            tracing::warn!(%device, %error, "perangkat tidak menjawab verifikasi");
        }
        let reading = result
            .ok()
            .and_then(|rows| rows.first().map(|(_, admin, oper)| (*admin, *oper)));
        let rules = Rules::load(db).await?;
        store::save_port(db, &target, &rules, port, reading, read_at).await
    }
}
