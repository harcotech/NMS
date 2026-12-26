#![allow(dead_code)] // Tiap berkas test hanya memakai sebagian.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use nms_api::auth::AuthKeys;
use nms_api::limit::Limits;
use nms_api::password::{NewPassword, Passwords};
use nms_api::users::{self, NewUser, Role};
use nms_api::ws::Hub;
use nms_api::{AppState, cors, router};
use nms_shared::config::AuthConfig;
use nms_shared::crypto::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

pub type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;
pub type TestResult = AnyResult<()>;

pub const PASSWORD: &str = "password-uji-coba";
pub const JWT_SECRET: &str = "0123456789abcdef0123456789abcdef";
pub const ORIGIN: &str = "http://localhost:5173";

pub struct App {
    pub router: Router,
    pub db: PgPool,
    pub hub: Arc<Hub>,
    passwords: Passwords,
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub text: String,
    pub json: Value,
}

impl Reply {
    /// Nilai cookie refresh dari `Set-Cookie`, dalam bentuk `nama=nilai`.
    pub fn cookie(&self) -> AnyResult<String> {
        let value = self.headers.get(header::SET_COOKIE).ok_or("tanpa cookie")?;
        Ok(value.to_str()?.split(';').next().unwrap_or_default().into())
    }
}

pub fn app(db: PgPool) -> AnyResult<App> {
    app_with_updates(db, None)
}

pub fn app_with_updates(db: PgPool, update_dir: Option<std::path::PathBuf>) -> AnyResult<App> {
    let passwords = Passwords::new().map_err(|e| e.to_string())?;
    let hub = Arc::new(Hub::default());
    let state = AppState {
        db: db.clone(),
        cipher: SecretCipher::from_base64(&"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWY=".into())?,
        auth: Arc::new(AuthKeys::new(AuthConfig {
            jwt_secret: JWT_SECRET.into(),
            access_ttl: Duration::from_secs(900),
            refresh_ttl: Duration::from_secs(3600),
            cookie_secure: true,
        })?),
        passwords: passwords.clone(),
        hub: Arc::clone(&hub),
        limits: Arc::new(Limits::new(false)),
        timezone: nms_shared::timezone::AppTimezone::parse("Asia/Jakarta")?,
        update_dir,
    };
    let peer = SocketAddr::from(([192, 0, 2, 1], 1));
    let router = router(state, cors(&[ORIGIN.into()])?).layer(MockConnectInfo(peer));
    Ok(App {
        router,
        db,
        hub,
        passwords,
    })
}

impl App {
    pub async fn raw(&self, request: Request<Body>) -> AnyResult<Reply> {
        let response = self.router.clone().oneshot(request).await?;
        let (parts, body) = response.into_parts();
        let text = String::from_utf8(body.collect().await?.to_bytes().to_vec())?;
        Ok(Reply {
            status: parts.status,
            headers: parts.headers,
            json: serde_json::from_str(&text).unwrap_or(Value::Null),
            text,
        })
    }

    pub async fn call(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> AnyResult<Reply> {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"));
        if !token.is_empty() {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(json) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(json.to_string())
            }
            None => Body::empty(),
        };
        self.raw(request.body(body)?).await
    }

    pub async fn with_cookie(&self, path: &str, cookie: &str) -> AnyResult<Reply> {
        let request = Request::post(format!("/api/v1{path}"))
            .header(header::COOKIE, cookie)
            .body(Body::empty())?;
        self.raw(request).await
    }

    pub async fn user(&self, name: &str, role: Role) -> AnyResult<Uuid> {
        let input = NewUser {
            username: name.into(),
            email: format!("{name}@example.com"),
            password: NewPassword(PASSWORD.into()),
            role,
        };
        let user = users::insert(&self.db, &self.passwords, input)
            .await
            .map_err(|e| format!("{e:?}"))?;
        Ok(user.id)
    }

    pub async fn login(&self, name: &str, password: &str) -> AnyResult<Reply> {
        let body = json!({"username": name, "password": password});
        self.call("POST", "/auth/login", "", Some(body)).await
    }

    /// Buat user lalu kembalikan access token-nya.
    pub async fn token(&self, name: &str, role: Role) -> AnyResult<String> {
        self.user(name, role).await?;
        let reply = self.login(name, PASSWORD).await?;
        Ok(reply.json["access_token"]
            .as_str()
            .ok_or("login gagal")?
            .into())
    }
}
