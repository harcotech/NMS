//! Tunggu sinyal berhenti: Ctrl+C, atau SIGTERM (dikirim `docker stop`) di Unix.

use crate::AppError;

#[cfg(unix)]
pub async fn signal() -> Result<(), AppError> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = terminate.recv() => {}
    }
    Ok(())
}

#[cfg(not(unix))]
pub async fn signal() -> Result<(), AppError> {
    tokio::signal::ctrl_c().await.map_err(Into::into)
}
