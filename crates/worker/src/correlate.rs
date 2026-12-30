//! Status jalur antar-switch dari keadaan kedua portnya, beserta alert dan antrean pesannya.
//!
//! Semua perubahan status lewat `apply`, dalam satu transaksi dan dengan baris jalur terkunci.

use nms_shared::AppError;
use nms_shared::events::{Event, LinkSource, publish};
use nms_shared::timezone::AppTimezone;
use sqlx::postgres::PgRow;
use sqlx::{FromRow, PgConnection, PgPool, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::outbox;

/// Lebih dari sekian perubahan dalam lima menit dianggap flapping.
const MAX_FLIPS: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Up,
    Down,
    Unreachable,
}

impl Side {
    fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Unreachable => "unreachable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Status {
    Up,
    Down,
    Degraded,
    Unknown,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Degraded => "degraded",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Mode {
    BothDownOnly,
    AnySideDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Gangguan dimulai.
    Begin,
    /// Gangguan yang sama memburuk menjadi putus di kedua sisi.
    Worsen,
    /// Kedua sisi pulih.
    End,
    /// Hanya dicatat.
    Note,
}

/// Bila satu sisi putus dan lawannya tidak terjangkau, jalur dianggap putus: switch di ujung sana
/// memang ikut hilang saat jalurnya terputus.
pub fn status(a: Side, b: Side) -> Status {
    match (a, b) {
        (Side::Up, Side::Up) => Status::Up,
        (Side::Down, Side::Up) | (Side::Up, Side::Down) => Status::Degraded,
        (Side::Down, _) | (_, Side::Down) => Status::Down,
        _ => Status::Unknown,
    }
}

/// `faulty`: gangguan sudah berlangsung. Hanya `Up` yang mengakhirinya, jadi satu sisi yang pulih lebih
/// dulu atau perangkat yang sempat hilang tidak menghasilkan pesan tambahan.
pub fn change(mode: Mode, faulty: bool, new: Status) -> Change {
    let fault = new == Status::Down || (new == Status::Degraded && mode == Mode::AnySideDown);
    match (faulty, new) {
        (true, Status::Up) => Change::End,
        (true, Status::Down) => Change::Worsen,
        (false, _) if fault => Change::Begin,
        _ => Change::Note,
    }
}

/// Yang memicu verifikasi.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cause {
    /// `None` berarti ditemukan lewat polling.
    pub source: Option<LinkSource>,
    /// Waktu laporan perangkat diterima.
    pub at: Option<OffsetDateTime>,
}

struct End {
    device_id: Uuid,
    interface_id: Uuid,
    device: String,
    port: String,
    state: Side,
    admin_down: bool,
    rx_dbm: Option<f32>,
    rx_at: Option<OffsetDateTime>,
}

pub struct Link {
    pub id: Uuid,
    name: String,
    pub status: Status,
    mode: Mode,
    pub down_since: Option<OffsetDateTime>,
    last_change: Option<OffsetDateTime>,
    suppressed: bool,
    muted_until: Option<OffsetDateTime>,
    a: End,
    b: End,
}

impl End {
    fn read(row: &PgRow, side: char) -> sqlx::Result<Self> {
        let column = |name: &str| format!("{side}_{name}");
        let reachable: bool = row.try_get(column("reachable").as_str())?;
        let oper: Option<i16> = row.try_get(column("oper").as_str())?;
        let admin: Option<i16> = row.try_get(column("admin").as_str())?;
        // 4 = unknown menurut perangkat itu sendiri.
        let state = match oper {
            _ if !reachable => Side::Unreachable,
            None | Some(4) => Side::Unreachable,
            Some(1) => Side::Up,
            Some(_) => Side::Down,
        };
        Ok(Self {
            device_id: row.try_get(column("device_id").as_str())?,
            interface_id: row.try_get(column("interface_id").as_str())?,
            device: row.try_get(column("device").as_str())?,
            port: row.try_get(column("port").as_str())?,
            state,
            admin_down: admin == Some(2),
            rx_dbm: row.try_get(column("rx").as_str())?,
            rx_at: row.try_get(column("rx_at").as_str())?,
        })
    }

    fn describe(&self, zone: &AppTimezone) -> Result<String, AppError> {
        let state = match self.state {
            Side::Up => "UP",
            Side::Down if self.admin_down => "DOWN (dimatikan di switch)",
            Side::Down => "DOWN",
            Side::Unreachable => "TIDAK TERJANGKAU",
        };
        let mut text = format!("{} | {} | {state}", self.device, self.port);
        // Bisa berasal dari sebelum gangguan, jadi waktunya selalu disebut.
        if let (Some(rx), Some(at)) = (self.rx_dbm, self.rx_at) {
            text += &format!(" | RX terakhir: {rx:.2} dBm ({})", zone.clock(at)?);
        }
        Ok(text)
    }
}

