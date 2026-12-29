//! Konfigurasi dari environment. Nilai wajib yang kosong membuat proses gagal start.

use std::fmt::Display;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use ipnet::IpNet;
use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::PgConnectOptions;

use crate::AppError;
use crate::channels;
use crate::crypto::SecretCipher;
use crate::timezone::AppTimezone;

/// Baca `.env` bila ada. Variabel yang sudah diset di environment tetap menang.
pub fn load_dotenv() -> Result<(), AppError> {
    match dotenvy::dotenv() {
        Ok(_) => Ok(()),
        Err(e) if e.not_found() => Ok(()),
        // Error parsing memuat isi baris, yang bisa berupa secret, jadi tidak diteruskan.
        Err(_) => Err(AppError::Config {
            name: ".env",
            reason: "tidak bisa dibaca; periksa format NAMA=nilai".into(),
        }),
    }
}

/// Dipakai semua proses.
pub struct CommonConfig {
    pub database: DatabaseConfig,
    pub cipher: SecretCipher,
    pub timezone: AppTimezone,
}

pub struct DatabaseConfig {
    pub options: PgConnectOptions,
    pub max_connections: u32,
}

pub struct ApiConfig {
    pub common: CommonConfig,
    pub bind_addr: SocketAddr,
    pub auth: AuthConfig,
    pub cors_origins: Vec<String>,
    /// Percayai `X-Real-IP`. Hanya aman bila API tidak bisa dicapai selain lewat proxy.
    pub trust_proxy: bool,
    /// Folder permintaan dan status pembaruan dari web; diisi oleh `deploy/behind-proxy.yml`.
    pub update_dir: Option<std::path::PathBuf>,
}

pub struct AuthConfig {
    pub jwt_secret: SecretString,
    pub access_ttl: Duration,
    pub refresh_ttl: Duration,
    /// Cookie refresh hanya dikirim lewat HTTPS. Matikan hanya untuk pengembangan lokal.
    pub cookie_secure: bool,
}

pub struct WorkerConfig {
    pub common: CommonConfig,
    pub max_concurrency: usize,
    pub snmp: crate::snmp::Policy,
    pub retention_days: u16,
    /// Disentuh setiap kali daftar perangkat berhasil dimuat, untuk healthcheck container.
    pub heartbeat: Option<PathBuf>,
    pub notify: NotifyConfig,
}

/// Penerima SNMP trap dan syslog.
pub struct CollectorConfig {
    pub common: CommonConfig,
    pub trap_bind: SocketAddr,
    pub syslog_udp_bind: SocketAddr,
    pub syslog_tcp_bind: SocketAddr,
    /// Pengirim di luar jaringan ini diabaikan. Hanya boleh kosong bila `allow_vpn`.
    pub allowed: Vec<IpNet>,
    /// Terima juga semua jaringan site VPN yang aktif, mengikuti perubahannya.
    pub allow_vpn: bool,
    /// Batas log per perangkat per detik.
    pub max_logs_per_device: u32,
    pub retention_days: u16,
    /// Batas ukuran semua log di database, dalam MB. Hari tertua dibuang lebih awal bila terlampaui.
    pub max_log_mb: u32,
    /// Disentuh setiap kali heartbeat tersimpan, untuk healthcheck container.
    pub heartbeat: Option<PathBuf>,
}

impl CollectorConfig {
    pub fn load() -> Result<Self, AppError> {
        Self::read(&from_env)
    }

