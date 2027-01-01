//! Mematikan dan menyalakan port MikroTik untuk pengukuran OTDR, atas perintah dari API.
//!
//! Yang menyalakan port lagi adalah RouterOS sendiri. Di sini hanya dicatat kapan port benar-benar kembali, dan
//! dicoba sekali lagi dari NMS bila belum.

use std::time::Duration;

use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::otdr::{CHANNEL, Command, Keys, MINUTES};
use nms_shared::snmp::{Credentials, Session, SnmpError};
use nms_shared::{credentials, vpn};
use sqlx::PgConnection;
use sqlx::postgres::PgListener;
use time::OffsetDateTime;
use tokio::time::{MissedTickBehavior, interval, sleep};
use uuid::Uuid;

use crate::poll::Poller;

/// Perintah yang lebih tua tidak dijalankan: pengguna sudah diberi tahu bahwa worker tidak menjawab, dan port
/// tidak boleh mati tiba-tiba sesudahnya.
const FRESH_SECONDS: i32 = 15;
const SWEEP: Duration = Duration::from_secs(15);
const DOWN: i16 = 2;
const UP: i16 = 1;

#[derive(sqlx::FromRow)]
struct Cut {
    id: Uuid,
    interface_id: Uuid,
    command: Command,
    off_at: Option<OffsetDateTime>,
    device_id: Uuid,
    device: String,
    hostname_or_ip: String,
    snmp_port: i32,
    if_index: i32,
    port: String,
    if_name: Option<String>,
    allowed: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Done,
    /// Perintah terkirim, lalu perangkatnya tidak menjawab lagi.
    Unconfirmed,
    Failed(String),
}

fn failed(reason: &str) -> Outcome {
    Outcome::Failed(reason.into())
}

/// Berjalan sampai dibatalkan.
pub async fn run(poller: Poller) {
    let commands = async {
        loop {
            if let Err(error) = listen(&poller).await {
                tracing::warn!(%error, "LISTEN perintah OTDR terputus; mencoba lagi");
            }
            sleep(Duration::from_secs(2)).await;
        }
    };
    tokio::join!(commands, watch(&poller));
}

async fn listen(poller: &Poller) -> Result<(), AppError> {
    let mut listener = PgListener::connect_with(&poller.db).await?;
    listener.listen(CHANNEL).await?;
    while let Some(notification) = listener.try_recv().await? {
        let Ok(id) = notification.payload().parse::<Uuid>() else {
            tracing::warn!("perintah OTDR tidak dikenal diabaikan");
            continue;
        };
        let poller = poller.clone();
        tokio::spawn(async move {
            if let Err(error) = execute(&poller, id).await {
                tracing::error!(%error, cut = %id, "perintah OTDR gagal dijalankan");
            }
        });
    }
    Ok(())
}

/// Terpisah dari perintah pengguna, supaya router yang tidak menjawab tidak membuat mereka menunggu.
async fn watch(poller: &Poller) {
    let mut ticks = interval(SWEEP);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        if let Err(error) = sweep(poller).await {
            tracing::error!(%error, "pemeriksaan port OTDR gagal");
        }
    }
}