impl<'r> FromRow<'r, PgRow> for Link {
    fn from_row(row: &'r PgRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            status: row.try_get("status")?,
            mode: row.try_get("notify_mode")?,
            down_since: row.try_get("down_since")?,
            last_change: row.try_get("last_state_change_at")?,
            suppressed: row.try_get("suppressed")?,
            muted_until: row.try_get("muted_until")?,
            a: End::read(row, 'a')?,
            b: End::read(row, 'b')?,
        })
    }
}

macro_rules! select_link {
    ($tail:literal) => {
        concat!(
            "SELECT l.id, l.name, l.status, l.notify_mode, l.down_since, l.last_state_change_at,
                    coalesce(l.suppressed_until > now(), false) AS suppressed,
                    nullif(greatest(l.maintenance_until, da.maintenance_until,
                                    db.maintenance_until, now()), now()) AS muted_until,
                    da.id AS a_device_id, ia.id AS a_interface_id, da.name AS a_device,
                    coalesce(ia.if_name, ia.if_descr, '#' || ia.if_index) AS a_port,
                    da.enabled AND da.status = 'up' AND da.consecutive_failures = 0
                        AS a_reachable,
                    ia.oper_status AS a_oper, ia.admin_status AS a_admin,
                    oa.rx_power_dbm AS a_rx, oa.updated_at AS a_rx_at,
                    db.id AS b_device_id, ib.id AS b_interface_id, db.name AS b_device,
                    coalesce(ib.if_name, ib.if_descr, '#' || ib.if_index) AS b_port,
                    db.enabled AND db.status = 'up' AND db.consecutive_failures = 0
                        AS b_reachable,
                    ib.oper_status AS b_oper, ib.admin_status AS b_admin,
                    ob.rx_power_dbm AS b_rx, ob.updated_at AS b_rx_at
             FROM network_links l
             JOIN devices da ON da.id = l.a_device_id
             JOIN devices db ON db.id = l.b_device_id
             JOIN interfaces ia ON ia.id = l.a_interface_id
             JOIN interfaces ib ON ib.id = l.b_interface_id
             LEFT JOIN interface_optics oa ON oa.interface_id = ia.id
             LEFT JOIN interface_optics ob ON ob.interface_id = ib.id
             WHERE l.enabled ",
            $tail
        )
    };
}

impl Link {
    pub async fn find(
        db: impl sqlx::PgExecutor<'_>,
        id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as(select_link!("AND l.id = $1"))
            .bind(id)
            .fetch_optional(db)
            .await
    }

    pub async fn all(db: impl sqlx::PgExecutor<'_>) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as(select_link!("ORDER BY l.id"))
            .fetch_all(db)
            .await
    }

    /// Status menurut pembacaan port terakhir, yang mungkin belum diterapkan.
    pub fn observed(&self) -> Status {
        status(self.a.state, self.b.state)
    }

    /// Satu sisi baru saja putus. Trap sisi lain biasanya menyusul sesaat kemudian.
    pub fn is_newly_degraded(&self) -> bool {
        self.observed() == Status::Degraded
            && self.status != Status::Degraded
            && self.down_since.is_none()
    }

    /// (perangkat, port) kedua sisi.
    pub fn ports(&self) -> [(Uuid, Uuid); 2] {
        [&self.a, &self.b].map(|end| (end.device_id, end.interface_id))
    }

