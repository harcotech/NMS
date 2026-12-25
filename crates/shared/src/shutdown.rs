//! Tunggu sinyal berhenti: Ctrl+C, atau SIGTERM (dikirim `docker stop`) di Unix.

use std::time::Duration;

use tokio::time::sleep;

use crate::AppError;

const CHECK: Duration = Duration::from_secs(5);
/// Memberi waktu pemilik jaringan menyala lagi; container ini hanya dicoba dimulai ulang sekali.
const LOST_CHECKS: u32 = 3;

pub async fn signal() -> Result<(), AppError> {
    // Dipasang deploy/vpn.yml pada container yang menumpang jaringan vpn-gateway.
    if std::env::var("SHARED_NETWORK").is_ok_and(|v| v == "true") {
        // Task sendiri dan langsung keluar: bagian lain bisa sedang menunggu database yang sudah tidak terjangkau.
        tokio::spawn(async {
            network_lost().await;
            tracing::error!(
                "jaringan vpn-gateway hilang; proses berhenti supaya dimulai ulang di jaringan yang baru"
            );
            std::process::exit(1);
        });
    }
    terminate().await
}

/// Bila vpn-gateway mulai ulang, container yang menumpang tertinggal di jaringan lama tanpa antarmuka Docker.
async fn network_lost() {
    let mut lost = 0;
    while lost < LOST_CHECKS {
        sleep(CHECK).await;
        lost = match tokio::fs::read_to_string("/proc/net/dev").await {
            Ok(table) if !has_uplink(&table) => lost + 1,
            Ok(_) => 0,
            Err(error) => {
                tracing::warn!(%error, "keadaan jaringan tidak bisa diperiksa");
                0
            }
        };
    }
}

fn has_uplink(table: &str) -> bool {
    table
        .lines()
        .filter_map(|line| line.split_once(':'))
        .any(|(name, _)| name.trim().starts_with("eth"))
}

#[cfg(unix)]
async fn terminate() -> Result<(), AppError> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = terminate.recv() => {}
    }
    Ok(())
}

#[cfg(not(unix))]
async fn terminate() -> Result<(), AppError> {
    tokio::signal::ctrl_c().await.map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::has_uplink;

    #[test]
    fn uplink_is_recognized() {
        let head = "Inter-|   Receive\n face |bytes\n    lo: 1 2\n   wg0: 1 2\n";
        assert!(!has_uplink(head));
        assert!(has_uplink(&format!("{head}  eth0: 5 6\n")));
    }
}
