//! Mematikan dan menyalakan port switch lewat SSH, atas perintah dari API. Satu-satunya tempat NMS mengubah perangkat.
//!
//! Perintahnya templat tetap dan port ditunjuk dengan nomornya, jadi teks dari perangkat tidak pernah ikut
//! dijalankan. Nama dan status port dibaca lewat SNMP, sebelum dan sesudahnya. RouterOS sendiri yang menyalakan port
//! lagi setelah `MINUTES`; NMS hanya mencatatnya, dan mencoba sendiri bila terlambat. Diuji di RouterOS 7.25.3.

use std::net::IpAddr;
use std::time::Duration;

use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::snmp::{Session, SnmpError};
use nms_shared::switching::{COMMANDS, Command, MINUTES, SSH_PORT, TESTS, context};
use nms_shared::{credentials, vpn};
use sqlx::PgConnection;
use sqlx::postgres::PgListener;
use time::OffsetDateTime;
use tokio::time::{MissedTickBehavior, interval, sleep};
use uuid::Uuid;

use crate::poll::Poller;
use crate::ssh::{self, Login, Reply, SshError};

/// Perintah yang lebih tua tidak dijalankan: pengguna sudah diberi tahu bahwa worker tidak menjawab, dan port
/// tidak boleh mati tiba-tiba sesudahnya.
const FRESH_SECONDS: i32 = 15;
const SWEEP: Duration = Duration::from_secs(15);
/// RouterOS menolak login yang benar sekalipun bila baru saja ada sekitar sepuluh login beruntun.
const LOGIN_PAUSE: Duration = Duration::from_secs(8);
/// Dicetak paling akhir: RouterOS berhenti di galat pertama, dan kode keluarnya tidak bisa dipercaya.
const DONE: &str = "nms-ok";
const DOWN: i16 = 2;
const UP: i16 = 1;

/// Cara masuk ke perangkat; test memakai perangkat tiruan.
pub trait Remote: Clone + Send + Sync + 'static {
    fn run(
        &self,
        login: &Login,
        command: &str,
    ) -> impl Future<Output = Result<Reply, SshError>> + Send;
}

#[derive(Clone)]
pub struct OpenSsh;

impl Remote for OpenSsh {
    async fn run(&self, login: &Login, command: &str) -> Result<Reply, SshError> {
        ssh::run(login, command).await
    }
}

/// Nama jadwal di perangkat. ifIndex di RouterOS sama dengan nomor internal interface, yang ditulis heksadesimal.
fn routeros(command: Command, if_index: i32) -> String {
    let (id, timer) = (format!("*{if_index:X}"), format!("nms-port-{if_index}"));
    let clear = format!("/system scheduler remove [find where name=\"{timer}\"]");
    match command {
        // Penyala otomatis dipasang dulu: bila gagal, perintahnya berhenti dan port tidak jadi mati.
        Command::Off => format!(
            "{clear}; /system scheduler add name=\"{timer}\" start-date=[/system clock get date] \
             start-time=[/system clock get time] interval={MINUTES}m policy=read,write \
             on-event=\"/interface enable {id}; /system scheduler remove [find where name=\\\"{timer}\\\"]; \
             :log warning \\\"NMS: port nomor {if_index} dinyalakan otomatis\\\"\"; \
             /interface disable {id}; \
             :log warning (\"NMS: \" . [/interface get {id} name] . \" dimatikan {MINUTES} menit\"); :put \"{DONE}\""
        ),
        Command::On => format!(
            "/interface enable {id}; {clear}; \
             :log warning (\"NMS: \" . [/interface get {id} name] . \" dinyalakan\"); :put \"{DONE}\""
        ),
    }
}

/// Membuktikan login dan izin tulisnya tanpa mengubah apa pun: jadwal kosong yang langsung dihapus.
fn routeros_check() -> String {
    let clear = "/system scheduler remove [find where name=\"nms-uji\"]";
    format!(
        "{clear}; /system scheduler add name=\"nms-uji\" disabled=yes policy=read,write; {clear}; :put \"{DONE}\""
    )
}