    fn summary(&self) -> &'static str {
        match (self.a.state, self.b.state) {
            (Side::Down, Side::Down) => "kedua sisi terputus",
            (Side::Unreachable, _) | (_, Side::Unreachable) => {
                "satu sisi terputus, sisi lain tidak terjangkau"
            }
            _ => "satu sisi terputus",
        }
    }

    fn label(&self) -> &'static str {
        if self.observed() == Status::Degraded {
            "DEGRADED"
        } else {
            "DOWN"
        }
    }

    fn sides(&self, zone: &AppTimezone) -> Result<String, AppError> {
        Ok(format!(
            "Sisi A: {}\nSisi B: {}",
            self.a.describe(zone)?,
            self.b.describe(zone)?
        ))
    }

    fn fault_text(
        &self,
        zone: &AppTimezone,
        at: OffsetDateTime,
        source: Option<LinkSource>,
    ) -> Result<String, AppError> {
        let label = self.label();
        let origin = match source {
            Some(LinkSource::Trap) => "SNMP Trap + Verifikasi",
            Some(LinkSource::Syslog) => "Syslog + Verifikasi",
            None => "Polling",
        };
        Ok(format!(
            "[{label}] Jalur {}\nStatus: {label} ({})\nWaktu: {}\n{}\nPemicu: {origin}",
            self.name,
            self.summary(),
            zone.date_time(at)?,
            self.sides(zone)?,
        ))
    }

    fn recovery_text(
        &self,
        zone: &AppTimezone,
        since: OffsetDateTime,
        at: OffsetDateTime,
    ) -> Result<String, AppError> {
        Ok(format!(
            "[UP] Jalur {}\nStatus: UP (Pulih)\nWaktu: {}\nDurasi Down: {}\n{}",
            self.name,
            zone.date_time(at)?,
            duration(at - since),
            self.sides(zone)?,
        ))
    }

    /// Alert baru, atau perbarui pesan alert yang masih aktif.
    async fn raise(
        &self,
        tx: &mut PgConnection,
        zone: &AppTimezone,
        rule: &str,
        at: OffsetDateTime,
    ) -> Result<Uuid, AppError> {
        let when = zone.clock(at)?;
        let message = if rule == FLAPPING {
            format!("Jalur {} naik-turun berulang sejak {when}", self.name)
        } else {
            let label = self.label();
            format!(
                "Jalur {} {label} pukul {when} ({})",
                self.name,
                self.summary()
            )
        };
        sqlx::query_scalar(
            "INSERT INTO alerts (device_id, link_id, rule_type, severity, message, dedup_key,
                                 triggered_at)
             VALUES ($1, $2, $3, 'critical', $4, 'link:' || $2 || ':' || $3, $5)
             ON CONFLICT (dedup_key) WHERE status <> 'resolved'
             DO UPDATE SET message = excluded.message
             RETURNING id",
        )
        .bind(self.a.device_id)
        .bind(self.id)
        .bind(rule)
        .bind(message)
        .bind(at)
        .fetch_one(tx)
        .await
        .map_err(Into::into)
    }

    /// Antrekan pesan gangguan yang sedang berlangsung. Aman diulang: tiap pesan hanya masuk sekali.
    async fn announce(
        &self,
        tx: &mut PgConnection,
        zone: &AppTimezone,
        alert: Uuid,
        at: OffsetDateTime,
        source: Option<LinkSource>,
        late: bool,
    ) -> Result<(), AppError> {
        if self.muted_until.is_some() {
            return Ok(());
        }
        let key = format!("alert:{alert}:{}", self.label().to_lowercase());
        let text = self.fault_text(zone, at, source)?;
        if late {
            outbox::queue_late(tx, alert, &key, "critical", &text).await?;
        } else {
            outbox::queue(tx, alert, &key, "critical", &text).await?;
        }
        Ok(())
    }
}

const DOWN: &str = "link_down";
const FLAPPING: &str = "link_flapping";

