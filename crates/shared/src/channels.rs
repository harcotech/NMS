//! Kanal notifikasi. Alamat gateway dan token selalu terenkripsi di database.

use secrecy::{ExposeSecret, SecretString};
use sqlx::{PgConnection, PgPool};
use url::{Host, Url};
use uuid::Uuid;

use crate::AppError;
use crate::config::NotifyConfig;
use crate::crypto::{CryptoError, SecretCipher};
use crate::services::check_url;

/// Kolom rahasia; ciphertext terikat ke kanal dan kolomnya.
#[derive(Clone, Copy)]
pub enum Field {
    BaseUrl,
    Secret,
}

impl Field {
    fn context(self, channel: Uuid) -> String {
        let column = match self {
            Self::BaseUrl => "base_url",
            Self::Secret => "secret",
        };
        format!("{channel}:{column}")
    }

    pub fn seal(
        self,
        cipher: &SecretCipher,
        channel: Uuid,
        value: &SecretString,
    ) -> Result<Vec<u8>, CryptoError> {
        cipher.encrypt(value, &self.context(channel))
    }

    fn open(
        self,
        cipher: &SecretCipher,
        channel: Uuid,
        stored: Option<Vec<u8>>,
    ) -> Result<Option<SecretString>, CryptoError> {
        stored
            .map(|stored| cipher.decrypt(&stored, &self.context(channel)))
            .transpose()
    }
}

pub struct Channel {
    pub id: Uuid,
    pub name: String,
    pub provider: String,
    pub session: Option<String>,
    pub target: String,
    pub base_url: Option<SecretString>,
    pub secret: Option<SecretString>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    provider: String,
    session: Option<String>,
    target: String,
    base_url_enc: Option<Vec<u8>>,
    secret_enc: Option<Vec<u8>>,
}

/// Kosong bila kanal sudah dihapus atau dimatikan.
pub async fn load(
    db: &PgPool,
    cipher: &SecretCipher,
    id: Uuid,
) -> Result<Option<Channel>, AppError> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT id, name, provider, session, target, base_url_enc, secret_enc
         FROM notification_channels WHERE id = $1 AND enabled",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(Channel {
        base_url: Field::BaseUrl.open(cipher, id, row.base_url_enc)?,
        secret: Field::Secret.open(cipher, id, row.secret_enc)?,
        id: row.id,
        name: row.name,
        provider: row.provider,
        session: row.session,
        target: row.target,
    }))
}

/// ID chat WhatsApp, atau nomor telepon dengan kode negara.
pub fn whatsapp_target(raw: &str) -> Option<String> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    match raw.split_once('@') {
        Some((id, "c.us" | "g.us" | "lid")) if digits(id) => Some(raw.to_owned()),
        None if digits(raw) && !raw.starts_with('0') && !raw.contains('-') => {
            Some(format!("{raw}@c.us"))
        }
        _ => None,
    }
}

/// ID chat Telegram (grup diawali minus) atau `@nama_kanal`.
pub fn is_telegram_target(raw: &str) -> bool {
    match raw.strip_prefix('@') {
        Some(name) => {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }
        None => raw.parse::<i64>().is_ok(),
    }
}

/// Token bot menjadi bagian dari alamat, jadi karakter lain ditolak.
pub fn is_telegram_token(raw: &SecretString) -> bool {
    let raw = raw.expose_secret();
    raw.contains(':')
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-'))
}

/// Nama sesi WAHA; menjadi bagian dari alamat.
pub fn is_session(raw: &str) -> bool {
    (1..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Alamat LAN dan VPN boleh. Link-local ditolak: di server sewaan, 169.254.169.254 memberi kredensial server.
pub fn is_base_url(raw: &str) -> bool {
    if raw.contains(|c: char| c.is_whitespace() || matches!(c, '@' | '?' | '#' | '\\')) {
        return false;
    }
    // Pengurai ini juga mengenali bentuk lain dari alamat yang sama, mis. desimal dan heksadesimal.
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    let host_allowed = match url.host() {
        Some(Host::Ipv4(ip)) => !ip.is_link_local(),
        Some(Host::Ipv6(ip)) => {
            !ip.is_unicast_link_local() && !ip.to_ipv4().is_some_and(|ip| ip.is_link_local())
        }
        Some(Host::Domain(name)) => !name.is_empty(),
        None => false,
    };
    matches!(url.scheme(), "http" | "https") && host_allowed
}

/// Alamat relay sirine tanpa `http://`, boleh dengan port. Tujuannya dibatasi seperti pemeriksaan layanan.
pub fn is_relay_address(raw: &str) -> bool {
    !raw.contains(['/', '?', '#', '@']) && check_url(&format!("http://{raw}")).is_ok()
}

/// Pesan yang belum terkirim tidak boleh muncul mendadak saat kanalnya dinyalakan lagi.
pub async fn retire(tx: &mut PgConnection, channels: &[Uuid]) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE notification_outbox SET status = 'dead', last_error = 'kanal dimatikan'
         WHERE channel_id = ANY($1) AND status IN ('pending', 'failed')",
    )
    .bind(channels)
    .execute(tx)
    .await
    .map(drop)
}

struct Wanted<'a> {
    name: String,
    provider: &'static str,
    target: &'a str,
    base_url: Option<SecretString>,
    session: Option<&'a str>,
    secret: Option<&'a SecretString>,
    min_severity: &'static str,
    is_fallback: bool,
}

