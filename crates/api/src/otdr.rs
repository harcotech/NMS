//! Mematikan port MikroTik untuk pengukuran OTDR. Perintahnya dijalankan worker; lihat `nms_shared::otdr`.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderName, header};
use nms_shared::AppError;
use nms_shared::events::{Event, publish};
use nms_shared::otdr::{self, CHANNEL, Command, Keys};
use nms_shared::vpn;
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::{Instant, sleep};
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::{Admin, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath};
use crate::limit::Key;

const ANSWER: Duration = Duration::from_secs(25);

/// Keadaan OTDR satu port.
#[derive(Serialize, sqlx::FromRow)]
pub struct PortOtdr {
    /// Admin mengizinkan port ini dimatikan.
    pub otdr_allowed: bool,
    /// Sedang dimatikan, dan saat MikroTik menyalakannya lagi.
    #[serde(with = "time::serde::rfc3339::option")]
    pub otdr_until: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Blocked {
    NotMikrotik,
    /// Alamatnya bukan IP di balik VPN.
    NotVpn,
}

#[derive(Serialize)]
pub struct Settings {
    /// Sebab OTDR tidak bisa dipakai di perangkat ini.
    blocked: Option<Blocked>,
    /// Sudah ada akunnya, jadi perintah MikroTik-nya bisa diambil.
    ready: bool,
    minutes: i32,
    ports: Vec<Port>,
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
    allowed: bool,
}

/// Alasan perangkat ini tidak bisa dipakai, atau alamat NMS yang dilihatnya.
async fn route(db: &PgPool, device: Uuid) -> ApiResult<Result<Ipv4Addr, Blocked>> {
    let (host, mikrotik): (String, bool) = sqlx::query_as(
        "SELECT hostname_or_ip,
                coalesce(sys_object_id = '1.3.6.1.4.1.14988'
                         OR sys_object_id LIKE '1.3.6.1.4.1.14988.%', false)
         FROM devices WHERE id = $1",
    )
    .bind(device)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)?;
    if !mikrotik {
        return Ok(Err(Blocked::NotMikrotik));
    }
    let ip: Option<IpAddr> = host.parse().ok();
    if !vpn::covers(db, ip.as_slice()).await? {
        return Ok(Err(Blocked::NotVpn));
    }
    let server: Option<String> = sqlx::query_scalar("SELECT host(server_ip) FROM vpn_server")
        .fetch_optional(db)
        .await?;
    Ok(server.and_then(|ip| ip.parse().ok()).ok_or(Blocked::NotVpn))
}