/// Kerjakan satu perintah. Tiap perintah hanya dikerjakan sekali.
pub async fn execute(poller: &Poller, id: Uuid) -> Result<(), AppError> {
    let mut tx = poller.db.begin().await?;
    let cut: Option<Cut> = sqlx::query_as(
        "UPDATE otdr_cuts c SET claimed = true
         FROM interfaces i JOIN devices d ON d.id = i.device_id
         WHERE c.id = $1 AND i.id = c.interface_id AND c.command IS NOT NULL AND NOT c.claimed
           AND c.ended_at IS NULL AND c.commanded_at > now() - make_interval(secs => $2)
         RETURNING c.id, c.interface_id, c.command, c.off_at, d.id AS device_id,
                   d.name AS device, d.hostname_or_ip, d.snmp_port, i.if_index,
                   coalesce(i.if_name, i.if_descr, '#' || i.if_index) AS port, i.if_name,
                   EXISTS (SELECT FROM otdr_ports p WHERE p.interface_id = i.id) AS allowed",
    )
    .bind(id)
    .bind(f64::from(FRESH_SECONDS))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(cut) = cut else { return Ok(()) };
    // Sebelum portnya mati: trap dan syslog bisa mengabarkan jalur putus lebih dulu daripada jawaban router.
    if cut.command == Command::Off {
        mute(&mut tx, &cut).await?;
    }
    tx.commit().await?;

    let outcome = match switch(poller, &cut).await {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::error!(%error, cut = %cut.id, "perintah OTDR gagal");
            failed("kesalahan di NMS; lihat log worker")
        }
    };
    tracing::info!(device = %cut.device_id, interface = %cut.interface_id, command = ?cut.command,
                   ?outcome, "perintah OTDR");
    let mut tx = poller.db.begin().await?;
    match (cut.command, outcome) {
        (Command::Off, Outcome::Failed(reason)) => reject(&mut tx, &cut, &reason).await?,
        (Command::Off, outcome) => {
            begin(poller, &mut tx, &cut, outcome == Outcome::Unconfirmed).await?;
        }
        (Command::On, Outcome::Done) => finish(poller, &mut tx, cut.id).await?,
        (Command::On, outcome) => {
            let reason = match outcome {
                Outcome::Failed(reason) => reason,
                _ => "perintah terkirim, tetapi perangkatnya tidak menjawab".into(),
            };
            sqlx::query(
                "UPDATE otdr_cuts SET command = NULL, claimed = false, error = $2 WHERE id = $1",
            )
            .bind(cut.id)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        }
    }
    publish(
        &mut *tx,
        &Event::Otdr {
            device_id: cut.device_id,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn switch(poller: &Poller, cut: &Cut) -> Result<Outcome, AppError> {
    // Menyalakan selalu boleh, juga bila izinnya baru dicabut.
    if cut.command == Command::Off && !cut.allowed {
        return Ok(failed("port ini tidak diizinkan untuk OTDR"));
    }
    let Some(keys) = Keys::load(&poller.db, &poller.cipher, cut.device_id).await? else {
        return Ok(failed("OTDR belum diatur untuk perangkat ini"));
    };
    // Perintah tulis hanya lewat tunnel, tidak pernah lewat internet.
    let ip = cut.hostname_or_ip.parse().ok();
    if !vpn::covers(&poller.db, ip.as_slice()).await? {
        return Ok(failed("perangkat ini tidak dijangkau lewat VPN"));
    }
    let port = u16::try_from(cut.snmp_port)
        .map_err(|_| AppError::Inconsistent("port SNMP di luar jangkauan"))?;
    let connect = async |credentials: &Credentials| {
        Session::connect(&cut.hostname_or_ip, port, credentials, poller.policy).await
    };
    let read = credentials::load(&poller.db, &poller.cipher, cut.device_id).await?;
    let reader = match connect(&read).await {
        Ok(session) => session,
        Err(error) => return Ok(Outcome::Failed(error.to_string())),
    };
    let before = async {
        Ok::<_, SnmpError>((
            reader.port_name(cut.if_index).await?,
            admin(&reader, cut.if_index).await?,
        ))
    };
    let (name, state) = match before.await {
        Ok(before) => before,
        Err(error) => return Ok(Outcome::Failed(error.to_string())),
    };
    if name != cut.if_name {
        return Ok(failed(
            "nama port di MikroTik sudah berubah; tunggu satu menit, lalu coba lagi",
        ));
    }
    if cut.command == Command::Off && cut.off_at.is_none() && state == Some(DOWN) {
        return Ok(failed("port ini sudah dimatikan di MikroTik"));
    }

    let missing =
        "perintah OTDR belum terpasang di MikroTik untuk port ini; pasang lewat Atur OTDR";
    let writer = match connect(&keys.credentials()).await {
        Ok(session) => session,
        Err(error) => return Ok(Outcome::Failed(error.to_string())),
    };
    let script = match writer.find_script(&cut.command.script(cut.if_index)).await {
        Ok(Some(number)) => number,
        // Akun yang belum dibuat ditolak atau didiamkan; routernya sendiri baru saja menjawab.
        Ok(None) | Err(SnmpError::UnknownUser | SnmpError::WrongAuth | SnmpError::Timeout) => {
            return Ok(failed(missing));
        }
        Err(error) => return Ok(Outcome::Failed(error.to_string())),
    };
    match writer.run_script(script).await {
        Ok(()) => {}
        // Jawabannya bisa hilang karena port yang dimatikan adalah jalan ke perangkat ini.
        Err(SnmpError::Timeout) => return Ok(Outcome::Unconfirmed),
        Err(error) => {
            tracing::warn!(%error, device = %cut.device_id, "skrip OTDR ditolak");
            return Ok(failed(
                "MikroTik menolak menjalankan perintahnya; pasang ulang lewat Atur OTDR",
            ));
        }
    }
    let wanted = match cut.command {
        Command::Off => DOWN,
        Command::On => UP,
    };
    for _ in 0..4 {
        sleep(Duration::from_millis(400)).await;
        match admin(&reader, cut.if_index).await {
            Ok(Some(state)) if state == wanted => return Ok(Outcome::Done),
            Ok(_) => {}
            // Skripnya sudah jalan, jadi portnya mungkin sudah berubah.
            Err(_) => return Ok(Outcome::Unconfirmed),
        }
    }
    Ok(failed(
        "MikroTik menerima perintahnya, tetapi portnya tidak berubah; lihat Log di MikroTik",
    ))
}

async fn admin(session: &Session, if_index: i32) -> Result<Option<i16>, SnmpError> {
    let found = session.port_status(&[if_index]).await?;
    Ok(found.first().and_then(|(_, admin, _)| *admin))
}

/// Waktu sampai kedua sisi jalur pasti sudah dibaca lagi setelah portnya menyala.
macro_rules! settle {
    () => {
        "make_interval(secs => 2 * (SELECT max(d.poll_interval_sec) FROM devices d
                                    WHERE d.id IN (l.a_device_id, l.b_device_id)))"
    };
}

