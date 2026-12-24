//! Konfigurasi dari environment. Nilai wajib yang kosong membuat proses gagal start.

use std::fmt::Display;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::PgConnectOptions;

use crate::AppError;
use crate::crypto::SecretCipher;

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

/// Dipakai API dan worker.
pub struct CommonConfig {
    pub database: DatabaseConfig,
    pub cipher: SecretCipher,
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
    /// Kosong berarti notifikasi WhatsApp dimatikan.
    pub waha: Option<WahaConfig>,
}

/// Server WAHA untuk notifikasi WhatsApp.
pub struct WahaConfig {
    pub url: String,
    pub api_key: Option<SecretString>,
    pub session: String,
    pub chat_ids: Vec<String>,
    pub severities: &'static [&'static str],
}

impl WahaConfig {
    pub fn load() -> Result<Option<Self>, AppError> {
        Self::read(&from_env)
    }

    fn read(get: Lookup) -> Result<Option<Self>, AppError> {
        let filled = |name| {
            get(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let Some(url) = filled("WAHA_URL") else {
            return Ok(None);
        };
        let chat_ids = required(get, "WAHA_CHAT_IDS")?
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(chat_id)
            .collect::<Result<_, _>>()?;
        let severities: &[&str] = match filled("WAHA_MIN_SEVERITY").as_deref() {
            None | Some("critical") => &["critical"],
            Some("warning") => &["critical", "warning"],
            Some("info") => &["critical", "warning", "info"],
            Some(_) => {
                return Err(AppError::Config {
                    name: "WAHA_MIN_SEVERITY",
                    reason: "harus critical, warning, atau info".into(),
                });
            }
        };
        Ok(Some(Self {
            url,
            api_key: filled("WAHA_API_KEY").map(Into::into),
            session: filled("WAHA_SESSION").unwrap_or_else(|| "default".into()),
            chat_ids,
            severities,
        }))
    }
}

/// Terima ID chat WAHA, atau nomor telepon dengan kode negara.
fn chat_id(raw: &str) -> Result<String, AppError> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    let valid = match raw.split_once('@') {
        Some((id, "c.us" | "g.us" | "lid")) => digits(id),
        Some(_) => false,
        None => digits(raw) && !raw.starts_with('0') && !raw.contains('-'),
    };
    if !valid {
        return Err(AppError::Config {
            name: "WAHA_CHAT_IDS",
            reason: format!("'{raw}' harus seperti 6281234567890 atau 1234567890@g.us"),
        });
    }
    Ok(if raw.contains('@') {
        raw.to_owned()
    } else {
        format!("{raw}@c.us")
    })
}

impl WorkerConfig {
    pub fn load() -> Result<Self, AppError> {
        let get = &from_env;
        let max_concurrency = or_default(get, "SNMP_MAX_CONCURRENCY", 50)?;
        if max_concurrency == 0 {
            return Err(AppError::Config {
                name: "SNMP_MAX_CONCURRENCY",
                reason: "minimal 1".into(),
            });
        }
        let retention_days = or_default(get, "METRICS_RETENTION_DAYS", 30)?;
        if retention_days == 0 {
            return Err(AppError::Config {
                name: "METRICS_RETENTION_DAYS",
                reason: "minimal 1".into(),
            });
        }
        Ok(Self {
            retention_days,
            waha: WahaConfig::read(get)?,
            heartbeat: get("WORKER_HEARTBEAT_FILE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            common: CommonConfig::read(get)?,
            max_concurrency,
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
    fn waha_is_optional_but_must_be_complete() -> Result<(), AppError> {
        let read = |url: &str, chats: &str| {
            WahaConfig::read(&|name| match name {
                "WAHA_URL" => Some(url.to_owned()),
                "WAHA_CHAT_IDS" => Some(chats.to_owned()),
                _ => None,
            })
        };
        assert!(read("", "")?.is_none());
        assert!(read("http://waha:3000", "").is_err());
        assert!(read("http://waha:3000", "0812345").is_err());
        let config = read("http://waha:3000", "6281234, 12-34@g.us")?;
        let config = config.ok_or(AppError::Inconsistent("kosong"))?;
        assert_eq!(config.chat_ids, ["6281234@c.us", "12-34@g.us"]);
        assert_eq!(config.severities, ["critical"]);
        Ok(())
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
