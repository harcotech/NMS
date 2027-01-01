//! Satu perintah di perangkat lewat SSH, memakai klien OpenSSH yang terpasang.
//!
//! Password diserahkan lewat `SSH_ASKPASS` ke program ini sendiri (`askpass`), jadi tidak pernah ada di argumen atau
//! berkas. Kunci host dicatat saat login pertama, lalu wajib sama.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use tokio::process::Command;
use tokio::time::timeout;
use uuid::Uuid;

const PASSWORD: &str = "NMS_SSH_PASSWORD";
/// Nama tetap di berkas kunci host, supaya isinya tidak bergantung pada alamat perangkat.
const ALIAS: &str = "nms";
const LIMIT: Duration = Duration::from_secs(12);

pub struct Login {
    pub ip: IpAddr,
    pub port: u16,
    pub username: String,
    pub password: SecretString,
    /// `None`: percaya kunci yang ditunjukkan sekarang.
    pub host_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub output: String,
    pub host_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SshError {
    #[error(
        "perangkat tidak menjawab SSH; periksa izin SSH di MikroTik site, gateway perangkat, dan firewall-nya"
    )]
    Unreachable,
    #[error("perangkat menolak sambungan SSH; layanan SSH-nya mati atau memakai port lain")]
    Refused,
    #[error(
        "login SSH ditolak; periksa username, password, dan alamat yang diizinkan untuk user itu. MikroTik juga menolak \
         sementara bila terlalu sering login"
    )]
    Denied,
    #[error(
        "kunci SSH perangkat ini berubah. Bila perangkatnya memang diganti atau di-reset, simpan ulang loginnya; bila \
         tidak, jangan lanjutkan"
    )]
    HostKeyChanged,
    #[error("perangkat hanya mengenal enkripsi SSH lama yang tidak didukung")]
    NoCommonAlgorithm,
    /// Sudah masuk, lalu sambungannya hilang; perintahnya mungkin sudah dijalankan.
    #[error("perangkat tidak menjawab lagi setelah perintah dikirim")]
    Lost,
    #[error("SSH tidak bisa dijalankan di NMS; lihat log worker")]
    Local,
}

/// Dipanggil paling awal di `main`: saat `ssh` meminta password, program ini hanya mencetaknya lalu selesai.
pub fn askpass() -> bool {
    let Ok(password) = std::env::var(PASSWORD) else {
        return false;
    };
    println!("{password}");
    true
}

/// Jalankan `command` dan kembalikan yang dicetaknya.
pub async fn run(login: &Login, command: &str) -> Result<Reply, SshError> {
    let files = Files::new(login.host_key.as_deref())?;
    let askpass = std::env::current_exe().map_err(|e| local(&e))?;
    let mut ssh = Command::new("ssh");
    // `ssh` tidak perlu tahu rahasia NMS yang lain.
    ssh.env_clear()
        .envs(["PATH", "SystemRoot", "TMP"].map(|k| (k, std::env::var(k).unwrap_or_default())))
        .env("SSH_ASKPASS", askpass)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("DISPLAY", ":0")
        .env(PASSWORD, login.password.expose_secret())
        .args(["-F", "none", "-T", "-p", &login.port.to_string(), "-E"])
        .arg(&files.log);
    let check = match login.host_key {
        Some(_) => "StrictHostKeyChecking=yes",
        None => "StrictHostKeyChecking=accept-new",
    };
    for option in [
        check,
        &format!("UserKnownHostsFile=\"{}\"", files.known.display()),
        &format!("HostKeyAlias={ALIAS}"),
        "GlobalKnownHostsFile=none",
        "HashKnownHosts=no",
        "UpdateHostKeys=no",
        "PubkeyAuthentication=no",
        "PreferredAuthentications=password,keyboard-interactive",
        "NumberOfPasswordPrompts=1",
        "ConnectTimeout=6",
        "ServerAliveInterval=2",
        "ServerAliveCountMax=2",
        // Mencetak "Authenticated to", satu-satunya tanda bahwa perintahnya sempat dikirim.
        "LogLevel=VERBOSE",
    ] {
        ssh.args(["-o", option]);
    }
    let child = ssh
        .args(["-l", &login.username, "--", &login.ip.to_string(), command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| local(&e))?;
    let done = timeout(LIMIT, child.wait_with_output()).await;
    let messages = read(&files.log)?;
    let Ok(done) = done else {
        return Err(match explain(None, &messages) {
            Some(SshError::Local) | None => SshError::Unreachable,
            Some(error) => error,
        });
    };
    let done = done.map_err(|e| local(&e))?;
    if let Some(error) = explain(done.status.code(), &messages) {
        if matches!(error, SshError::Local) {
            tracing::error!(messages = %messages.trim(), "ssh gagal");
        }
        return Err(error);
    }
    Ok(Reply {
        output: String::from_utf8_lossy(&done.stdout).replace('\r', ""),
        host_key: files.host_key()?,
    })
}

fn local(error: &std::io::Error) -> SshError {
    tracing::error!(%error, "ssh tidak bisa dijalankan");
    SshError::Local
}

fn read(path: &Path) -> Result<String, SshError> {
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|e| local(&e))
}