/// Tahan notifikasi jalurnya selama port mati. Maintenance pengguna yang lebih lama tidak diubah.
async fn mute(tx: &mut PgConnection, cut: &Cut) -> Result<(), sqlx::Error> {
    sqlx::query(concat!(
        "WITH muted AS (
             UPDATE network_links l
             SET maintenance_until = now() + make_interval(mins => $3) + ",
        settle!(),
        "    WHERE $2 IN (l.a_interface_id, l.b_interface_id)
               AND coalesce(l.maintenance_until, now())
                   < now() + make_interval(mins => $3) + ",
        settle!(),
        "    RETURNING maintenance_until)
         UPDATE otdr_cuts SET muted_until = muted.maintenance_until FROM muted WHERE id = $1"
    ))
    .bind(cut.id)
    .bind(cut.interface_id)
    .bind(MINUTES)
    .execute(tx)
    .await
    .map(drop)
}

/// Akhiri maintenance yang dipasang `mute`, kecuali sisi lain jalurnya masih dimatikan.
async fn unmute(tx: &mut PgConnection, cut: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(concat!(
        "UPDATE network_links l SET maintenance_until = now() + ",
        settle!(),
        " FROM otdr_cuts c
         WHERE c.id = $1 AND c.interface_id IN (l.a_interface_id, l.b_interface_id)
           AND l.maintenance_until > now() + ",
        settle!(),
        "  AND l.maintenance_until = (
               SELECT max(o.muted_until) FROM otdr_cuts o
               WHERE o.interface_id IN (l.a_interface_id, l.b_interface_id))
           AND NOT EXISTS (
               SELECT FROM otdr_cuts o
               WHERE o.interface_id IN (l.a_interface_id, l.b_interface_id)
                 AND o.ended_at IS NULL AND o.id <> c.id)"
    ))
    .bind(cut)
    .execute(tx)
    .await
    .map(drop)
}

