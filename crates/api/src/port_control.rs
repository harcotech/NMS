//! Mematikan dan menyalakan port switch lewat SSH. Login dan pilihan port disimpan di sini; worker yang masuk ke
//! perangkatnya. Lihat `nms_shared::switching`.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use ipnet::IpNet;
use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::switching::{self, COMMANDS, Command, TESTS};
use nms_shared::vpn;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::{Instant, sleep};
use uuid::Uuid;
use validator::{Validate, ValidationError};

use crate::AppState;
use crate::auth::{Admin, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath};
use crate::limit::Key;

const ANSWER: Duration = Duration::from_secs(25);

/// Kendali satu port, disertakan di daftar port dan jalur.
#[derive(Serialize, sqlx::FromRow)]
pub struct PortControl {
    /// Admin mengizinkan port ini dimatikan dari NMS.
    pub controllable: bool,
    /// Sedang dimatikan dari NMS, dan saat port menyala lagi sendiri.
    #[serde(with = "time::serde::rfc3339::option")]
    pub off_until: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Blocked {
    /// Mereknya belum didukung.
    Unsupported,
    /// Alamatnya bukan IP di balik VPN.
    NotVpn,
}

impl From<Blocked> for ApiError {
    fn from(blocked: Blocked) -> Self {
        Self::Conflict(match blocked {
            Blocked::Unsupported => "baru MikroTik yang bisa dikendalikan dari NMS",
            Blocked::NotVpn => "hanya untuk perangkat yang alamat IP-nya ada di balik VPN",
        })
    }
}

#[derive(Serialize)]
pub struct Settings {
    /// Sebab perangkat ini tidak bisa dikendalikan. Isian lain tetap ditampilkan.
    blocked: Option<Blocked>,
    /// Untuk ditempel sekali di MikroTik site, dan di perangkat ini. Tidak berisi rahasia.
    site_commands: Option<String>,
    user_commands: Option<String>,
    login: Option<Login>,
    minutes: i32,
    ports: Vec<Port>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Login {
    username: String,
    /// Pernah berhasil masuk sejak disimpan.
    verified: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    tested_at: Option<OffsetDateTime>,
    test_error: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Port {
    interface_id: Uuid,
    name: String,
    alias: Option<String>,
    is_sfp: bool,
    /// Jalur yang memakai port ini.
    link_name: Option<String>,
    oper_status: Option<i16>,
    controllable: bool,
}

/// Jalan dari NMS ke perangkat.
struct Route {
    nms: Ipv4Addr,
    /// Jaringan site tempat perangkat ini berada.
    subnets: Vec<IpNet>,
}

async fn route(db: &PgPool, device: Uuid) -> ApiResult<Result<Route, Blocked>> {
    let (host, mikrotik): (String, bool) = sqlx::query_as(
        "SELECT hostname_or_ip, coalesce(sys_object_id || '.' LIKE '1.3.6.1.4.1.14988.%', false)
         FROM devices WHERE id = $1",
    )
    .bind(device)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)?;
    if !mikrotik {
        return Ok(Err(Blocked::Unsupported));
    }
    let Ok(ip) = host.parse::<IpAddr>() else {
        return Ok(Err(Blocked::NotVpn));
    };
    if !vpn::covers(db, &[ip]).await? {
        return Ok(Err(Blocked::NotVpn));
    }
    let server: Option<String> = sqlx::query_scalar("SELECT host(server_ip) FROM vpn_server")
        .fetch_optional(db)
        .await?;
    let Some(nms) = server.and_then(|ip| ip.parse().ok()) else {
        return Ok(Err(Blocked::NotVpn));
    };
    let subnets: Vec<String> = sqlx::query_scalar(
        "SELECT unnest(allowed_subnets)::text FROM vpn_peers
         WHERE enabled AND (tunnel_ip = $1::inet OR $1::inet <<= ANY (allowed_subnets))",
    )
    .bind(ip.to_string())
    .fetch_all(db)
    .await?;
    let subnets = subnets
        .iter()
        .map(|net| net.parse())
        .collect::<Result<_, _>>()
        .map_err(|_| AppError::Inconsistent("jaringan site tidak terbaca"))?;
    Ok(Ok(Route { nms, subnets }))
}

async fn load(db: &PgPool, device: Uuid) -> ApiResult<Settings> {
    let route = route(db, device).await?;
    let (blocked, site_commands, user_commands) = match route {
        Err(blocked) => (Some(blocked), None, None),
        Ok(route) => (
            None,
            Some(
                switching::site_commands(route.nms, &route.subnets)
                    .map_err(|_| AppError::Inconsistent("perintah site tidak bisa ditulis"))?,
            ),
            Some(switching::routeros_user_commands(route.nms)),
        ),
    };
    let login = sqlx::query_as(
        "SELECT username, host_key IS NOT NULL AS verified, tested_at, test_error
         FROM device_ssh WHERE device_id = $1",
    )
    .bind(device)
    .fetch_optional(db)
    .await?;
    // Sambungan dinamis seperti `<pppoe-x>` bukan port. IF-MIB di NMS tidak menyimpan jenisnya, jadi bridge dan VLAN
    // tetap muncul, tetapi di bawah.
    let ports = sqlx::query_as(
        "SELECT i.id AS interface_id, coalesce(i.if_name, i.if_descr, '#' || i.if_index) AS name,
                i.if_alias AS alias, i.is_sfp, l.name AS link_name, i.oper_status,
                p.interface_id IS NOT NULL AS controllable
         FROM interfaces i
         LEFT JOIN controlled_ports p ON p.interface_id = i.id
         LEFT JOIN network_links l ON i.id IN (l.a_interface_id, l.b_interface_id)
         WHERE i.device_id = $1 AND i.oper_status IS DISTINCT FROM 6
           AND coalesce(i.if_name, i.if_descr, '') NOT LIKE '<%'
           AND i.if_name IS DISTINCT FROM 'lo'
         ORDER BY i.is_sfp OR l.id IS NOT NULL DESC, i.if_index",
    )
    .bind(device)
    .fetch_all(db)
    .await?;
    Ok(Settings {
        blocked,
        site_commands,
        user_commands,
        login,
        minutes: switching::MINUTES,
        ports,
    })
}

pub async fn get(
    _: Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
) -> ApiResult<Json<Settings>> {
    load(&state.db, device).await.map(Json)
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct LoginInput {
    #[validate(custom(function = check_username))]
    username: String,
    password: SecretString,
}

/// Tanda `+` di RouterOS memisahkan pilihan terminal, jadi bukan bagian dari nama.
fn check_username(username: &str) -> Result<(), ValidationError> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@');
    if (1..=64).contains(&username.len())
        && username.starts_with(|c: char| c.is_ascii_alphanumeric())
        && username.chars().all(allowed)
    {
        return Ok(());
    }
    Err(ValidationError::new("username")
        .with_message("huruf, angka, titik, _, -, atau @; maksimal 64 karakter".into()))
}

fn check_password(password: &SecretString) -> ApiResult<()> {
    let password = password.expose_secret();
    if (1..=128).contains(&password.chars().count()) && !password.chars().any(char::is_control) {
        return Ok(());
    }
    Err(ApiError::field("password", "harus 1 sampai 128 karakter"))
}

/// Simpan login, lalu langsung coba masuk. Kunci perangkat dicatat ulang, karena admin yang menyatakan
/// perangkat ini benar.
pub async fn save_login(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
    ApiJson(input): ApiJson<LoginInput>,
) -> ApiResult<Json<Settings>> {
    check_password(&input.password)?;
    state.limits.test_snmp.check(Key::User(actor.id))?;
    route(&state.db, device).await??;
    let password = state
        .cipher
        .encrypt(&input.password, &switching::context(device))
        .map_err(AppError::from)?;
    sqlx::query(
        "INSERT INTO device_ssh (device_id, username, password_enc) VALUES ($1, $2, $3)
         ON CONFLICT (device_id) DO UPDATE
             SET username = $2, password_enc = $3, host_key = NULL, test_requested_at = NULL,
                 tested_at = NULL, test_error = NULL",
    )
    .bind(device)
    .bind(&input.username)
    .bind(password)
    .execute(&state.db)
    .await?;
    tracing::info!(actor = %actor.id, %device, "login SSH disimpan");
    try_login(&state.db, device).await?;
    load(&state.db, device).await.map(Json)
}

/// Uji login yang sudah tersimpan.
pub async fn test_login(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
) -> ApiResult<Json<Settings>> {
    state.limits.test_snmp.check(Key::User(actor.id))?;
    try_login(&state.db, device).await?;
    load(&state.db, device).await.map(Json)
}

/// Serahkan ke worker, lalu tunggu hasilnya tercatat.
async fn try_login(db: &PgPool, device: Uuid) -> ApiResult<()> {
    let mut tx = db.begin().await?;
    let requested = sqlx::query(
        "UPDATE device_ssh SET test_requested_at = now(), tested_at = NULL, test_error = NULL
         WHERE device_id = $1",
    )
    .bind(device)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if requested == 0 {
        return Err(ApiError::NotFound);
    }
    notify(&mut *tx, TESTS, device).await?;
    tx.commit().await?;
    let start = Instant::now();
    while start.elapsed() < ANSWER {
        sleep(Duration::from_millis(150)).await;
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM device_ssh WHERE device_id = $1 AND tested_at IS NULL)",
        )
        .bind(device)
        .fetch_one(db)
        .await?;
        if !waiting {
            return Ok(());
        }
    }
    sqlx::query(
        "UPDATE device_ssh SET test_requested_at = NULL, tested_at = now(),
                test_error = 'worker tidak menjawab'
         WHERE device_id = $1 AND tested_at IS NULL",
    )
    .bind(device)
    .execute(db)
    .await?;
    Ok(())
}