/// `None` bila perintahnya selesai; selain itu alasan dari perangkatnya.
fn refusal(output: &str) -> Option<String> {
    let mut lines = output.lines().map(str::trim).filter(|l| !l.is_empty());
    if lines.clone().next_back() == Some(DONE) {
        return None;
    }
    if output.contains("not enough permissions") {
        return Some("user SSH itu butuh izin read dan write di MikroTik".into());
    }
    let reason: String = lines
        .next()
        .unwrap_or("tanpa keterangan")
        .chars()
        .filter(|c| !c.is_control())
        .take(150)
        .collect();
    Some(format!("MikroTik menolak perintahnya: {reason}"))
}

#[derive(sqlx::FromRow)]
struct Cut {
    id: Uuid,
    interface_id: Uuid,
    command: Command,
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
    /// Perintah terkirim, tetapi hasilnya tidak terbaca.
    Unconfirmed,
    Failed(String),
}

fn failed(reason: &str) -> Outcome {
    Outcome::Failed(reason.into())
}

/// Berjalan sampai dibatalkan.
pub async fn run(poller: Poller, remote: impl Remote) {
    let commands = async {
        loop {
            if let Err(error) = listen(&poller, &remote).await {
                tracing::warn!(%error, "LISTEN perintah port terputus; mencoba lagi");
            }
            sleep(Duration::from_secs(2)).await;
        }
    };
    tokio::join!(commands, watch(&poller, &remote));
}

async fn listen(poller: &Poller, remote: &impl Remote) -> Result<(), AppError> {
    let mut listener = PgListener::connect_with(&poller.db).await?;
    listener.listen_all([COMMANDS, TESTS]).await?;
    while let Some(notification) = listener.try_recv().await? {
        let Ok(id) = notification.payload().parse::<Uuid>() else {
            tracing::warn!("perintah port tidak dikenal diabaikan");
            continue;
        };
        let test = notification.channel() == TESTS;
        let (poller, remote) = (poller.clone(), remote.clone());
        tokio::spawn(async move {
            let result = if test {
                test_login(&poller, &remote, id).await
            } else {
                execute(&poller, &remote, id).await
            };
            if let Err(error) = result {
                tracing::error!(%error, %id, test, "perintah port gagal dijalankan");
            }
        });
    }
    Ok(())
}

/// Terpisah dari perintah pengguna, supaya router yang tidak menjawab tidak membuat mereka menunggu.
async fn watch(poller: &Poller, remote: &impl Remote) {
    let mut ticks = interval(SWEEP);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        if let Err(error) = sweep(poller, remote).await {
            tracing::error!(%error, "pemeriksaan port yang dimatikan gagal");
        }
    }
}

struct Access {
    login: Login,
    /// Login ini pernah berhasil, jadi penolakannya patut dicoba sekali lagi.
    proven: bool,
}

/// Login perangkat ini, atau alasan NMS tidak boleh memakainya.
async fn access(poller: &Poller, device: Uuid) -> Result<Result<Access, &'static str>, AppError> {
    type Row = (String, bool, String, Vec<u8>, Option<String>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT d.hostname_or_ip,
                coalesce(d.sys_object_id || '.' LIKE '1.3.6.1.4.1.14988.%', false),
                s.username, s.password_enc, s.host_key
         FROM device_ssh s JOIN devices d ON d.id = s.device_id WHERE d.id = $1",
    )
    .bind(device)
    .fetch_optional(&poller.db)
    .await?;
    let Some((host, mikrotik, username, password, host_key)) = row else {
        return Ok(Err("login SSH belum diatur untuk perangkat ini"));
    };
    if !mikrotik {
        return Ok(Err("baru MikroTik yang bisa dikendalikan"));
    }
    // Password hanya dikirim lewat tunnel, tidak pernah lewat internet.
    let ip: Option<IpAddr> = host.parse().ok();
    let Some(ip) = ip else {
        return Ok(Err("alamat perangkat ini harus berupa IP"));
    };
    if !vpn::covers(&poller.db, &[ip]).await? {
        return Ok(Err("perangkat ini tidak dijangkau lewat VPN"));
    }
    let password = poller.cipher.decrypt(&password, &context(device))?;
    Ok(Ok(Access {
        proven: host_key.is_some(),
        login: Login {
            ip,
            port: SSH_PORT,
            username,
            password,
            host_key,
        },
    }))
}