/// Port tidak jadi dimatikan, atau tidak jadi diperpanjang.
async fn reject(tx: &mut PgConnection, cut: &Cut, reason: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE otdr_cuts SET command = NULL, claimed = false, error = $2,
                ended_at = CASE WHEN off_at IS NULL THEN now() END
         WHERE id = $1",
    )
    .bind(cut.id)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    if cut.off_at.is_none() {
        unmute(tx, cut.id).await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Begun {
    ends_at: OffsetDateTime,
    actor: Option<String>,
    link: Option<String>,
}

async fn begin(
    poller: &Poller,
    tx: &mut PgConnection,
    cut: &Cut,
    unconfirmed: bool,
) -> Result<(), AppError> {
    let now: OffsetDateTime = sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut *tx)
        .await?;
    let begun: Begun = sqlx::query_as(
        "UPDATE otdr_cuts c
         SET command = NULL, claimed = false, error = NULL, unconfirmed = $2,
             off_at = coalesce(off_at, now()), ends_at = now() + make_interval(mins => $3)
         WHERE id = $1
         RETURNING ends_at,
                   (SELECT username FROM users WHERE id = c.commanded_by) AS actor,
                   (SELECT l.name FROM network_links l WHERE l.enabled
                      AND c.interface_id IN (l.a_interface_id, l.b_interface_id)) AS link",
    )
    .bind(cut.id)
    .bind(unconfirmed)
    .bind(MINUTES)
    .fetch_one(&mut *tx)
    .await?;
    if !unconfirmed {
        set_admin(tx, cut.interface_id, DOWN).await?;
    }
    let action = if cut.off_at.is_some() {
        "diperpanjang"
    } else {
        "dimatikan"
    };
    let mut text = format!(
        "[OTDR] {} - {} {action}\nOleh: {}\nWaktu: {}\nMenyala lagi otomatis: {}",
        cut.device,
        cut.port,
        begun.actor.as_deref().unwrap_or("-"),
        poller.zone.date_time(now)?,
        poller.zone.clock(begun.ends_at)?,
    );
    if let Some(link) = begun.link {
        text += &format!("\nNotifikasi jalur {link} ditahan selama itu.");
    }
    if unconfirmed {
        text += "\nBelum terkonfirmasi: perangkatnya tidak menjawab lagi.";
    }
    let key = format!("otdr:{}:{}", cut.id, begun.ends_at.unix_timestamp());

    announce(tx, &key, &text).await?;
    Ok(())
}

/// Port sudah menyala lagi.
async fn finish(poller: &Poller, tx: &mut PgConnection, cut: Uuid) -> Result<(), AppError> {
    type Row = (Uuid, OffsetDateTime, OffsetDateTime, String, String);
    let row: Option<Row> = sqlx::query_as(
        "UPDATE otdr_cuts c SET command = NULL, claimed = false, error = NULL, ended_at = now()
         FROM interfaces i JOIN devices d ON d.id = i.device_id
         WHERE c.id = $1 AND i.id = c.interface_id AND c.ended_at IS NULL AND c.off_at IS NOT NULL
         RETURNING i.id, c.off_at, c.ended_at, d.name,
                   coalesce(i.if_name, i.if_descr, '#' || i.if_index)",
    )
    .bind(cut)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((interface, off_at, ended_at, device, port)) = row else {
        return Ok(());
    };
    set_admin(tx, interface, UP).await?;
    unmute(tx, cut).await?;
    let text = format!(
        "[OTDR SELESAI] {device} - {port} dinyalakan lagi\nWaktu: {}\nLama: {}",
        poller.zone.date_time(ended_at)?,
        crate::correlate::duration(ended_at - off_at),
    );
    announce(tx, &format!("otdr:{cut}:done"), &text).await?;
    Ok(())
}

/// Sudah dibaca langsung dari perangkat, jadi tidak perlu menunggu polling. Status sambungannya tetap urusan polling.
async fn set_admin(tx: &mut PgConnection, interface: Uuid, state: i16) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE interfaces SET admin_status = $2 WHERE id = $1")
        .bind(interface)
        .bind(state)
        .execute(tx)
        .await
        .map(drop)
}

/// Ke semua kanal pesan utama, tanpa melihat tingkat alert: ini perbuatan petugas, bukan gangguan. Sirine tidak ikut.
async fn announce(tx: &mut PgConnection, key: &str, text: &str) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO notification_outbox (channel_id, dedup_key, payload_json)
         SELECT id, $1, jsonb_build_object('text', $2::text) FROM notification_channels
         WHERE enabled AND NOT is_fallback AND provider <> 'shelly'
         ON CONFLICT (channel_id, dedup_key) DO NOTHING",
    )
    .bind(key)
    .bind(text)
    .execute(&mut *tx)
    .await?;
    publish(tx, &Event::Notifications).await
}

