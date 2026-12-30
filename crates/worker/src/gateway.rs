//! Pengirim pesan: WhatsApp lewat WAHA (https://waha.devlike.pro) dan Telegram Bot.

use std::pin::Pin;
use std::time::Duration;

use nms_shared::AppError;
use nms_shared::channels::{Channel, is_base_url};
use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder, RequestBuilder, StatusCode, Url};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};

const TELEGRAM: &str = "https://api.telegram.org";

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    /// Gateway menjawab bahwa permintaannya salah; mengulang isi yang sama biasanya percuma.
    Rejected(String),
    /// Gateway mati, sibuk, atau tidak bisa dihubungi.
    Unavailable(String),
}

impl SendError {
    pub fn into_message(self) -> String {
        match self {
            Self::Rejected(message) | Self::Unavailable(message) => message,
        }
    }
}

/// Kesalahan pengaturan bisa diperbaiki pengguna, jadi pesannya tetap menunggu.
impl From<&str> for SendError {
    fn from(message: &str) -> Self {
        Self::Unavailable(message.into())
    }
}

type Reply<'a, T> = Pin<Box<dyn Future<Output = Result<T, SendError>> + Send + 'a>>;

/// Pesan error tidak pernah memuat token atau alamat gateway.
pub trait Provider: Send + Sync {
    fn send<'a>(&'a self, text: &'a str) -> Reply<'a, ()>;
    /// Gateway hidup dan siap mengirim.
    fn health(&self) -> Reply<'_, ()>;
}

pub fn client() -> Result<Client, AppError> {
    build(Client::builder())
}

pub(crate) fn build(builder: ClientBuilder) -> Result<Client, AppError> {
    builder
        .timeout(Duration::from_secs(10))
        // Pengalihan bisa membawa API key ke server lain.
        .redirect(Policy::none())
        .build()
        .map_err(|_| AppError::Inconsistent("klien HTTP gagal dibuat"))
}

pub fn open(http: &Client, channel: Channel) -> Result<Box<dyn Provider>, String> {
    let http = http.clone();
    let base = channel
        .base_url
        .map(|url| url.expose_secret().trim_end_matches('/').to_owned());
    if base.as_deref().is_some_and(|url| !is_base_url(url)) {
        return Err("alamat gateway tidak diizinkan".into());
    }
    match channel.provider.as_str() {
        "waha" => Ok(Box::new(Waha {
            http,
            base: base.ok_or("alamat WAHA kosong")?,
            session: channel.session.unwrap_or_else(|| "default".into()),
            key: channel.secret,
            chat: channel.target,
        })),
        "telegram" => Ok(Box::new(Telegram {
            http,
            base: base.unwrap_or_else(|| TELEGRAM.into()),
            token: channel.secret.ok_or("token bot kosong")?,
            chat: channel.target,
        })),
        other => Err(format!("provider {other} belum didukung")),
    }
}

struct Waha {
    http: Client,
    base: String,
    session: String,
    key: Option<SecretString>,
    chat: String,
}

impl Waha {
    fn url(&self, path: &[&str]) -> Result<Url, SendError> {
        join(&self.base, path).ok_or_else(|| "alamat WAHA tidak sah".into())
    }

    async fn call(&self, request: RequestBuilder) -> Result<Value, SendError> {
        let request = match &self.key {
            Some(key) => {
                let mut value = HeaderValue::from_str(key.expose_secret())
                    .map_err(|_| "API key memuat karakter yang tidak sah")?;
                value.set_sensitive(true);
                request.header("X-Api-Key", value)
            }
            None => request,
        };
        call("WAHA", request, self.key.as_ref()).await
    }
}

impl Provider for Waha {
    fn send<'a>(&'a self, text: &'a str) -> Reply<'a, ()> {
        Box::pin(async move {
            let body = json!({"session": self.session, "chatId": self.chat, "text": text});
            let request = self.http.post(self.url(&["api", "sendText"])?).json(&body);
            self.call(request).await.map(drop)
        })
    }

    fn health(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            let url = self.url(&["api", "sessions", &self.session])?;
            let reply = self.call(self.http.get(url)).await?;
            match reply["status"].as_str() {
                Some("WORKING") => Ok(()),
                Some(status) => Err(SendError::Unavailable(format!(
                    "sesi WhatsApp {}",
                    clip(status)
                ))),
                None => Err("jawaban WAHA tidak dikenal".into()),
            }
        })
    }
}

struct Telegram {
    http: Client,
    base: String,
    token: SecretString,
    chat: String,
}

impl Telegram {
    fn url(&self, method: &str) -> Result<Url, SendError> {
        let bot = format!("bot{}", self.token.expose_secret());
        join(&self.base, &[&bot, method]).ok_or_else(|| "alamat Telegram tidak sah".into())
    }
}

impl Provider for Telegram {
    fn send<'a>(&'a self, text: &'a str) -> Reply<'a, ()> {
        Box::pin(async move {
            let body = json!({"chat_id": self.chat, "text": text});
            let request = self.http.post(self.url("sendMessage")?).json(&body);
            call("Telegram", request, Some(&self.token)).await.map(drop)
        })
    }

    fn health(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            call(
                "Telegram",
                self.http.get(self.url("getMe")?),
                Some(&self.token),
            )
            .await
            .map(drop)
        })
    }
}

pub(crate) fn join(base: &str, path: &[&str]) -> Option<Url> {
    let mut url = Url::parse(base)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))?;
    url.path_segments_mut().ok()?.pop_if_empty().extend(path);
    Some(url)
}

/// Jawaban apa adanya, apa pun status HTTP-nya.
pub(crate) async fn exchange(
    service: &str,
    request: RequestBuilder,
    secret: Option<&SecretString>,
) -> Result<(StatusCode, String), SendError> {
    let response = request.send().await.map_err(|e| {
        let cause = clip(&redact(&causes(&e.without_url()), secret));
        SendError::Unavailable(format!("{service} tidak bisa dihubungi: {cause}"))
    })?;
    let status = response.status();
    Ok((status, response.text().await.unwrap_or_default()))
}

async fn call(
    service: &str,
    request: RequestBuilder,
    secret: Option<&SecretString>,
) -> Result<Value, SendError> {
    let (status, body) = exchange(service, request, secret).await?;
    if status.is_success() {
        return Ok(serde_json::from_str(&body).unwrap_or(Value::Null));
    }
    // Sebagian gateway mengulang isi permintaan di pesan errornya.
    let body = clip(&redact(&body, secret));
    let message = format!("{service} menjawab {status}: {body}");
    let busy = matches!(
        status,
        StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
    );
    Err(if status.is_client_error() && !busy {
        SendError::Rejected(message)
    } else {
        SendError::Unavailable(message)
    })
}

/// Dijalankan sebelum teks dipotong, supaya potongan token pun tidak tersisa.
fn redact(text: &str, secret: Option<&SecretString>) -> String {
    match secret.map(ExposeSecret::expose_secret) {
        Some(secret) if !secret.is_empty() => text.replace(secret, "[disembunyikan]"),
        _ => text.to_owned(),
    }
}

pub(crate) fn clip(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(300).collect()
}

/// Pesan `reqwest` paling luar tidak menyebut sebabnya.
fn causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text = format!("{text}: {cause}");
        source = cause.source();
    }
    text
}