async fn notify(db: impl sqlx::PgExecutor<'_>, channel: &str, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(channel)
        .bind(id.to_string())
        .execute(db)
        .await
        .map(drop)
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    #[validate(length(max = 64, message = "maksimal 64 port"))]
    interface_ids: Vec<Uuid>,
}

/// Tentukan port yang boleh dimatikan. Port yang sedang mati tetap bisa dinyalakan walau izinnya dicabut.
pub async fn set_ports(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
    ApiJson(input): ApiJson<Choice>,
) -> ApiResult<Json<Settings>> {
    let mut tx = state.db.begin().await?;
    let verified: Option<bool> = sqlx::query_scalar(
        "SELECT host_key IS NOT NULL FROM device_ssh WHERE device_id = $1 FOR UPDATE",
    )
    .bind(device)
    .fetch_optional(&mut *tx)
    .await?;
    if verified != Some(true) {
        return Err(ApiError::Conflict("simpan login SSH yang berhasil dulu"));
    }
    clear(&mut tx, device).await?;
    let added = sqlx::query(
        "INSERT INTO controlled_ports (interface_id)
         SELECT id FROM interfaces WHERE device_id = $1 AND id = ANY($2)",
    )
    .bind(device)
    .bind(&input.interface_ids)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if added != input.interface_ids.len() as u64 {
        return Err(ApiError::field(
            "interface_ids",
            "port tidak ditemukan di perangkat ini",
        ));
    }
    publish(&mut *tx, &Event::Ports { device_id: device }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, %device, ports = added, "port yang boleh dimatikan diatur");
    load(&state.db, device).await.map(Json)
}