#[derive(sqlx::FromRow)]
struct Open {
    id: Uuid,
    device_id: Uuid,
    device: String,
    port: String,
    ends_at: OffsetDateTime,
    /// Polling sesudah port dimatikan membaca port ini menyala.
    is_back: bool,
    /// Seharusnya sudah menyala sejak lebih dari satu menit.
    is_late: bool,
    is_overdue: bool,
}

/// Catat port yang sudah kembali, dan nyalakan dari NMS bila RouterOS belum melakukannya.
pub async fn sweep(poller: &Poller) -> Result<(), AppError> {
    // Perintah yang tidak sempat diambil, atau worker-nya berhenti di tengah jalan. Yang kedua mungkin sudah
    // mematikan portnya, jadi dianggap mati sampai polling membuktikan sebaliknya.
    sqlx::query(
        "UPDATE otdr_cuts
         SET command = NULL, claimed = false, unconfirmed = true,
             off_at = coalesce(off_at, commanded_at),
             ends_at = CASE WHEN command = 'off'
                            THEN commanded_at + make_interval(mins => $1) ELSE ends_at END
         WHERE ended_at IS NULL AND claimed AND commanded_at < now() - interval '1 minute'",
    )
    .bind(MINUTES)
    .execute(&poller.db)
    .await?;
    sqlx::query(
        "UPDATE otdr_cuts
         SET command = NULL, error = 'worker tidak menjawab',
             ended_at = CASE WHEN off_at IS NULL THEN now() END
         WHERE ended_at IS NULL AND command IS NOT NULL AND NOT claimed
           AND commanded_at < now() - make_interval(secs => $1)",
    )
    .bind(f64::from(FRESH_SECONDS))
    .execute(&poller.db)
    .await?;
    let open: Vec<Open> = sqlx::query_as(
        "SELECT c.id, d.id AS device_id, d.name AS device, c.ends_at,
                coalesce(i.if_name, i.if_descr, '#' || i.if_index) AS port,
                coalesce(i.admin_status = 1 AND i.status_read_at > greatest(c.off_at, c.commanded_at),
                         false) AS is_back,
                c.ends_at < now() - interval '1 minute' AS is_late,
                c.ends_at < now() - interval '5 minutes' AS is_overdue
         FROM otdr_cuts c
         JOIN interfaces i ON i.id = c.interface_id
         JOIN devices d ON d.id = i.device_id
         WHERE c.ended_at IS NULL AND c.command IS NULL",
    )
    .fetch_all(&poller.db)
    .await?;
    for cut in open {
        if cut.is_back {
            let mut tx = poller.db.begin().await?;
            finish(poller, &mut tx, cut.id).await?;
            let device_id = cut.device_id;
            publish(&mut *tx, &Event::Otdr { device_id }).await?;
            tx.commit().await?;
        } else if cut.is_late {
            sqlx::query(
                "UPDATE otdr_cuts SET command = 'on', commanded_at = now(), claimed = false
                 WHERE id = $1 AND command IS NULL AND ended_at IS NULL",
            )
            .bind(cut.id)
            .execute(&poller.db)
            .await?;
            execute(poller, cut.id).await?;
            if cut.is_overdue {
                warn_overdue(poller, &cut).await?;
            }
        }
    }
    Ok(())
}

async fn warn_overdue(poller: &Poller, cut: &Open) -> Result<(), AppError> {
    let mut tx = poller.db.begin().await?;
    let waiting: bool = sqlx::query_scalar("SELECT ended_at IS NULL FROM otdr_cuts WHERE id = $1")
        .bind(cut.id)
        .fetch_one(&mut *tx)
        .await?;
    if waiting {
        let text = format!(
            "[OTDR] {} - {} BELUM menyala lagi\nSeharusnya: {}\nPeriksa di Winbox: Interfaces, pilih portnya, Enable.",
            cut.device,
            cut.port,
            poller.zone.date_time(cut.ends_at)?,
        );
        announce(&mut tx, &format!("otdr:{}:overdue", cut.id), &text).await?;
    }
    tx.commit().await?;
    Ok(())
}