    fn read(get: Lookup) -> Result<Self, AppError> {
        let any = |port| SocketAddr::from(([0, 0, 0, 0], port));
        let allow_vpn = or_default(get, "COLLECTOR_ALLOW_VPN", false)?;
        let allowed = get("COLLECTOR_ALLOWED_CIDRS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(|c| {
                c.parse().map_err(|_| AppError::Config {
                    name: "COLLECTOR_ALLOWED_CIDRS",
                    reason: format!("'{c}' harus seperti 192.168.10.0/24"),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if allowed.is_empty() && !allow_vpn {
            return Err(AppError::Config {
                name: "COLLECTOR_ALLOWED_CIDRS",
                reason: "wajib diisi".into(),
            });
        }
        Ok(Self {
            common: CommonConfig::read(get)?,
            trap_bind: or_default(get, "COLLECTOR_TRAP_BIND", any(1162))?,
            syslog_udp_bind: or_default(get, "COLLECTOR_SYSLOG_UDP_BIND", any(5514))?,
            syslog_tcp_bind: or_default(get, "COLLECTOR_SYSLOG_TCP_BIND", any(5514))?,
            allowed,
            allow_vpn,
            max_logs_per_device: at_least_one(get, "COLLECTOR_MAX_LOGS_PER_DEVICE", 200)?,
            retention_days: at_least_one(get, "SYSLOG_RETENTION_DAYS", 14)?,
            max_log_mb: at_least_one(get, "SYSLOG_MAX_MB", 4000)?,
            heartbeat: get("COLLECTOR_HEARTBEAT_FILE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        })
    }
}

/// Pengelola antarmuka WireGuard.
pub struct VpnConfig {
    pub common: CommonConfig,
    pub listen_port: u16,
    /// Disentuh setiap kali konfigurasi berhasil dipasang, untuk healthcheck container.
    pub heartbeat: Option<PathBuf>,
}

impl VpnConfig {
    pub fn load() -> Result<Self, AppError> {
        let get: Lookup = &from_env;
        Ok(Self {
            common: CommonConfig::read(get)?,
            listen_port: at_least_one(get, "VPN_PORT", 51820)?,
            heartbeat: get("VPN_HEARTBEAT_FILE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        })
    }
}

/// Kanal notifikasi yang diatur lewat `.env`.
pub struct NotifyConfig {
    pub waha: Option<WahaConfig>,
    pub telegram: Option<TelegramConfig>,
}

/// Server WAHA untuk notifikasi WhatsApp.
pub struct WahaConfig {
    pub url: String,
    pub api_key: Option<SecretString>,
    pub session: String,
    pub chat_ids: Vec<String>,
    pub min_severity: &'static str,
}

/// Cadangan bila WhatsApp gagal, atau kanal utama bila WhatsApp tidak diatur.
pub struct TelegramConfig {
    pub token: SecretString,
    pub chat_id: String,
}

impl NotifyConfig {
    pub fn read(get: Lookup) -> Result<Self, AppError> {
        Ok(Self {
            waha: WahaConfig::read(get)?,
            telegram: TelegramConfig::read(get)?,
        })
    }
}

/// Nilai pertama yang terisi.
fn filled(get: Lookup, names: &[&'static str]) -> Option<String> {
    names
        .iter()
        .filter_map(|name| get(name))
        .map(|v| v.trim().to_owned())
        .find(|v| !v.is_empty())
}

impl WahaConfig {
    /// Nama `WAHA_*` dari versi sebelumnya masih dibaca.
    fn read(get: Lookup) -> Result<Option<Self>, AppError> {
        let invalid = |name, reason: String| Err(AppError::Config { name, reason });
        let Some(url) = filled(get, &["WA_BASE_URL", "WAHA_URL"]) else {
            return Ok(None);
        };
        if !channels::is_base_url(&url) {
            let reason = "harus berupa http://... atau https://...".into();
            return invalid("WA_BASE_URL", reason);
        }
        if filled(get, &["WA_PROVIDER"]).is_some_and(|p| p != "waha") {
            return invalid("WA_PROVIDER", "baru mendukung waha".into());
        }
        let mut chat_ids = Vec::new();
        let targets = filled(get, &["WA_GROUP_ID", "WAHA_CHAT_IDS"]).unwrap_or_default();
        for raw in targets.split(',').map(str::trim).filter(|c| !c.is_empty()) {
            let Some(target) = channels::whatsapp_target(raw) else {
                let reason = format!("'{raw}' harus seperti 1234567890@g.us atau 6281234567890");
                return invalid("WA_GROUP_ID", reason);
            };
            if !chat_ids.contains(&target) {
                chat_ids.push(target);
            }
        }
        if chat_ids.is_empty() {
            return invalid("WA_GROUP_ID", "wajib diisi".into());
        }
        let session =
            filled(get, &["WA_SESSION", "WAHA_SESSION"]).unwrap_or_else(|| "default".into());
        if !channels::is_session(&session) {
            return invalid("WA_SESSION", "hanya huruf, angka, _ dan -".into());
        }
        let severity = filled(get, &["WA_MIN_SEVERITY", "WAHA_MIN_SEVERITY"]);
        let min_severity = match severity.as_deref() {
            None | Some("critical") => "critical",
            Some("warning") => "warning",
            Some("info") => "info",
            Some(_) => {
                let reason = "harus critical, warning, atau info".into();
                return invalid("WA_MIN_SEVERITY", reason);
            }
        };
        Ok(Some(Self {
            url,
            api_key: filled(get, &["WA_API_KEY", "WAHA_API_KEY"]).map(Into::into),
            session,
            chat_ids,
            min_severity,
        }))
    }
}

impl TelegramConfig {
    fn read(get: Lookup) -> Result<Option<Self>, AppError> {
        let invalid = |name, reason: &str| AppError::Config {
            name,
            reason: reason.into(),
        };
        let Some(token) = filled(get, &["TELEGRAM_BOT_TOKEN"]).map(SecretString::from) else {
            return Ok(None);
        };
        if !channels::is_telegram_token(&token) {
            return Err(invalid("TELEGRAM_BOT_TOKEN", "bukan token bot yang sah"));
        }
        let chat_id = filled(get, &["TELEGRAM_CHAT_ID"])
            .filter(|id| channels::is_telegram_target(id))
            .ok_or_else(|| invalid("TELEGRAM_CHAT_ID", "harus berupa ID chat atau @nama_kanal"))?;
        Ok(Some(Self { token, chat_id }))
    }
}

impl WorkerConfig {
    pub fn load() -> Result<Self, AppError> {
        let get = &from_env;
        Ok(Self {
            retention_days: at_least_one(get, "METRICS_RETENTION_DAYS", 30)?,
            notify: NotifyConfig::read(get)?,
            heartbeat: get("WORKER_HEARTBEAT_FILE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            common: CommonConfig::read(get)?,
            max_concurrency: at_least_one(get, "SNMP_MAX_CONCURRENCY", 50)?,
            snmp: crate::snmp::Policy {
                timeout: Duration::from_millis(or_default(get, "SNMP_TIMEOUT_MS", 3000)?),
                retries: or_default(get, "SNMP_MAX_RETRIES", 2)?,
            },
        })
    }
}

const MIN_JWT_SECRET: usize = 32;

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn from_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

impl DatabaseConfig {
    pub fn load() -> Result<Self, AppError> {
        Self::read(&from_env)
    }

    fn read(get: Lookup) -> Result<Self, AppError> {
        let url = SecretString::from(required(get, "DATABASE_URL")?);
        let options = url
            .expose_secret()
            .parse()
            // Error aslinya bisa mengutip URL beserta password.
            .map_err(|_| AppError::Config {
                name: "DATABASE_URL",
                reason: "bukan URL PostgreSQL yang valid".into(),
            })?;
        let max_connections = or_default(get, "DATABASE_MAX_CONNECTIONS", 10)?;
        if max_connections == 0 {
            return Err(AppError::Config {
                name: "DATABASE_MAX_CONNECTIONS",
                reason: "harus lebih dari 0".into(),
            });
        }
        Ok(Self {
            options,
            max_connections,
        })
    }
}

impl CommonConfig {
    pub fn load() -> Result<Self, AppError> {
        Self::read(&from_env)
    }

    fn read(get: Lookup) -> Result<Self, AppError> {
        let key = SecretString::from(required(get, "SNMP_CRYPTO_KEY")?);
        Ok(Self {
            database: DatabaseConfig::read(get)?,
            cipher: SecretCipher::from_base64(&key)?,
            timezone: AppTimezone::parse(
                get("APP_TIMEZONE")
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or("Asia/Jakarta"),
            )?,
        })
    }
}

impl ApiConfig {
    pub fn load() -> Result<Self, AppError> {
        Self::read(&from_env)
    }

    fn read(get: Lookup) -> Result<Self, AppError> {
        Ok(Self {
            common: CommonConfig::read(get)?,
            bind_addr: or_default(
                get,
                "API_BIND_ADDR",
                SocketAddr::from(([127, 0, 0, 1], 8080)),
            )?,
            auth: AuthConfig::read(get)?,
            trust_proxy: or_default(get, "TRUST_PROXY", false)?,
            update_dir: get("UPDATE_DIR")
                .filter(|v| !v.trim().is_empty())
                .map(Into::into),
            cors_origins: get("CORS_ALLOWED_ORIGINS")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|o| !o.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }
}

impl AuthConfig {
    fn read(get: Lookup) -> Result<Self, AppError> {
        let secret = required(get, "JWT_SECRET")?;
        if secret.len() < MIN_JWT_SECRET {
            return Err(AppError::Config {
                name: "JWT_SECRET",
                reason: format!("minimal {MIN_JWT_SECRET} karakter"),
            });
        }
        Ok(Self {
            jwt_secret: secret.into(),
            access_ttl: Duration::from_secs(or_default(get, "JWT_ACCESS_TTL_SECONDS", 900)?),
            refresh_ttl: Duration::from_secs(or_default(
                get,
                "JWT_REFRESH_TTL_SECONDS",
                7 * 24 * 3600,
            )?),
            cookie_secure: or_default(get, "COOKIE_SECURE", true)?,
        })
    }
}

fn required(get: Lookup, name: &'static str) -> Result<String, AppError> {
    get(name)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| AppError::Config {
            name,
            reason: "wajib diisi".into(),
        })
}

fn or_default<T>(get: Lookup, name: &'static str, default: T) -> Result<T, AppError>
where
    T: FromStr,
    T::Err: Display,
{
    match get(name).filter(|v| !v.trim().is_empty()) {
        None => Ok(default),
        Some(raw) => raw.trim().parse().map_err(|e: T::Err| AppError::Config {
            name,
            reason: format!("tidak valid: {e}"),
        }),
    }
}

/// Bilangan bulat yang tidak boleh nol.
fn at_least_one<T>(get: Lookup, name: &'static str, default: T) -> Result<T, AppError>
where
    T: FromStr + Default + PartialEq,
    T::Err: Display,
{
    let value = or_default(get, name, default)?;
    if value == T::default() {
        return Err(AppError::Config {
            name,
            reason: "minimal 1".into(),
        });
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const URL: &str = "postgres://nms:rahasia-db@localhost:5432/nms";
    const JWT: (&str, &str) = ("JWT_SECRET", "0123456789abcdef0123456789abcdef");

    fn read(vars: &[(&str, &str)]) -> Result<ApiConfig, AppError> {
        ApiConfig::read(&|name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_owned())
        })
    }

    fn error(vars: &[(&str, &str)]) -> String {
        read(vars).err().map(|e| e.to_string()).unwrap_or_default()
    }

    #[test]
    fn reads_values_and_defaults() -> Result<(), AppError> {
        let config = read(&[("DATABASE_URL", URL), ("SNMP_CRYPTO_KEY", KEY), JWT])?;
        assert!(config.auth.cookie_secure);
        assert_eq!(config.auth.access_ttl.as_secs(), 900);
        assert_eq!(config.bind_addr.to_string(), "127.0.0.1:8080");
        assert_eq!(config.common.database.max_connections, 10);
        assert_eq!(config.common.database.options.get_host(), "localhost");
        Ok(())
    }

    #[test]
    fn notification_channels_are_optional_but_must_be_complete() -> Result<(), AppError> {
        let read = |values: &[(&str, &str)]| {
            NotifyConfig::read(&|name| {
                let found = values.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| (*value).to_owned())
            })
        };
        let empty = read(&[("WA_PROVIDER", "waha"), ("WA_BASE_URL", "")])?;
        assert!(empty.waha.is_none() && empty.telegram.is_none());
        let url = ("WAHA_URL", "http://waha:3000");
        assert!(read(&[url]).is_err());
        assert!(read(&[url, ("WAHA_CHAT_IDS", "0812345")]).is_err());
        assert!(read(&[url, ("WA_GROUP_ID", "1@g.us"), ("WA_PROVIDER", "fonnte")]).is_err());
        assert!(read(&[("TELEGRAM_BOT_TOKEN", "1:a")]).is_err());
        let old = read(&[url, ("WAHA_CHAT_IDS", "6281234, 12-34@g.us")])?;
        let old = old.waha.ok_or(AppError::Inconsistent("kosong"))?;
        assert_eq!(old.chat_ids, ["6281234@c.us", "12-34@g.us"]);
        assert_eq!(old.min_severity, "critical");
        // Nama baru menang.
        let new = [
            url,
            ("WA_BASE_URL", "http://baru:3000"),
            ("WA_GROUP_ID", "1@g.us"),
        ];
        let new = read(&new)?.waha.ok_or(AppError::Inconsistent("kosong"))?;
        assert_eq!(new.url, "http://baru:3000");
        Ok(())
    }

    #[test]
    fn collector_requires_allowed_networks() -> Result<(), AppError> {
        let read = |cidrs: &str, limit: &str| {
            CollectorConfig::read(&|name| {
                let value = match name {
                    "DATABASE_URL" => URL,
                    "SNMP_CRYPTO_KEY" => KEY,
                    "COLLECTOR_ALLOWED_CIDRS" => cidrs,
                    "COLLECTOR_MAX_LOGS_PER_DEVICE" => limit,
                    _ => return None,
                };
                Some(value.to_owned())
            })
        };
        let config = read("192.168.10.0/24, 10.99.10.2/32", "")?;
        assert_eq!(config.allowed.len(), 2);
        assert_eq!(config.trap_bind.port(), 1162);
        assert_eq!(config.syslog_udp_bind.port(), 5514);
        assert_eq!(config.retention_days, 14);
        for cidrs in ["", " , ", "192.168.10.1", "bukan/24"] {
            assert!(read(cidrs, "").is_err(), "{cidrs}");
        }
        assert!(read("10.0.0.0/8", "0").is_err());
        // Dengan VPN, daftarnya datang dari database.
        let vpn = CollectorConfig::read(&|name| match name {
            "DATABASE_URL" => Some(URL.into()),
            "SNMP_CRYPTO_KEY" => Some(KEY.into()),
            "COLLECTOR_ALLOW_VPN" => Some("true".into()),
            _ => None,
        })?;
        assert!(vpn.allow_vpn && vpn.allowed.is_empty());
        Ok(())
    }

    #[test]
    fn timezone_defaults_to_jakarta_and_rejects_typos() {
        let base = [("DATABASE_URL", URL), ("SNMP_CRYPTO_KEY", KEY), JWT];
        assert!(read(&base).is_ok());
        let typo = [base[0], base[1], base[2], ("APP_TIMEZONE", "Asia/Jakartaa")];
        assert!(error(&typo).contains("APP_TIMEZONE"));
    }

    #[test]
    fn missing_or_blank_secrets_stop_startup() {
        assert!(error(&[("SNMP_CRYPTO_KEY", KEY), JWT]).contains("DATABASE_URL wajib"));
        let blank = [("DATABASE_URL", URL), ("SNMP_CRYPTO_KEY", " ")];
        assert!(error(&blank).contains("SNMP_CRYPTO_KEY wajib"));
    }

    #[test]
    fn invalid_values_are_rejected_without_leaking_them() {
        let bad_url = "bukan-url-rahasia-db";
        let message = error(&[("DATABASE_URL", bad_url), ("SNMP_CRYPTO_KEY", KEY), JWT]);
        assert!(message.contains("DATABASE_URL"));
        assert!(!message.contains("rahasia-db"));

        let short = [("DATABASE_URL", URL), ("SNMP_CRYPTO_KEY", "cmFoYXNpYQ==")];
        assert!(!error(&short).is_empty());
        assert!(!error(&short).contains("cmFoYXNpYQ"));

        let jwt = [
            ("DATABASE_URL", URL),
            ("SNMP_CRYPTO_KEY", KEY),
            ("JWT_SECRET", "pendek"),
        ];
        assert!(error(&jwt).contains("JWT_SECRET minimal"));

        let addr = [
            ("DATABASE_URL", URL),
            ("SNMP_CRYPTO_KEY", KEY),
            ("API_BIND_ADDR", "salah"),
        ];
        assert!(error(&addr).contains("API_BIND_ADDR"));
    }
}