/// 255 berarti `ssh` sendiri yang gagal; kode lain milik perintahnya, dan RouterOS memakainya tidak konsisten.
fn explain(code: Option<i32>, messages: &str) -> Option<SshError> {
    if code.is_some_and(|code| code != 255) {
        return None;
    }
    let has = |text: &str| messages.contains(text);
    Some(if has("Authenticated to ") {
        SshError::Lost
    } else if has("Host key verification failed") || has("IDENTIFICATION HAS CHANGED") {
        SshError::HostKeyChanged
    } else if has("Permission denied") || has("Too many authentication failures") {
        SshError::Denied
    } else if has("Unable to negotiate") {
        SshError::NoCommonAlgorithm
    } else if has("Connection refused") {
        SshError::Refused
    } else if has("timed out")
        || has("No route to host")
        || has("unreachable")
        || has("closed by")
        || has("Connection reset")
    {
        SshError::Unreachable
    } else {
        SshError::Local
    })
}

/// Berkas sementara milik satu sambungan; dihapus lagi sesudahnya.
struct Files {
    known: PathBuf,
    log: PathBuf,
}

impl Files {
    fn new(key: Option<&str>) -> Result<Self, SshError> {
        let path = |name: &str| std::env::temp_dir().join(format!("nms-{name}-{}", Uuid::new_v4()));
        let files = Self {
            known: path("ssh-hosts"),
            log: path("ssh-log"),
        };
        let known = key
            .map(|key| format!("{ALIAS} {key}\n"))
            .unwrap_or_default();
        std::fs::write(&files.known, known).map_err(|e| local(&e))?;
        std::fs::write(&files.log, "").map_err(|e| local(&e))?;
        Ok(files)
    }

    fn host_key(&self) -> Result<String, SshError> {
        read(&self.known)?
            .lines()
            .find_map(|line| line.strip_prefix(ALIAS)?.strip_prefix(' '))
            .map(|key| key.trim().to_owned())
            .ok_or(SshError::Local)
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for path in [&self.known, &self.log] {
            if let Err(error) = std::fs::remove_file(path) {
                tracing::warn!(%error, "berkas SSH sementara tidak terhapus");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kalimatnya disalin dari OpenSSH 10 terhadap RouterOS 7.25.3.
    #[test]
    fn ssh_failures_are_told_apart() {
        let denied = "nms@192.0.2.1: Permission denied (publickey,password).";
        let changed = "Host key for nms has changed and you have requested strict checking.\nHost key verification failed.";
        let lost = "Authenticated to 192.0.2.1 ([192.0.2.1]:22) using \"password\".\nTimeout, server 192.0.2.1 not responding.";
        for (messages, expected) in [
            (denied, SshError::Denied),
            (changed, SshError::HostKeyChanged),
            (lost, SshError::Lost),
            (
                "ssh: connect to host 192.0.2.1 port 22: Connection refused",
                SshError::Refused,
            ),
            (
                "ssh: connect to host 192.0.2.1 port 22: Connection timed out",
                SshError::Unreachable,
            ),
            (
                "Unable to negotiate with 192.0.2.1 port 22: no matching key exchange method found.",
                SshError::NoCommonAlgorithm,
            ),
            ("apa pun", SshError::Local),
        ] {
            assert_eq!(explain(Some(255), messages), Some(expected), "{messages}");
        }
        assert_eq!(explain(Some(0), lost), None);
        assert_eq!(explain(Some(1), ""), None, "galat perintah, bukan SSH");
        assert_eq!(explain(None, denied), Some(SshError::Denied));
    }
}