async fn clear(tx: &mut sqlx::PgConnection, device: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM controlled_ports p USING interfaces i
         WHERE i.id = p.interface_id AND i.device_id = $1",
    )
    .bind(device)
    .execute(tx)
    .await
    .map(drop)
}

/// Hapus login dan semua izin port perangkat ini.
pub async fn remove(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let removed = sqlx::query("DELETE FROM device_ssh WHERE device_id = $1")
        .bind(device)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if removed == 0 {
        return Err(ApiError::NotFound);
    }
    let still_off: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM port_cuts c JOIN interfaces i ON i.id = c.interface_id
                        WHERE i.device_id = $1 AND c.ended_at IS NULL)",
    )
    .bind(device)
    .fetch_one(&mut *tx)
    .await?;
    if still_off {
        return Err(ApiError::Conflict(
            "masih ada port yang dimatikan; nyalakan dulu",
        ));
    }
    clear(&mut tx, device).await?;
    publish(&mut *tx, &Event::Ports { device_id: device }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, %device, "login SSH dihapus");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Answer {
    success: bool,
    /// Kenapa gagal, atau apa yang belum pasti.
    message: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    off_until: Option<OffsetDateTime>,
}

pub async fn disable(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(interface): ApiPath<Uuid>,
) -> ApiResult<Json<Answer>> {
    state.limits.test_snmp.check(Key::User(actor.id))?;
    let controllable: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM controlled_ports p WHERE p.interface_id = i.id)
         FROM interfaces i WHERE i.id = $1",
    )
    .bind(interface)
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    if !controllable {
        return Err(ApiError::Conflict(
            "port ini tidak diizinkan untuk dimatikan dari NMS",
        ));
    }
    let cut: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO port_cuts (interface_id, started_by, commanded_by, command)
         VALUES ($1, $2, $2, 'off')
         ON CONFLICT (interface_id) WHERE ended_at IS NULL DO NOTHING
         RETURNING id",
    )
    .bind(interface)
    .bind(actor.id)
    .fetch_optional(&state.db)
    .await?;
    let cut = cut.ok_or(ApiError::Conflict("port ini sudah dimatikan dari NMS"))?;
    tracing::info!(actor = %actor.id, %interface, "port diminta mati");
    finish(&state.db, cut, Command::Off).await
}