/// Terapkan pembacaan terakhir kedua port. `false` bila tidak ada yang berubah.
pub async fn apply(
    db: &PgPool,
    zone: &AppTimezone,
    id: Uuid,
    cause: Cause,
) -> Result<bool, AppError> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT FROM network_links WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let Some(link) = Link::find(&mut *tx, id).await? else {
        return Ok(false);
    };
    let new = link.observed();
    if new == link.status {
        return Ok(false);
    }
    let now = OffsetDateTime::now_utc();
    // Laporan lama yang baru sekarang diproses tidak boleh membuat waktu mundur.
    let at = cause
        .at
        .filter(|at| *at <= now && link.last_change.is_none_or(|last| *at > last))
        .unwrap_or(now);
    let change = change(link.mode, link.down_since.is_some(), new);
    let flip = matches!(change, Change::Begin | Change::End);
    let source = match cause.source {
        Some(LinkSource::Trap) => "trap",
        Some(LinkSource::Syslog) => "syslog",
        None => "polling",
    };
    sqlx::query(
        "INSERT INTO network_link_events (link_id, at, status, a_state, b_state, source, flip)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(at)
    .bind(new)
    .bind(link.a.state.as_str())
    .bind(link.b.state.as_str())
    .bind(source)
    .bind(flip)
    .execute(&mut *tx)
    .await?;
    let flips: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM network_link_events
         WHERE link_id = $1 AND flip AND at > now() - interval '5 minutes'",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let flapping = flips > MAX_FLIPS;
    let suppressed = link.suppressed || flapping;
    let since = match change {
        Change::Begin => Some(at),
        Change::End => None,
        _ => link.down_since,
    };
    sqlx::query(
        "UPDATE network_links SET status = $2, last_state_change_at = $3, down_since = $4,
             flap_count_window = $5,
             suppressed_until = CASE WHEN $6 THEN now() + interval '5 minutes'
                                     ELSE suppressed_until END
         WHERE id = $1",
    )
    .bind(id)
    .bind(new)
    .bind(at)
    .bind(since)
    .bind(i32::try_from(flips).unwrap_or(i32::MAX))
    // Tiap goyangan memperpanjang penahanan sampai jalurnya benar-benar tenang.
    .bind(suppressed && flip)
    .execute(&mut *tx)
    .await?;

    let mut alerted = change != Change::Note;
    match (change, link.down_since) {
        (Change::End, Some(began)) => {
            let resolved = resolve(&mut tx, id, DOWN).await?;
            if let Some(alert) = resolved.filter(|_| !suppressed) {
                let text = link.recovery_text(zone, began, at)?;
                let key = format!("alert:{alert}:up");
                outbox::queue_followup(&mut tx, alert, &key, &text, link.muted_until).await?;
            }
        }
        (Change::Begin | Change::Worsen, _) if !suppressed => {
            let began = since.unwrap_or(at);
            let alert = link.raise(&mut tx, zone, DOWN, began).await?;
            link.announce(&mut tx, zone, alert, at, cause.source, false)
                .await?;
        }
        _ => alerted = false,
    }
    if suppressed && !link.suppressed {
        let alert = link.raise(&mut tx, zone, FLAPPING, at).await?;
        alerted = true;
        if link.muted_until.is_none() {
            let text = format!(
                "[FLAPPING DETECTED] Jalur {}\n{flips} perubahan dalam 5 menit. Pesan UP/DOWN ditahan sampai stabil.\nWaktu: {}\n{}",
                link.name,
                zone.date_time(at)?,
                link.sides(zone)?
            );
            let key = format!("alert:{alert}:flapping");
            outbox::queue(&mut tx, alert, &key, "critical", &text).await?;
        }
    }
    if alerted {
        let device_id = link.a.device_id;
        publish(&mut *tx, &Event::Alerts { device_id }).await?;
    }
    let status = new.as_str().to_owned();
    publish(
        &mut *tx,
        &Event::LinkStatus {
            link_id: id,
            status,
        },
    )
    .await?;
    tx.commit().await?;
    tracing::info!(link = %id, from = link.status.as_str(), to = new.as_str(), source, suppressed, "status jalur berubah");
    Ok(true)
}

async fn resolve(tx: &mut PgConnection, link: Uuid, rule: &str) -> Result<Option<Uuid>, AppError> {
    sqlx::query_scalar(
        "UPDATE alerts SET status = 'resolved', resolved_at = now()
         WHERE dedup_key = 'link:' || $1 || ':' || $2 AND status <> 'resolved' RETURNING id",
    )
    .bind(link)
    .bind(rule)
    .fetch_optional(tx)
    .await
    .map_err(Into::into)
}

