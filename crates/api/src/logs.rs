//! Log semua perangkat (syslog dan trap) di satu tempat.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use validator::Validate;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::cursor::{self, Cursor};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiQuery, default_limit};

const DEFAULT_RANGE: Duration = Duration::DAY;
const MAX_RANGE: Duration = Duration::days(92);

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    #[serde(default = "default_limit")]
    #[validate(range(min = 1, max = 200, message = "harus 1 sampai 200"))]
    limit: i64,
    cursor: Option<Cursor>,
    /// Bawaan: 24 jam sebelum `to`.
    #[serde(default, with = "time::serde::rfc3339::option")]
    from: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    to: Option<OffsetDateTime>,
    device_id: Option<Uuid>,
    pop_id: Option<Uuid>,
    /// Tingkat ini dan yang lebih gawat; 0 paling gawat.
    #[validate(range(min = 0, max = 7, message = "harus 0 sampai 7"))]
    severity: Option<i16>,
    // Indeks pencarian bekerja per tiga huruf.
    #[validate(length(min = 3, max = 200, message = "harus 3 sampai 200 karakter"))]
    q: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Log {
    id: i64,
    /// `null` bila pengirimnya belum terdaftar.
    device_id: Option<Uuid>,
    device_name: Option<String>,
    pop_id: Option<Uuid>,
    pop_name: Option<String>,
    source_ip: String,
    facility: Option<i16>,
    severity: Option<i16>,
    hostname: Option<String>,
    app_name: Option<String>,
    message: String,
    event: Option<String>,
    /// Menurut jam perangkat, yang bisa salah.
    #[serde(with = "time::serde::rfc3339::option")]
    source_timestamp: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    received_at: OffsetDateTime,
}

/// Tanpa jumlah total: menghitungnya berarti membaca semua log yang cocok.
#[derive(Serialize)]
pub struct Page {
    items: Vec<Log>,
    next_cursor: Option<Cursor>,
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
}

/// Berlaku untuk satu transaksi. Rencana umum tidak bisa memakai indeks untuk filter yang boleh kosong,
/// dan batas waktu menjaga satu pencarian yang terlalu luas tidak membebani database.
pub const LIMITS: &str = "SELECT set_config('statement_timeout', '5000', true),
            set_config('plan_cache_mode', 'force_custom_plan', true)";

pub const QUERY: &str =
    "SELECT g.id, g.device_id, d.name AS device_name, p.id AS pop_id, p.name AS pop_name,
            host(g.source_ip) AS source_ip, g.facility, g.severity, g.hostname, g.app_name,
            g.message, g.parsed_event_type AS event, g.source_timestamp, g.received_at
     FROM (
         SELECT * FROM device_logs
         WHERE received_at >= $1 AND received_at < $2
           AND ($3::timestamptz IS NULL OR (received_at, id) < ($3, $4))
           AND ($5::uuid IS NULL OR device_id = $5)
           AND ($6::uuid IS NULL
                OR device_id = ANY (ARRAY(SELECT id FROM devices WHERE pop_id = $6)))
           AND ($7::smallint IS NULL OR severity <= $7)
           AND ($8::text IS NULL OR message ILIKE $8)
         ORDER BY received_at DESC, id DESC LIMIT $9
     ) g
     LEFT JOIN devices d ON d.id = g.device_id
     LEFT JOIN pops p ON p.id = d.pop_id
     ORDER BY g.received_at DESC, g.id DESC";

/// `%`, `_`, dan `\` dicari apa adanya.
fn pattern(text: &str) -> String {
    let mut pattern = String::from("%");
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

pub async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    ApiQuery(filter): ApiQuery<Filter>,
) -> ApiResult<Json<Page>> {
    let to = filter.to.unwrap_or_else(OffsetDateTime::now_utc);
    let from = match filter.from {
        Some(from) => from,
        None => to
            .checked_sub(DEFAULT_RANGE)
            .ok_or_else(|| ApiError::field("to", "di luar rentang"))?,
    };
    if from >= to {
        return Err(ApiError::field("from", "harus sebelum `to`"));
    }
    if to - from > MAX_RANGE {
        return Err(ApiError::field("from", "rentang maksimal 92 hari"));
    }
    // Partisi yang lebih baru dari halaman ini tidak perlu dibuka.
    let end = filter
        .cursor
        .and_then(|c| c.at.checked_add(Duration::MICROSECOND))
        .map_or(to, |end| end.min(to));
    let mut tx = state.db.begin().await?;
    sqlx::query(LIMITS).execute(&mut *tx).await?;
    let mut items: Vec<Log> = sqlx::query_as(QUERY)
        .bind(from)
        .bind(end)
        .bind(filter.cursor.map(|c| c.at))
        .bind(filter.cursor.map(|c| c.id))
        .bind(filter.device_id)
        .bind(filter.pop_id)
        .bind(filter.severity)
        .bind(filter.q.as_deref().map(pattern))
        .bind(filter.limit + 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(too_broad)?;
    tx.commit().await?;
    let next_cursor = cursor::next(&mut items, filter.limit, |log| Cursor {
        at: log.received_at,
        id: log.id,
    });
    Ok(Json(Page {
        items,
        next_cursor,
        from,
        to,
    }))
}

fn too_broad(error: sqlx::Error) -> ApiError {
    let code = error.as_database_error().and_then(|e| e.code());
    if code.is_some_and(|code| code == "57014") {
        tracing::warn!("pencarian log melewati batas waktu");
        return ApiError::field(
            "from",
            "pencarian terlalu luas; persempit waktu atau filternya",
        );
    }
    error.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_are_literal() {
        assert_eq!(pattern(r"100%_a\"), r"%100\%\_a\\%");
    }
}