/// Nyalakan port lebih cepat daripada waktunya.
pub async fn enable(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(interface): ApiPath<Uuid>,
) -> ApiResult<Json<Answer>> {
    state.limits.test_snmp.check(Key::User(actor.id))?;
    let busy: Option<bool> = sqlx::query_scalar(
        "SELECT command IS NOT NULL FROM port_cuts WHERE interface_id = $1 AND ended_at IS NULL",
    )
    .bind(interface)
    .fetch_optional(&state.db)
    .await?;
    if busy.is_none() {
        return Err(ApiError::Conflict(
            "port ini tidak sedang dimatikan dari NMS",
        ));
    }
    let cut: Option<Uuid> = sqlx::query_scalar(
        "UPDATE port_cuts
         SET command = 'on', commanded_by = $2, commanded_at = now(), claimed = false
         WHERE interface_id = $1 AND ended_at IS NULL AND command IS NULL RETURNING id",
    )
    .bind(interface)
    .bind(actor.id)
    .fetch_optional(&state.db)
    .await?;
    let cut = cut.ok_or(ApiError::Conflict(
        "perintah sebelumnya untuk port ini masih dikerjakan",
    ))?;
    tracing::info!(actor = %actor.id, %interface, "port diminta menyala");
    finish(&state.db, cut, Command::On).await
}

#[derive(sqlx::FromRow)]
struct Progress {
    command: Option<Command>,
    off_at: Option<OffsetDateTime>,
    ends_at: Option<OffsetDateTime>,
    ended_at: Option<OffsetDateTime>,
    unconfirmed: bool,
    error: Option<String>,
}

/// Serahkan perintahnya ke worker lalu tunggu hasilnya.
async fn finish(db: &PgPool, cut: Uuid, command: Command) -> ApiResult<Json<Answer>> {
    notify(db, COMMANDS, cut).await?;
    let start = Instant::now();
    loop {
        sleep(Duration::from_millis(150)).await;
        let state: Progress = sqlx::query_as(
            "SELECT command, off_at, ends_at, ended_at, unconfirmed, error
             FROM port_cuts WHERE id = $1",
        )
        .bind(cut)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)?;
        if state.command.is_some() {
            if start.elapsed() < ANSWER {
                continue;
            }
            return Ok(Json(Answer {
                success: false,
                message: Some(
                    "worker belum menjawab; lihat status portnya sebentar lagi sebelum mencoba ulang"
                        .into(),
                ),
                off_until: state.ends_at,
            }));
        }
        let reached = match command {
            Command::Off => state.off_at.is_some(),
            Command::On => state.ended_at.is_some(),
        };
        let doubt = "Perintah sudah dikirim, tetapi NMS belum bisa memastikan portnya mati. Wajar bila NMS menjangkau perangkatnya lewat port ini.";
        return Ok(Json(Answer {
            success: reached && state.error.is_none(),
            message: state
                .error
                .or_else(|| (command == Command::Off && state.unconfirmed).then(|| doubt.into())),
            off_until: state.ends_at.filter(|_| state.ended_at.is_none()),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logins_cannot_smuggle_options_or_lines() {
        for good in ["nms", "admin", "nms.ssh_1", "a@b"] {
            assert!(check_username(good).is_ok(), "{good}");
        }
        for bad in ["", "-oProxyCommand=x", "admin+ct", "a b", "a\nb", "é"] {
            assert!(check_username(bad).is_err(), "{bad}");
        }
        assert!(check_password(&"Rahasia 1'\"$".into()).is_ok());
        for bad in ["", "a\nb", "a\0b"] {
            assert!(check_password(&bad.into()).is_err(), "{bad:?}");
        }
    }
}