/// Uji login yang diminta API, lalu catat hasilnya di barisnya.
pub async fn test_login(
    poller: &Poller,
    remote: &impl Remote,
    device: Uuid,
) -> Result<(), AppError> {
    let requested: Option<OffsetDateTime> = sqlx::query_scalar(
        "SELECT test_requested_at FROM device_ssh WHERE device_id = $1 AND tested_at IS NULL",
    )
    .bind(device)
    .fetch_optional(&poller.db)
    .await?
    .flatten();
    let Some(requested) = requested else {
        return Ok(());
    };
    let (host_key, error) = match access(poller, device).await? {
        Err(reason) => (None, Some(reason.to_owned())),
        Ok(access) => match remote.run(&access.login, &routeros_check()).await {
            Err(error) => (None, Some(error.to_string())),
            Ok(reply) => (Some(reply.host_key), refusal(&reply.output)),
        },
    };
    tracing::info!(%device, success = error.is_none(), "login SSH diuji");
    // Login yang diganti selama pengujian mengosongkan `test_requested_at`, jadi hasil ini tidak dipakai untuknya.
    sqlx::query(
        "UPDATE device_ssh SET tested_at = now(), test_error = $3, host_key = coalesce(host_key, $4)
         WHERE device_id = $1 AND test_requested_at = $2",
    )
    .bind(device)
    .bind(requested)
    .bind(error)
    .bind(host_key)
    .execute(&poller.db)
    .await?;
    Ok(())
}

