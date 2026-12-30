//! Pembaruan NMS dari web. API hanya menaruh berkas permintaan di `request/` dan membaca `status/`;
//! `deploy.sh` di server yang menjalankannya. Tidak ada masukan pengguna yang ikut dikirim.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use time::OffsetDateTime;

use crate::AppState;
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult};

const LOG_LINES: usize = 40;
const MAX_LOG: usize = 256 * 1024;

#[derive(Serialize)]
pub struct Status {
    /// `false` bila server dipasang tanpa `deploy.sh`.
    available: bool,
    current: Option<String>,
    /// Mis. `v1.0.2`. `None` untuk commit sebelum NMS bernomor versi.
    current_version: Option<String>,
    latest: Option<String>,
    latest_version: Option<String>,
    /// Versi yang masih dirakit GitHub, jadi belum bisa dipasang.
    building: Option<String>,
    /// Versi yang belum terpasang, terbaru dulu.
    commits: Vec<Commit>,
    #[serde(with = "time::serde::rfc3339::option")]
    checked_at: Option<OffsetDateTime>,
    check_error: Option<String>,
    /// Permintaan yang belum diambil server.
    #[serde(with = "time::serde::rfc3339::option")]
    requested_at: Option<OffsetDateTime>,
    run: Option<Run>,
}

#[derive(Serialize)]
struct Commit {
    id: String,
    version: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    subject: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum RunState {
    Running,
    Success,
    Failed,
}

#[derive(Serialize)]
struct Run {
    state: RunState,
    #[serde(with = "time::serde::rfc3339::option")]
    started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    finished_at: Option<OffsetDateTime>,
    /// Langkah terakhir yang dimulai.
    step: Option<String>,
    error: Option<String>,
    /// Akhir log, hanya bila gagal.
    log: Vec<String>,
}

/// `None` bila berkasnya belum ada.
async fn read(path: PathBuf) -> ApiResult<Option<String>> {
    match tokio::fs::read(&path).await {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ApiError::internal(format!("{}: {error}", path.display()))),
    }
}

fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .filter(|v| !v.is_empty())
}

fn moment(text: &str, key: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(value(text, key)?.parse().ok()?).ok()
}

fn commit(line: &str, versions: &HashMap<&str, &str>) -> Option<Commit> {
    let mut parts = line.splitn(3, '\t');
    let id = parts.next()?;
    Some(Commit {
        id: id.to_owned(),
        version: versions.get(id).map(|&v| v.to_owned()),
        at: OffsetDateTime::from_unix_timestamp(parts.next()?.parse().ok()?).ok()?,
        subject: parts.next()?.to_owned(),
    })
}

fn run(text: &str, log: &str) -> Option<Run> {
    let state = match value(text, "state")? {
        "running" => RunState::Running,
        "success" => RunState::Success,
        "failed" => RunState::Failed,
        _ => return None,
    };
    let log = log.get(log.ceil_char_boundary(log.len().saturating_sub(MAX_LOG))..)?;
    let last = |prefix: &str| {
        log.lines()
            .rev()
            .find_map(|l| l.strip_prefix(prefix))
            .map(str::to_owned)
    };
    let failed = state == RunState::Failed;
    let lines: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    Some(Run {
        state,
        started_at: moment(text, "started_at"),
        finished_at: moment(text, "finished_at"),
        step: last("==> "),
        error: if failed { last("GAGAL: ") } else { None },
        log: if failed {
            lines[lines.len().saturating_sub(LOG_LINES)..]
                .iter()
                .map(|l| (*l).to_owned())
                .collect()
        } else {
            Vec::new()
        },
    })
}

async fn load(dir: Option<&Path>) -> ApiResult<Status> {
    let mut status = Status {
        available: false,
        current: None,
        current_version: None,
        latest: None,
        latest_version: None,
        building: None,
        commits: Vec::new(),
        checked_at: None,
        check_error: None,
        requested_at: None,
        run: None,
    };
    let Some(dir) = dir else { return Ok(status) };
    let files = dir.join("status");
    status.current = read(files.join("deployed"))
        .await?
        .map(|text| text.trim().to_owned());
    // Ditulis pemasangan pertama yang mengenal fitur ini.
    status.available = status.current.is_some();
    if let Some(check) = read(files.join("check")).await? {
        status.latest = value(&check, "latest").map(str::to_owned);
        status.building = value(&check, "building").map(str::to_owned);
        status.checked_at = moment(&check, "checked_at");
        status.check_error = value(&check, "error").map(str::to_owned);
    }
    let versions = read(files.join("versions")).await?.unwrap_or_default();
    let versions: HashMap<_, _> = versions
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect();
    let version = |id: &Option<String>| Some((*versions.get(id.as_deref()?)?).to_owned());
    status.current_version = version(&status.current);
    status.latest_version = version(&status.latest);
    if status.latest != status.current {
        let commits = read(files.join("commits")).await?.unwrap_or_default();
        status.commits = commits
            .lines()
            .filter_map(|line| commit(line, &versions))
            .collect();
    }
    if let Some(text) = read(files.join("run")).await? {
        let log = read(files.join("log")).await?.unwrap_or_default();
        status.run = run(&text, &log);
    }
    status.requested_at = match tokio::fs::metadata(dir.join("request/update")).await {
        Ok(meta) => Some(meta.modified().map_err(ApiError::internal)?.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(ApiError::internal(error)),
    };
    Ok(status)
}

pub async fn get(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Status>> {
    load(state.update_dir.as_deref()).await.map(Json)
}

/// `false` bila permintaan yang sama masih menunggu.
async fn request(dir: &Path, name: &str) -> ApiResult<bool> {
    let path = dir.join("request").join(name);
    let mut options = tokio::fs::OpenOptions::new();
    match options.write(true).create_new(true).open(&path).await {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(ApiError::internal(format!("{}: {error}", path.display()))),
    }
}

const UNAVAILABLE: ApiError =
    ApiError::Conflict("pembaruan dari web belum aktif; jalankan deploy.sh di server sekali lagi");

async fn ready(state: &AppState) -> ApiResult<&Path> {
    let dir = state.update_dir.as_deref().ok_or(UNAVAILABLE)?;
    let status = load(Some(dir)).await?;
    if !status.available {
        return Err(UNAVAILABLE);
    }
    if status.run.is_some_and(|r| r.state == RunState::Running) {
        return Err(ApiError::Conflict("pembaruan sedang berjalan"));
    }
    Ok(dir)
}

pub async fn start(Admin(actor): Admin, State(state): State<AppState>) -> ApiResult<StatusCode> {
    let dir = ready(&state).await?;
    if !request(dir, "update").await? {
        return Err(ApiError::Conflict("pembaruan sudah diminta"));
    }
    tracing::warn!(audit = true, actor = %actor.id, "pembaruan NMS diminta dari web");
    Ok(StatusCode::ACCEPTED)
}

pub async fn check(_: Admin, State(state): State<AppState>) -> ApiResult<StatusCode> {
    request(ready(&state).await?, "check").await?;
    Ok(StatusCode::ACCEPTED)
}
