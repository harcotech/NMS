//! Kanal notifikasi, riwayat antrean, dan pesan uji. Token dan alamat gateway tidak pernah dikembalikan;
//! hanya worker yang mendekripsinya.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use nms_shared::channels::{self, Field};
use nms_shared::events::{Event, publish};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, PgConnection, Row};
use time::{OffsetDateTime, Time};
use uuid::Uuid;
use validator::{Validate, ValidationError};

use crate::AppState;
use crate::auth::{Admin, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, ApiQuery, default_limit, nullable};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Provider {
    Waha,
    Telegram,
    /// Sirine lewat relay lokal.
    Shelly,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    #[default]
    Critical,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[expect(clippy::enum_variant_names, reason = "sama dengan jenis alertnya")]
pub enum Trigger {
    LinkDown,
    DeviceDown,
    ServiceDown,
    InterfaceDown,
}

time::serde::format_description!(clock, Time, "[hour]:[minute]");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Siren {
    /// Nomor keluaran relay.
    #[serde(default)]
    output: i16,
    seconds: i16,
    triggers: Vec<Trigger>,
    /// Jam tenang menurut `APP_TIMEZONE`, `HH:MM`.
    #[serde(default, with = "clock::option")]
    quiet_from: Option<Time>,
    #[serde(default, with = "clock::option")]
    quiet_to: Option<Time>,
}

impl Siren {
    fn check(&self) -> ApiResult<()> {
        let (field, message) = if !(0..=7).contains(&self.output) {
            ("siren.output", "harus 0 sampai 7")
        } else if !(5..=120).contains(&self.seconds) {
            ("siren.seconds", "harus 5 sampai 120 detik")
        } else if self.triggers.is_empty() {
            ("siren.triggers", "pilih minimal satu")
        } else if self.quiet_from.is_some() != self.quiet_to.is_some()
            || (self.quiet_from.is_some() && self.quiet_from == self.quiet_to)
        {
            let message = "jam mulai dan selesai harus diisi dan berbeda";
            ("siren.quiet_to", message)
        } else {
            return Ok(());
        };
        Err(ApiError::field(field, message))
    }
}

/// Hanya kanal sirine yang memilikinya.
#[derive(Serialize)]
#[serde(transparent)]
struct MaybeSiren(Option<Siren>);

impl<'r> FromRow<'r, PgRow> for MaybeSiren {
    fn from_row(row: &'r PgRow) -> sqlx::Result<Self> {
        let Some(output) = row.try_get("output")? else {
            return Ok(Self(None));
        };
        Ok(Self(Some(Siren {
            output,
            seconds: row.try_get("seconds")?,
            triggers: row.try_get("triggers")?,
            quiet_from: row.try_get("quiet_from")?,
            quiet_to: row.try_get("quiet_to")?,
        })))
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Channel {
    id: Uuid,
    name: String,
    provider: Provider,
    session: Option<String>,
    target: String,
    has_base_url: bool,
    has_secret: bool,
    min_severity: Severity,
    is_fallback: bool,
    enabled: bool,
    /// Diatur lewat `.env`, jadi tidak bisa diubah di sini.
    from_env: bool,
    /// `null` bila belum pernah diperiksa.
    healthy: Option<bool>,
    health_detail: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    health_checked_at: Option<OffsetDateTime>,
    #[sqlx(flatten)]
    siren: MaybeSiren,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

macro_rules! select_channel {
    ($tail:literal) => {
        concat!(
            "SELECT c.id, c.name, c.provider, c.session, c.target,
                    c.base_url_enc IS NOT NULL AS has_base_url,
                    c.secret_enc IS NOT NULL AS has_secret, c.min_severity, c.is_fallback,
                    c.enabled, c.from_env, h.ok AS healthy, h.detail AS health_detail,
                    h.checked_at AS health_checked_at, c.created_at, c.updated_at,
                    s.output, s.seconds, s.triggers, s.quiet_from, s.quiet_to
             FROM notification_channels c
             LEFT JOIN notification_sirens s ON s.channel_id = c.id
             LEFT JOIN notification_channel_health h ON h.channel_id = c.id AND c.enabled ",
            $tail
        )
    };
}

async fn find(db: impl sqlx::PgExecutor<'_>, id: Uuid) -> ApiResult<Channel> {
    sqlx::query_as(select_channel!("WHERE c.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

#[derive(Serialize)]
pub struct List<T> {
    items: Vec<T>,
    total: i64,
}

pub async fn list(_: Operator, State(state): State<AppState>) -> ApiResult<Json<List<Channel>>> {
    let items: Vec<Channel> =
        sqlx::query_as(select_channel!("ORDER BY c.is_fallback, lower(c.name)"))
            .fetch_all(&state.db)
            .await?;
    let total = i64::try_from(items.len()).map_err(ApiError::internal)?;
    Ok(Json(List { items, total }))
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewChannel {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: String,
    provider: Provider,
    base_url: Option<SecretString>,
    #[validate(custom(function = check_session))]
    session: Option<String>,
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    target: String,
    secret: Option<SecretString>,
    #[serde(default)]
    min_severity: Severity,
    #[serde(default)]
    is_fallback: bool,
    #[serde(default = "enabled")]
    enabled: bool,
    siren: Option<Siren>,
}

fn enabled() -> bool {
    true
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ChannelPatch {
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    name: Option<String>,
    base_url: Option<SecretString>,
    #[validate(custom(function = check_session))]
    session: Option<String>,
    #[validate(length(min = 1, max = 128, message = "harus 1 sampai 128 karakter"))]
    target: Option<String>,
    /// `null` menghapusnya.
    #[serde(default, deserialize_with = "nullable")]
    secret: Option<Option<SecretString>>,
    min_severity: Option<Severity>,
    is_fallback: Option<bool>,
    enabled: Option<bool>,
    siren: Option<Siren>,
}

fn check_session(raw: &str) -> Result<(), ValidationError> {
    if channels::is_session(raw) {
        return Ok(());
    }
    let message = "harus 1 sampai 128 huruf, angka, _ atau -".into();
    Err(ValidationError::new("session").with_message(message))
}

fn check_target(provider: Provider, raw: &str) -> ApiResult<String> {
    match provider {
        Provider::Waha => channels::whatsapp_target(raw).ok_or_else(|| {
            ApiError::field(
                "target",
                "harus ID grup (...@g.us) atau nomor seperti 62812...",
            )
        }),
        Provider::Telegram if channels::is_telegram_target(raw) => Ok(raw.to_owned()),
        Provider::Telegram => Err(ApiError::field("target", "harus ID chat atau @nama_kanal")),
        Provider::Shelly if channels::is_relay_address(raw) => Ok(raw.to_owned()),
        Provider::Shelly => Err(ApiError::field(
            "target",
            "harus alamat relay tanpa http://, seperti 192.168.10.50",
        )),
    }
}

/// Pengaturan yang tidak berlaku untuk jenis kanalnya ditolak, bukan diabaikan. `unused`: isian khusus
/// kanal pesan yang ikut dikirim.
fn check_siren(provider: Provider, siren: Option<&Siren>, unused: Option<&str>) -> ApiResult<()> {
    match (provider, siren, unused) {
        (Provider::Shelly, _, Some(field)) => {
            Err(ApiError::field(field, "tidak dipakai untuk sirine"))
        }
        (Provider::Shelly, Some(siren), None) => siren.check(),
        (Provider::Shelly, None, None) | (_, None, _) => Ok(()),
        (_, Some(_), _) => Err(ApiError::field("siren", "hanya untuk sirine")),
    }
}

async fn save_siren(tx: &mut PgConnection, id: Uuid, siren: &Siren) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO notification_sirens (channel_id, output, seconds, triggers, quiet_from, quiet_to)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (channel_id) DO UPDATE SET output = excluded.output,
             seconds = excluded.seconds, triggers = excluded.triggers,
             quiet_from = excluded.quiet_from, quiet_to = excluded.quiet_to",
    )
    .bind(id)
    .bind(siren.output)
    .bind(siren.seconds)
    .bind(&siren.triggers)
    .bind(siren.quiet_from)
    .bind(siren.quiet_to)
    .execute(tx)
    .await
    .map(drop)
}

fn check_base_url(url: &SecretString) -> ApiResult<()> {
    if channels::is_base_url(url.expose_secret()) {
        return Ok(());
    }
    Err(ApiError::field(
        "base_url",
        "harus berupa http://... atau https://... tanpa username, bukan alamat 169.254.x.x",
    ))
}

fn check_secret(provider: Provider, secret: &SecretString) -> ApiResult<()> {
    let raw = secret.expose_secret();
    let valid = match provider {
        Provider::Waha => !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_graphic()),
        Provider::Telegram => channels::is_telegram_token(secret),
        Provider::Shelly => false,
    };
    if valid {
        return Ok(());
    }
    Err(ApiError::field("secret", "memuat karakter yang tidak sah"))
}

pub async fn create(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<NewChannel>,
) -> ApiResult<(StatusCode, Json<Channel>)> {
    let provider = input.provider;
    let target = check_target(provider, &input.target)?;
    let unused = [
        ("base_url", input.base_url.is_some()),
        ("secret", input.secret.is_some()),
        ("session", input.session.is_some()),
        ("is_fallback", input.is_fallback),
    ];
    let unused = unused.iter().find(|field| field.1).map(|field| field.0);
    check_siren(provider, input.siren.as_ref(), unused)?;
    if provider == Provider::Shelly && input.siren.is_none() {
        return Err(ApiError::field("siren", "wajib diisi"));
    }
    match (provider, &input.base_url, &input.secret) {
        (Provider::Waha, None, _) => return Err(ApiError::field("base_url", "wajib diisi")),
        (Provider::Telegram, Some(_), _) => {
            return Err(ApiError::field("base_url", "tidak dipakai untuk telegram"));
        }
        (Provider::Telegram, _, None) => return Err(ApiError::field("secret", "wajib diisi")),
        _ => {}
    }
    if let Some(url) = &input.base_url {
        check_base_url(url)?;
    }
    if let Some(secret) = &input.secret {
        check_secret(provider, secret)?;
    }
    let id = Uuid::new_v4();
    let seal = |field: Field, value: Option<&SecretString>| {
        value
            .map(|v| field.seal(&state.cipher, id, v))
            .transpose()
            .map_err(ApiError::internal)
    };
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "INSERT INTO notification_channels (id, name, provider, base_url_enc, session, target,
                                            secret_enc, min_severity, is_fallback, enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(input.name)
    .bind(provider)
    .bind(seal(Field::BaseUrl, input.base_url.as_ref())?)
    .bind(input.session)
    .bind(target)
    .bind(seal(Field::Secret, input.secret.as_ref())?)
    .bind(input.min_severity)
    .bind(input.is_fallback)
    .bind(input.enabled)
    .execute(&mut *tx)
    .await?;
    if let Some(siren) = &input.siren {
        save_siren(&mut tx, id, siren).await?;
    }
    let channel = find(&mut *tx, id).await?;
    publish(&mut *tx, &Event::Notifications).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, channel = %id, "kanal notifikasi dibuat");
    Ok((StatusCode::CREATED, Json(channel)))
}

/// Kunci baris kanal; kanal dari `.env` ditolak.
async fn editable(tx: &mut PgConnection, id: Uuid) -> ApiResult<(Provider, bool)> {
    let row: Option<(Provider, bool, bool)> = sqlx::query_as(
        "SELECT provider, secret_enc IS NOT NULL, from_env FROM notification_channels
         WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(tx)
    .await?;
    match row.ok_or(ApiError::NotFound)? {
        (_, _, true) => Err(ApiError::Conflict("kanal ini diatur lewat .env di server")),
        (provider, has_secret, false) => Ok((provider, has_secret)),
    }
}

pub async fn update(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<ChannelPatch>,
) -> ApiResult<Json<Channel>> {
    let mut tx = state.db.begin().await?;
    let (provider, has_secret) = editable(&mut tx, id).await?;
    let unused = [
        ("base_url", input.base_url.is_some()),
        ("secret", input.secret.is_some()),
        ("session", input.session.is_some()),
        ("is_fallback", input.is_fallback == Some(true)),
    ];
    let unused = unused.iter().find(|field| field.1).map(|field| field.0);
    check_siren(provider, input.siren.as_ref(), unused)?;
    let target = input
        .target
        .map(|raw| check_target(provider, &raw))
        .transpose()?;
    if let Some(url) = &input.base_url {
        if provider == Provider::Telegram {
            return Err(ApiError::field("base_url", "tidak dipakai untuk telegram"));
        }
        check_base_url(url)?;
        // Token lama tidak boleh terkirim ke server yang baru.
        if has_secret && input.secret.is_none() {
            return Err(ApiError::field(
                "secret",
                "isi ulang bila alamat gateway diganti",
            ));
        }
    }
    match &input.secret {
        Some(Some(secret)) => check_secret(provider, secret)?,
        Some(None) if provider == Provider::Telegram => {
            return Err(ApiError::field("secret", "wajib diisi"));
        }
        _ => {}
    }
    let seal = |field: Field, value: Option<&SecretString>| {
        value
            .map(|v| field.seal(&state.cipher, id, v))
            .transpose()
            .map_err(ApiError::internal)
    };
    let secret = input.secret.as_ref().and_then(Option::as_ref);
    sqlx::query(
        "UPDATE notification_channels SET
             name = coalesce($2, name),
             base_url_enc = coalesce($3, base_url_enc),
             session = coalesce($4, session),
             target = coalesce($5, target),
             secret_enc = CASE WHEN $6 THEN $7 ELSE secret_enc END,
             min_severity = coalesce($8, min_severity),
             is_fallback = coalesce($9, is_fallback),
             enabled = coalesce($10, enabled)
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.name)
    .bind(seal(Field::BaseUrl, input.base_url.as_ref())?)
    .bind(input.session)
    .bind(target)
    .bind(input.secret.is_some())
    .bind(seal(Field::Secret, secret)?)
    .bind(input.min_severity)
    .bind(input.is_fallback)
    .bind(input.enabled)
    .execute(&mut *tx)
    .await?;
    if let Some(siren) = &input.siren {
        save_siren(&mut tx, id, siren).await?;
    }
    if input.enabled == Some(false) {
        channels::retire(&mut tx, &[id]).await?;
    }
    let channel = find(&mut *tx, id).await?;
    publish(&mut *tx, &Event::Notifications).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, channel = %id, "kanal notifikasi diubah");
    Ok(Json(channel))
}

pub async fn delete(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    editable(&mut tx, id).await?;
    sqlx::query("DELETE FROM notification_channels WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    publish(&mut *tx, &Event::Notifications).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, channel = %id, "kanal notifikasi dihapus");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Clone, Copy, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Delivery {
    Pending,
    Sent,
    Failed,
    Dead,
    /// Sengaja tidak dikirim; alasannya di `last_error`.
    Skipped,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Message {
    id: i64,
    channel_id: Uuid,
    channel_name: String,
    alert_id: Option<Uuid>,
    text: Option<String>,
    status: Delivery,
    attempts: i32,
    last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    next_retry_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    sent_at: Option<OffsetDateTime>,
}

macro_rules! select_message {
    ($tail:literal) => {
        concat!(
            "SELECT o.id, o.channel_id, c.name AS channel_name, o.alert_id,
                    o.payload_json ->> 'text' AS text, o.status, o.attempts, o.last_error,
                    o.next_retry_at, o.created_at, o.sent_at
             FROM notification_outbox o JOIN notification_channels c ON c.id = o.channel_id ",
            $tail
        )
    };
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    #[serde(default = "default_limit")]
    #[validate(range(min = 1, max = 200, message = "harus 1 sampai 200"))]
    limit: i64,
    #[serde(default)]
    #[validate(range(min = 0, message = "tidak boleh negatif"))]
    offset: i64,
    status: Option<Delivery>,
    channel_id: Option<Uuid>,
}

pub async fn history(
    _: Operator,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<List<Message>>> {
    let items = sqlx::query_as(select_message!(
        "WHERE ($1::text IS NULL OR o.status = $1) AND ($2::uuid IS NULL OR o.channel_id = $2)
         ORDER BY o.id DESC LIMIT $3 OFFSET $4"
    ))
    .bind(filter.status)
    .bind(filter.channel_id)
    .bind(filter.limit)
    .bind(filter.offset)
    .fetch_all(&state.db)
    .await?;
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM notification_outbox
         WHERE ($1::text IS NULL OR status = $1) AND ($2::uuid IS NULL OR channel_id = $2)",
    )
    .bind(filter.status)
    .bind(filter.channel_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(List { items, total }))
}

/// Kirim ulang sekarang, juga untuk pesan yang sudah menyerah.
pub async fn retry(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Message>> {
    let mut tx = state.db.begin().await?;
    let status: Delivery =
        sqlx::query_scalar("SELECT o.status FROM notification_outbox o WHERE o.id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::NotFound)?;
    if !matches!(status, Delivery::Failed | Delivery::Dead) {
        return Err(ApiError::Conflict(
            "hanya pesan gagal yang bisa dikirim ulang",
        ));
    }
    sqlx::query(
        "UPDATE notification_outbox SET status = 'pending', attempts = 0, next_retry_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let message = sqlx::query_as(select_message!("WHERE o.id = $1"))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    publish(&mut *tx, &Event::Notifications).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, message = id, "notifikasi dikirim ulang");
    Ok(Json(message))
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Test {
    channel_id: Uuid,
}

/// Lewat antrean yang sama dengan alert, jadi yang diuji adalah jalur sebenarnya. Hasilnya dilihat di riwayat.
pub async fn test(
    Admin(actor): Admin,
    State(state): State<AppState>,
    ApiJson(input): ApiJson<Test>,
) -> ApiResult<(StatusCode, Json<Message>)> {
    let mut tx = state.db.begin().await?;
    let channel = find(&mut *tx, input.channel_id).await?;
    if !channel.enabled {
        return Err(ApiError::Conflict("kanal ini sedang dimatikan"));
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO notification_outbox (channel_id, dedup_key, payload_json)
         VALUES ($1, 'test:' || gen_random_uuid(), jsonb_build_object('text', $2::text))
         RETURNING id",
    )
    .bind(input.channel_id)
    .bind(match channel.provider {
        Provider::Shelly => "Uji sirine NMS.",
        Provider::Waha | Provider::Telegram => "Uji notifikasi NMS berhasil.",
    })
    .fetch_one(&mut *tx)
    .await?;
    let message = sqlx::query_as(select_message!("WHERE o.id = $1"))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    publish(&mut *tx, &Event::Notifications).await?;
    tx.commit().await?;
    tracing::info!(actor = %actor.id, channel = %input.channel_id, "pesan uji diantrekan");
    Ok((StatusCode::ACCEPTED, Json(message)))
}