async fn load(db: &PgPool, device: Uuid) -> ApiResult<Settings> {
    let blocked = route(db, device).await?.err();
    let ready = sqlx::query_scalar("SELECT EXISTS (SELECT FROM otdr_devices WHERE device_id = $1)")
        .bind(device)
        .fetch_one(db)
        .await?;
    // Sambungan dinamis seperti `<pppoe-x>` bukan port. IF-MIB di NMS tidak menyimpan jenisnya, jadi bridge dan VLAN
    // tetap muncul, tetapi di bawah.
    let ports = sqlx::query_as(
        "SELECT i.id AS interface_id, coalesce(i.if_name, i.if_descr, '#' || i.if_index) AS name,
                i.if_alias AS alias, i.is_sfp, l.name AS link_name, i.oper_status,
                p.interface_id IS NOT NULL AS allowed
         FROM interfaces i
         LEFT JOIN otdr_ports p ON p.interface_id = i.id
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
        ready,
        minutes: otdr::MINUTES,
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
pub struct Choice {
    #[validate(length(min = 1, max = 64, message = "pilih 1 sampai 64 port"))]
    interface_ids: Vec<Uuid>,
}

const STILL_OFF: ApiError = ApiError::Conflict("masih ada port yang dimatikan; nyalakan dulu");

/// Tentukan port yang boleh dimatikan. Sesudahnya perintah MikroTik harus dipasang ulang.
pub async fn set(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
    ApiJson(input): ApiJson<Choice>,
) -> ApiResult<Json<Settings>> {
    match route(&state.db, device).await? {
        Ok(_) => {}
        Err(Blocked::NotMikrotik) => {
            return Err(ApiError::Conflict("perangkat ini bukan MikroTik"));
        }
        Err(Blocked::NotVpn) => {
            return Err(ApiError::Conflict(
                "OTDR hanya untuk perangkat yang alamat IP-nya ada di balik VPN",
            ));
        }
    }
    let mut tx = state.db.begin().await?;
    if active(&mut tx, device).await? {
        return Err(STILL_OFF);
    }
    let (auth, privacy) = Keys::generate()
        .seal(&state.cipher, device)
        .map_err(AppError::from)?;
    // Kunci yang sudah ada tetap dipakai, supaya port yang sudah terpasang tidak berhenti bekerja.
    sqlx::query(
        "INSERT INTO otdr_devices (device_id, auth_key_enc, priv_key_enc) VALUES ($1, $2, $3)
         ON CONFLICT (device_id) DO NOTHING",
    )
    .bind(device)
    .bind(auth)
    .bind(privacy)
    .execute(&mut *tx)
    .await?;
    clear(&mut tx, device).await?;
    let added = sqlx::query(
        "INSERT INTO otdr_ports (interface_id)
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
    publish(&mut *tx, &Event::Otdr { device_id: device }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, %device, ports = added, "port OTDR diatur");
    load(&state.db, device).await.map(Json)
}

async fn active(tx: &mut sqlx::PgConnection, device: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM otdr_cuts c JOIN interfaces i ON i.id = c.interface_id
                        WHERE i.device_id = $1 AND c.ended_at IS NULL)",
    )
    .bind(device)
    .fetch_one(tx)
    .await
}

async fn clear(tx: &mut sqlx::PgConnection, device: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM otdr_ports p USING interfaces i
         WHERE i.id = p.interface_id AND i.device_id = $1",
    )
    .bind(device)
    .execute(tx)
    .await
    .map(drop)
}

#[derive(Serialize)]
pub struct Commands {
    content: String,
}

type Sensitive = ([(HeaderName, &'static str); 1], Json<Commands>);

fn sensitive(content: String) -> Sensitive {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(Commands { content }),
    )
}

/// Perintah untuk ditempel di terminal MikroTik. Berisi kata sandi, jadi tiap pengambilan dicatat.
pub async fn commands(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
) -> ApiResult<Sensitive> {
    let nms = route(&state.db, device)
        .await?
        .map_err(|_| ApiError::Conflict("OTDR tidak bisa dipakai di perangkat ini"))?;
    let keys = Keys::load(&state.db, &state.cipher, device)
        .await?
        .ok_or(ApiError::Conflict("pilih port yang boleh dimatikan dulu"))?;
    let ports: Vec<i32> = sqlx::query_scalar(
        "SELECT i.if_index FROM otdr_ports p JOIN interfaces i ON i.id = p.interface_id
         WHERE i.device_id = $1 ORDER BY i.if_index",
    )
    .bind(device)
    .fetch_all(&state.db)
    .await?;
    let content = otdr::commands(nms, &keys, &ports)
        .map_err(|_| AppError::Inconsistent("perintah OTDR tidak bisa ditulis"))?;
    tracing::info!(actor = %actor.id, %device, "perintah OTDR diambil");
    Ok(sensitive(content.expose_secret().to_owned()))
}

/// Cabut izinnya. Jawabannya perintah untuk membersihkan MikroTik.
pub async fn remove(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(device): ApiPath<Uuid>,
) -> ApiResult<Sensitive> {
    let mut tx = state.db.begin().await?;
    if active(&mut tx, device).await? {
        return Err(STILL_OFF);
    }
    clear(&mut tx, device).await?;
    let removed = sqlx::query("DELETE FROM otdr_devices WHERE device_id = $1")
        .bind(device)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if removed == 0 {
        return Err(ApiError::NotFound);
    }
    publish(&mut *tx, &Event::Otdr { device_id: device }).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, %device, "OTDR dicabut");
    Ok(sensitive(otdr::REMOVE.to_owned()))
}

#[derive(Serialize)]
pub struct Answer {
    success: bool,
    /// Kenapa gagal, atau apa yang belum pasti.
    message: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    until: Option<OffsetDateTime>,
}

/// Matikan port, atau perpanjang waktunya bila sudah mati.
pub async fn start(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(interface): ApiPath<Uuid>,
) -> ApiResult<Json<Answer>> {
    state.limits.test_snmp.check(Key::User(actor.id))?;
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM otdr_ports p WHERE p.interface_id = i.id)
         FROM interfaces i WHERE i.id = $1",
    )
    .bind(interface)
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    if !allowed {
        return Err(ApiError::Conflict("port ini tidak diizinkan untuk OTDR"));
    }
    let cut: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO otdr_cuts (interface_id, started_by, commanded_by, command)
         VALUES ($1, $2, $2, 'off')
         ON CONFLICT (interface_id) WHERE ended_at IS NULL DO UPDATE
             SET command = 'off', commanded_by = $2, commanded_at = now(), claimed = false
             WHERE otdr_cuts.command IS NULL
         RETURNING id",
    )
    .bind(interface)
    .bind(actor.id)
    .fetch_optional(&state.db)
    .await?;
    tracing::info!(actor = %actor.id, %interface, "port dimatikan untuk OTDR");
    finish(&state.db, cut, Command::Off).await
}