/// Kerjakan satu perintah. Tiap perintah hanya dikerjakan sekali.
pub async fn execute(poller: &Poller, remote: &impl Remote, id: Uuid) -> Result<(), AppError> {
    let mut tx = poller.db.begin().await?;
    let cut: Option<Cut> = sqlx::query_as(
        "UPDATE port_cuts c SET claimed = true
         FROM interfaces i JOIN devices d ON d.id = i.device_id
         WHERE c.id = $1 AND i.id = c.interface_id AND c.command IS NOT NULL AND NOT c.claimed
           AND c.ended_at IS NULL AND c.commanded_at > now() - make_interval(secs => $2)
         RETURNING c.id, c.interface_id, c.command, d.id AS device_id,
                   d.name AS device, d.hostname_or_ip, d.snmp_port, i.if_index,
                   coalesce(i.if_name, i.if_descr, '#' || i.if_index) AS port, i.if_name,
                   EXISTS (SELECT FROM controlled_ports p WHERE p.interface_id = i.id) AS allowed",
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

    let outcome = match switch(poller, remote, &cut).await {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::error!(%error, cut = %cut.id, "perintah port gagal");
            failed("kesalahan di NMS; lihat log worker")
        }
    };
    tracing::info!(device = %cut.device_id, interface = %cut.interface_id, command = ?cut.command,
                   ?outcome, "perintah port");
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
                "UPDATE port_cuts SET command = NULL, claimed = false, error = $2 WHERE id = $1",
            )
            .bind(cut.id)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        }
    }
    publish(
        &mut *tx,
        &Event::Ports {
            device_id: cut.device_id,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn switch(poller: &Poller, remote: &impl Remote, cut: &Cut) -> Result<Outcome, AppError> {
    // Menyalakan selalu boleh, juga bila izinnya baru dicabut.
    if cut.command == Command::Off && !cut.allowed {
        return Ok(failed("port ini tidak diizinkan untuk dimatikan dari NMS"));
    }
    let access = match access(poller, cut.device_id).await? {
        Ok(access) if access.proven => access,
        Ok(_) => {
            return Ok(failed(
                "login SSH perangkat ini belum pernah berhasil diuji",
            ));
        }
        Err(reason) => return Ok(failed(reason)),
    };
    let port = u16::try_from(cut.snmp_port)
        .map_err(|_| AppError::Inconsistent("port SNMP di luar jangkauan"))?;
    let credentials = credentials::load(&poller.db, &poller.cipher, cut.device_id).await?;
    let snmp = async {
        let session =
            Session::connect(&cut.hostname_or_ip, port, &credentials, poller.policy).await?;
        let name = session.port_name(cut.if_index).await?;
        let state = admin(&session, cut.if_index).await?;
        Ok::<_, SnmpError>((session, name, state))
    };
    let (session, name, state) = match snmp.await {
        Ok(before) => before,
        Err(error) => return Ok(Outcome::Failed(error.to_string())),
    };
    if name != cut.if_name {
        return Ok(failed(
            "nama port di perangkat sudah berubah; tunggu satu menit, lalu coba lagi",
        ));
    }
    if cut.command == Command::Off && state == Some(DOWN) {
        return Ok(failed("port ini sudah dimatikan di perangkatnya"));
    }

    let command = routeros(cut.command, cut.if_index);
    let mut reply = remote.run(&access.login, &command).await;
    if reply == Err(SshError::Denied) {
        sleep(LOGIN_PAUSE).await;
        reply = remote.run(&access.login, &command).await;
    }
    match reply {
        Ok(reply) => {
            if let Some(reason) = refusal(&reply.output) {
                return Ok(Outcome::Failed(reason));
            }
        }
        // Port yang dimatikan bisa jadi jalan ke perangkat ini.
        Err(SshError::Lost) => return Ok(Outcome::Unconfirmed),
        Err(error) => return Ok(Outcome::Failed(error.to_string())),
    }
    let wanted = match cut.command {
        Command::Off => DOWN,
        Command::On => UP,
    };
    for _ in 0..8 {
        sleep(Duration::from_millis(400)).await;
        match admin(&session, cut.if_index).await {
            Ok(Some(state)) if state == wanted => return Ok(Outcome::Done),
            Ok(_) => {}
            // Perintahnya sudah jalan, jadi portnya mungkin sudah berubah.
            Err(_) => return Ok(Outcome::Unconfirmed),
        }
    }
    Ok(match cut.command {
        // SNMP-nya mungkin terlambat. Dianggap mati supaya bisa di-Enable; polling yang membuktikan sebaliknya.
        Command::Off => Outcome::Unconfirmed,
        Command::On => failed(
            "perangkat menerima perintahnya, tetapi portnya belum menyala; lihat log di perangkatnya",
        ),
    })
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
         UPDATE port_cuts SET muted_until = muted.maintenance_until FROM muted WHERE id = $1"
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
        " FROM port_cuts c
         WHERE c.id = $1 AND c.interface_id IN (l.a_interface_id, l.b_interface_id)
           AND l.maintenance_until > now() + ",
        settle!(),
        "  AND l.maintenance_until = (
               SELECT max(o.muted_until) FROM port_cuts o
               WHERE o.interface_id IN (l.a_interface_id, l.b_interface_id))
           AND NOT EXISTS (
               SELECT FROM port_cuts o
               WHERE o.interface_id IN (l.a_interface_id, l.b_interface_id)
                 AND o.ended_at IS NULL AND o.id <> c.id)"
    ))
    .bind(cut)
    .execute(tx)
    .await
    .map(drop)
}

/// Port tidak jadi dimatikan.
async fn reject(tx: &mut PgConnection, cut: &Cut, reason: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE port_cuts SET command = NULL, claimed = false, error = $2, ended_at = now()
         WHERE id = $1",
    )
    .bind(cut.id)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    unmute(tx, cut.id).await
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
        "UPDATE port_cuts c
         SET command = NULL, claimed = false, error = NULL, unconfirmed = $2,
             off_at = now(), ends_at = now() + make_interval(mins => $3)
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
    let mut text = format!(
        "[PORT DIMATIKAN] {} - {}\nOleh: {}\nWaktu: {}\nMenyala lagi otomatis: {}",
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
        text += "\nBelum terkonfirmasi: NMS belum bisa memastikan port ini sudah mati.";
    }
    let key = format!("port:{}:off", cut.id);
    announce(tx, &key, &text).await
}