/// Pekerjaan yang tidak dipicu perubahan port: jalur yang dimatikan atau dihapus, flapping yang sudah
/// tenang, dan maintenance yang berakhir. Mengembalikan jalur yang statusnya belum sesuai pembacaan port.
pub async fn tend(db: &PgPool, zone: &AppTimezone) -> Result<Vec<Uuid>, AppError> {
    let mut tx = db.begin().await?;
    // Dicatat juga di riwayat: selama dimatikan jalurnya tidak dipantau, bukan tetap di status terakhirnya.
    sqlx::query(
        "WITH off AS (
             UPDATE network_links SET status = 'unknown', last_state_change_at = now(),
                 down_since = NULL, suppressed_until = NULL
             WHERE NOT enabled AND (status <> 'unknown' OR down_since IS NOT NULL) RETURNING id)
         INSERT INTO network_link_events (link_id, at, status, a_state, b_state, source, flip)
         SELECT off.id, now(), 'unknown', last.a_state, last.b_state, 'polling', false
         FROM off CROSS JOIN LATERAL (
             SELECT status, a_state, b_state FROM network_link_events
             WHERE link_id = off.id ORDER BY at DESC, id DESC LIMIT 1) last
         WHERE last.status <> 'unknown'",
    )
    .execute(&mut *tx)
    .await?;
    let orphans: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE alerts a SET status = 'resolved', resolved_at = now()
         WHERE a.rule_type = $1 AND a.status <> 'resolved' AND NOT EXISTS (
             SELECT FROM network_links l
             WHERE l.id = a.link_id AND l.enabled AND l.down_since IS NOT NULL)
         RETURNING a.device_id",
    )
    .bind(DOWN)
    .fetch_all(&mut *tx)
    .await?;
    let calm: Vec<(Uuid, Uuid, Option<Uuid>)> = sqlx::query_as(
        "UPDATE alerts a SET status = 'resolved', resolved_at = now()
         WHERE a.rule_type = $1 AND a.status <> 'resolved' AND NOT EXISTS (
             SELECT FROM network_links l
             WHERE l.id = a.link_id AND l.enabled AND l.suppressed_until > now())
         RETURNING a.id, a.device_id, a.link_id",
    )
    .bind(FLAPPING)
    .fetch_all(&mut *tx)
    .await?;
    let now = OffsetDateTime::now_utc();
    for (alert, _, link) in &calm {
        let Some(id) = link else { continue };
        let Some(link) = Link::find(&mut *tx, *id).await? else {
            continue;
        };
        let state = link.status.as_str().to_uppercase();
        let text = format!(
            "[STABIL] Jalur {}\nStatus sekarang: {state}\nWaktu: {}\n{}",
            link.name,
            zone.date_time(now)?,
            link.sides(zone)?
        );
        let key = format!("alert:{alert}:stable");
        outbox::queue_followup(&mut tx, *alert, &key, &text, link.muted_until).await?;
        // Berhenti goyang dalam keadaan putus: sekarang menjadi gangguan biasa.
        if let Some(since) = link.down_since {
            link.raise(&mut tx, zone, DOWN, since).await?;
        }
    }
    for device_id in orphans.into_iter().chain(calm.iter().map(|c| c.1)) {
        publish(&mut *tx, &Event::Alerts { device_id }).await?;
    }
    let mut stale = Vec::new();
    for link in Link::all(&mut *tx).await? {
        if link.observed() != link.status {
            stale.push(link.id);
        } else if let Some(since) = link.down_since
            && !link.suppressed
        {
            // Yang sudah diakui sebelum maintenance berakhir tidak perlu dikabarkan lagi.
            let alert: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM alerts
                 WHERE dedup_key = 'link:' || $1 || ':' || $2 AND status = 'open'",
            )
            .bind(link.id)
            .bind(DOWN)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(alert) = alert
                && matches!(link.status, Status::Down | Status::Degraded)
                && !outbox::has(&mut tx, alert).await?
            {
                link.announce(&mut tx, zone, alert, since, None, true)
                    .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(stale)
}

/// `5m 26d`, `1j 0m 3d` (jam, menit, detik).
pub(crate) fn duration(span: time::Duration) -> String {
    let seconds = span.whole_seconds().max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}j {minutes}m {seconds}d")
    } else {
        format!("{minutes}m {seconds}d")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_covers_every_pair_of_sides() {
        use Side::{Down, Unreachable, Up};
        for (a, b, expected) in [
            (Up, Up, Status::Up),
            (Down, Down, Status::Down),
            (Down, Up, Status::Degraded),
            (Down, Unreachable, Status::Down),
            (Up, Unreachable, Status::Unknown),
            (Unreachable, Unreachable, Status::Unknown),
        ] {
            assert_eq!(status(a, b), expected, "{a:?} {b:?}");
            assert_eq!(status(b, a), expected, "{b:?} {a:?}");
        }
    }

    #[test]
    fn an_outage_begins_once_and_ends_only_when_both_sides_are_up() {
        use Status::{Degraded, Down, Unknown, Up};
        let run = |mode, states: &[Status]| {
            let mut faulty = false;
            states
                .iter()
                .map(|new| {
                    let change = change(mode, faulty, *new);
                    match change {
                        Change::Begin => faulty = true,
                        Change::End => faulty = false,
                        _ => {}
                    }
                    change
                })
                .collect::<Vec<_>>()
        };
        use Change::{Begin, End, Note, Worsen};
        let states = [Degraded, Down, Degraded, Unknown, Up, Unknown, Up];
        assert_eq!(
            run(Mode::AnySideDown, &states),
            [Begin, Worsen, Note, Note, End, Note, Note]
        );
        assert_eq!(
            run(Mode::BothDownOnly, &states),
            [Note, Begin, Note, Note, End, Note, Note]
        );
        assert_eq!(run(Mode::BothDownOnly, &[Degraded, Up]), [Note, Note]);
    }

    #[test]
    fn durations_are_readable() {
        assert_eq!(duration(time::Duration::seconds(326)), "5m 26d");
        assert_eq!(duration(time::Duration::seconds(3603)), "1j 0m 3d");
        assert_eq!(duration(time::Duration::seconds(-5)), "0m 0d");
    }
}