/// Nyalakan port lebih cepat daripada waktunya.
pub async fn stop(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(interface): ApiPath<Uuid>,
) -> ApiResult<Json<Answer>> {
    state.limits.test_snmp.check(Key::User(actor.id))?;
    let running: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM otdr_cuts WHERE interface_id = $1 AND ended_at IS NULL)",
    )
    .bind(interface)
    .fetch_one(&state.db)
    .await?;
    if !running {
        return Err(ApiError::Conflict(
            "port ini tidak sedang dimatikan dari NMS",
        ));
    }
    let cut: Option<Uuid> = sqlx::query_scalar(
        "UPDATE otdr_cuts
         SET command = 'on', commanded_by = $2, commanded_at = now(), claimed = false
         WHERE interface_id = $1 AND ended_at IS NULL AND command IS NULL RETURNING id",
    )
    .bind(interface)
    .bind(actor.id)
    .fetch_optional(&state.db)
    .await?;
    tracing::info!(actor = %actor.id, %interface, "port OTDR dinyalakan");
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
async fn finish(db: &PgPool, cut: Option<Uuid>, command: Command) -> ApiResult<Json<Answer>> {
    let cut = cut.ok_or(ApiError::Conflict(
        "perintah sebelumnya untuk port ini masih dikerjakan",
    ))?;
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(cut.to_string())
        .execute(db)
        .await?;
    let start = Instant::now();
    loop {
        sleep(Duration::from_millis(150)).await;
        let state: Progress = sqlx::query_as(
            "SELECT command, off_at, ends_at, ended_at, unconfirmed, error
             FROM otdr_cuts WHERE id = $1",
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
                until: state.ends_at,
            }));
        }
        let reached = match command {
            Command::Off => state.off_at.is_some(),
            Command::On => state.ended_at.is_some(),
        };
        let doubt = "Perintah sudah dikirim, lalu perangkatnya tidak menjawab lagi. Wajar bila NMS menjangkaunya lewat port ini.";
        return Ok(Json(Answer {
            success: reached && state.error.is_none(),
            message: state
                .error
                .or_else(|| (command == Command::Off && state.unconfirmed).then(|| doubt.into())),
            until: state.ends_at.filter(|_| state.ended_at.is_none()),
        }));
    }
}