/// Samakan kanal dengan `.env`. Yang tidak lagi ada di sana dimatikan; kanal dari API tidak disentuh.
pub async fn sync_env(
    db: &PgPool,
    cipher: &SecretCipher,
    config: &NotifyConfig,
) -> Result<usize, AppError> {
    let mut wanted = Vec::new();
    if let Some(waha) = &config.waha {
        for target in &waha.chat_ids {
            wanted.push(Wanted {
                name: format!("WhatsApp {target} (.env)"),
                provider: "waha",
                target,
                base_url: Some(waha.url.clone().into()),
                session: Some(&waha.session),
                secret: waha.api_key.as_ref(),
                min_severity: waha.min_severity,
                is_fallback: false,
            });
        }
    }
    if let Some(telegram) = &config.telegram {
        wanted.push(Wanted {
            name: format!("Telegram {} (.env)", telegram.chat_id),
            provider: "telegram",
            target: &telegram.chat_id,
            base_url: None,
            session: None,
            secret: Some(&telegram.token),
            min_severity: "critical",
            // Tanpa WhatsApp, Telegram menjadi kanal utama.
            is_fallback: config.waha.is_some(),
        });
    }
    let mut tx = db.begin().await?;
    let mut ids = Vec::new();
    for channel in &wanted {
        let id: Uuid = sqlx::query_scalar(
            "SELECT coalesce((SELECT id FROM notification_channels
                              WHERE from_env AND provider = $1 AND target = $2),
                             gen_random_uuid())",
        )
        .bind(channel.provider)
        .bind(channel.target)
        .fetch_one(&mut *tx)
        .await?;
        let seal = |field: Field, value: Option<&SecretString>| {
            value.map(|v| field.seal(cipher, id, v)).transpose()
        };
        sqlx::query(
            "INSERT INTO notification_channels (id, name, provider, base_url_enc, session, target,
                                                secret_enc, min_severity, is_fallback, from_env)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, true)
             ON CONFLICT (id) DO UPDATE SET base_url_enc = excluded.base_url_enc,
                 session = excluded.session, secret_enc = excluded.secret_enc,
                 min_severity = excluded.min_severity, is_fallback = excluded.is_fallback,
                 enabled = true",
        )
        .bind(id)
        .bind(&channel.name)
        .bind(channel.provider)
        .bind(seal(Field::BaseUrl, channel.base_url.as_ref())?)
        .bind(channel.session)
        .bind(channel.target)
        .bind(seal(Field::Secret, channel.secret)?)
        .bind(channel.min_severity)
        .bind(channel.is_fallback)
        .execute(&mut *tx)
        .await?;
        ids.push(id);
    }
    // Yang sudah dikirim versi sebelum antrean ini ada tidak dikirim lagi, dan kabar pulihnya tetap menyusul.
    sqlx::query(
        "INSERT INTO notification_outbox (channel_id, alert_id, dedup_key, payload_json, status,
                                          sent_at)
         SELECT c.id, n.alert_id, 'alert:' || n.alert_id || ':' || n.kind,
                jsonb_build_object('text', a.message), 'sent', n.sent_at
         FROM alert_notifications n
         JOIN alerts a ON a.id = n.alert_id
         JOIN notification_channels c ON c.from_env AND c.provider = 'waha' AND c.target = n.chat_id
         WHERE a.status <> 'resolved' OR a.resolved_at > now() - interval '1 day'
         ON CONFLICT (channel_id, dedup_key) DO NOTHING",
    )
    .execute(&mut *tx)
    .await?;
    let removed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE notification_channels SET enabled = false
         WHERE from_env AND enabled AND NOT id = ANY($1) RETURNING id",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    retire(&mut tx, &removed).await?;
    tx.commit().await?;
    Ok(ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_are_checked() {
        assert_eq!(whatsapp_target("6281234").as_deref(), Some("6281234@c.us"));
        assert_eq!(whatsapp_target("12-3@g.us").as_deref(), Some("12-3@g.us"));
        for bad in ["", "0812", "x@g.us", "1@evil.us", "1-2"] {
            assert_eq!(whatsapp_target(bad), None, "{bad}");
        }
        assert!(is_telegram_target("-1001234") && is_telegram_target("@noc_harco"));
        assert!(!is_telegram_target("@") && !is_telegram_target("noc"));
        assert!(is_session("noc-harco_1"));
        for bad in ["", "a b", "../x", "a/b", "sesi%20", "sési"] {
            assert!(!is_session(bad), "{bad}");
        }
        for good in [
            "192.168.10.50",
            "10.99.10.2:8080",
            "172.16.0.5",
            "relay.lan:8080",
            "[fd00::5]",
        ] {
            assert!(is_relay_address(good), "{good}");
        }
        for bad in [
            "",
            "http://10.0.0.1",
            "10.0.0.1/x",
            "10.0.0.1?x",
            "10.0.0.1#x",
            "a@b",
            "@10.0.0.1",
            "169.254.169.254",
            "localhost",
            "LOCALHOST.:8080",
            "127.0.0.1",
            "127.8.8.8:8080",
            "2130706433",
            "0x7f000001",
            "0.0.0.0",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "[fe80::1]",
        ] {
            assert!(!is_relay_address(bad), "{bad}");
        }
        assert!(is_telegram_token(&"123:Ab_-".into()));
        assert!(!is_telegram_token(&"123:a/../b".into()));
        assert!(is_base_url("http://10.0.0.1:3000") && is_base_url("https://waha.lan/x"));
        for good in [
            "http://192.168.10.5:3000",
            "http://10.99.10.2",
            "http://localhost:3000",
        ] {
            assert!(is_base_url(good), "{good}");
        }
        for bad in [
            "waha:3000",
            "http://",
            "http://u:p@x",
            "http://x?y",
            "ftp://x",
            "http://169.254.169.254/latest",
            "http://169.254.0.1:3000",
            "http://2852039166",
            "http://0xa9fea9fe",
            "http://[::ffff:169.254.169.254]",
            "http://[fe80::1]",
        ] {
            assert!(!is_base_url(bad), "{bad}");
        }
    }
}