/// Port sudah menyala lagi.
async fn finish(poller: &Poller, tx: &mut PgConnection, cut: Uuid) -> Result<(), AppError> {
    type Row = (
        Uuid,
        OffsetDateTime,
        OffsetDateTime,
        String,
        String,
        Option<String>,
    );
    let row: Option<Row> = sqlx::query_as(
        "UPDATE port_cuts c SET command = NULL, claimed = false, error = NULL, ended_at = now()
         FROM interfaces i JOIN devices d ON d.id = i.device_id
         WHERE c.id = $1 AND i.id = c.interface_id AND c.ended_at IS NULL AND c.off_at IS NOT NULL
         RETURNING i.id, c.off_at, c.ended_at, d.name,
                   coalesce(i.if_name, i.if_descr, '#' || i.if_index),
                   -- Kosong bila perangkat atau NMS yang menyalakannya karena waktunya habis.
                   (SELECT u.username FROM users u WHERE u.id = c.commanded_by
                      AND c.commanded_at > c.off_at)",
    )
    .bind(cut)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((interface, off_at, ended_at, device, port, actor)) = row else {
        return Ok(());
    };
    set_admin(tx, interface, UP).await?;
    unmute(tx, cut).await?;
    let text = format!(
        "[PORT DINYALAKAN] {device} - {port}\nOleh: {}\nWaktu: {}\nLama dimatikan: {}",
        actor.as_deref().unwrap_or("otomatis"),
        poller.zone.date_time(ended_at)?,
        crate::correlate::duration(ended_at - off_at),
    );
    announce(tx, &format!("port:{cut}:on"), &text).await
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
    /// Seharusnya sudah menyala, dan NMS belum mencoba sendiri selama satu menit terakhir.
    is_late: bool,
    is_overdue: bool,
}

/// Catat port yang sudah kembali, dan nyalakan dari NMS bila perangkatnya belum melakukannya.
pub async fn sweep(poller: &Poller, remote: &impl Remote) -> Result<(), AppError> {
    // Perintah yang tidak sempat diambil, atau worker-nya berhenti di tengah jalan. Yang kedua mungkin sudah
    // mematikan portnya, jadi dianggap mati sampai polling membuktikan sebaliknya.
    sqlx::query(
        "UPDATE port_cuts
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
        "UPDATE port_cuts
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
                greatest(c.ends_at, c.commanded_at) < now() - interval '1 minute' AS is_late,
                c.ends_at < now() - interval '5 minutes' AS is_overdue
         FROM port_cuts c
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
            publish(&mut *tx, &Event::Ports { device_id }).await?;
            tx.commit().await?;
        } else if cut.is_late {
            sqlx::query(
                "UPDATE port_cuts SET command = 'on', commanded_by = NULL, commanded_at = now(), claimed = false
                 WHERE id = $1 AND command IS NULL AND ended_at IS NULL",
            )
            .bind(cut.id)
            .execute(&poller.db)
            .await?;
            execute(poller, remote, cut.id).await?;
            if cut.is_overdue {
                warn_overdue(poller, &cut).await?;
            }
        }
    }
    Ok(())
}

async fn warn_overdue(poller: &Poller, cut: &Open) -> Result<(), AppError> {
    let mut tx = poller.db.begin().await?;
    let waiting: bool = sqlx::query_scalar("SELECT ended_at IS NULL FROM port_cuts WHERE id = $1")
        .bind(cut.id)
        .fetch_one(&mut *tx)
        .await?;
    if waiting {
        let text = format!(
            "[PORT BELUM MENYALA] {} - {}\nSeharusnya: {}\nNyalakan langsung di perangkatnya. Di MikroTik: Winbox, Interfaces, pilih portnya, Enable.",
            cut.device,
            cut.port,
            poller.zone.date_time(cut.ends_at)?,
        );
        announce(&mut tx, &format!("port:{}:overdue", cut.id), &text).await?;
    }
    tx.commit().await?;
    Ok(())
}
