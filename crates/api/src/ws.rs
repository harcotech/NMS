//! Event langsung ke browser: PostgreSQL `LISTEN` -> broadcast -> WebSocket.
//!
//! Autentikasi memakai tiket sekali pakai yang dikirim sebagai subprotocol, bukan di URL,
//! supaya tidak tercatat di log proxy.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nms_shared::events::{CHANNEL, Event};
use serde::Serialize;
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast, watch};
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};
use uuid::Uuid;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, ApiResult};
use crate::feed::{Broadcast, Feed, Topic, WINDOW};

const PROTOCOL: &str = "nms";
const TICKET_PREFIX: &str = "ticket.";
const TICKET_TTL: Duration = Duration::from_secs(30);
const MAX_CONNECTIONS: usize = 500;
const PING: Duration = Duration::from_secs(30);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Tiket hanya ada di memori, jadi hanya berlaku di proses API yang menerbitkannya.
pub struct Hub {
    events: broadcast::Sender<Broadcast>,
    tickets: Mutex<HashMap<String, (Uuid, Instant)>>,
    connections: Arc<Semaphore>,
    closing: watch::Sender<bool>,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            events: broadcast::channel(256).0,
            tickets: Mutex::default(),
            connections: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            closing: watch::channel(false).0,
        }
    }
}

impl Hub {
    /// Tutup semua WebSocket agar proses bisa berhenti.
    pub fn close(&self) {
        self.closing.send_replace(true);
    }

    fn issue(&self, user: Uuid) -> ApiResult<String> {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(ApiError::internal)?;
        let ticket = URL_SAFE_NO_PAD.encode(random);
        let now = Instant::now();
        let mut tickets = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
        // Satu tiket per user sekaligus membatasi ukuran peta ini.
        tickets.retain(|_, (owner, expires)| *expires > now && *owner != user);
        tickets.insert(ticket.clone(), (user, now + TICKET_TTL));
        Ok(ticket)
    }

    fn redeem(&self, ticket: &str) -> Option<Uuid> {
        let (user, expires) = self
            .tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(ticket)?;
        (expires > Instant::now()).then_some(user)
    }
}

/// Teruskan `NOTIFY` ke semua klien; sambung ulang sendiri bila koneksi DB putus.
pub async fn listen(db: PgPool, hub: Arc<Hub>) {
    loop {
        if let Err(error) = forward(&db, &hub).await {
            tracing::warn!(%error, "LISTEN terputus; mencoba lagi");
        }
        sleep(Duration::from_secs(2)).await;
    }
}

async fn forward(db: &PgPool, hub: &Hub) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(db).await?;
    listener.listen(CHANNEL).await?;
    // `send` gagal hanya bila tidak ada klien, dan itu bukan masalah.
    let _ = hub.events.send(Broadcast::Resync);
    // `None` berarti koneksi putus: event selama jeda hilang, jadi mulai lagi dengan resync.
    while let Some(notification) = listener.try_recv().await? {
        let payload = notification.payload();
        match serde_json::from_str::<Event>(payload) {
            Ok(event) => {
                let message = Broadcast::Event(Topic::of(&event), payload.into());
                let _ = hub.events.send(message);
            }
            Err(error) => tracing::warn!(%error, "event tidak dikenal diabaikan"),
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub struct Ticket {
    ticket: String,
    expires_in: u64,
}

pub async fn ticket(user: CurrentUser, State(state): State<AppState>) -> ApiResult<Json<Ticket>> {
    Ok(Json(Ticket {
        ticket: state.hub.issue(user.id)?,
        expires_in: TICKET_TTL.as_secs(),
    }))
}

pub async fn connect(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> ApiResult<Response> {
    let user = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(',')
                .find_map(|p| p.trim().strip_prefix(TICKET_PREFIX))
        })
        .and_then(|ticket| state.hub.redeem(ticket))
        .ok_or(ApiError::Unauthorized)?;
    let upgrade = upgrade.map_err(|e| ApiError::BadRequest(e.body_text()))?;
    let permit = Arc::clone(&state.hub.connections)
        .try_acquire_owned()
        .map_err(|_| ApiError::Conflict("terlalu banyak koneksi WebSocket"))?;
    Ok(upgrade
        .protocols([PROTOCOL])
        .max_message_size(4096)
        .on_upgrade(move |socket| serve(socket, state, user, permit)))
}

async fn serve(mut socket: WebSocket, state: AppState, user: Uuid, _permit: OwnedSemaphorePermit) {
    let mut events = state.hub.events.subscribe();
    let mut closing = state.hub.closing.subscribe();
    let mut feed = Feed::default();
    let mut window = interval(WINDOW);
    window.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut ping = interval(PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let message = tokio::select! {
            () = async { let _ = closing.wait_for(|closing| *closing).await; } => break,
            event = events.recv() => match event {
                Ok(event) => feed.offer(event, Instant::now()).map(Message::Text),
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    feed.lagged();
                    None
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = window.tick() => feed.tick(Instant::now()).map(Message::Text),
            _ = ping.tick() => {
                // Koneksi berumur panjang, jadi periksa lagi apakah user masih boleh.
                if !is_active(&state.db, user).await {
                    break;
                }
                Some(Message::Ping(Default::default()))
            }
            incoming = socket.recv() => match incoming {
                None | Some(Err(_) | Ok(Message::Close(_))) => return,
                Some(Ok(Message::Text(text))) => feed.command(&text).map(Message::Text),
                Some(Ok(_)) => None,
            },
        };
        let Some(message) = message else { continue };
        // Klien yang berhenti membaca tidak boleh menahan koneksi.
        if !matches!(
            timeout(SEND_TIMEOUT, socket.send(message)).await,
            Ok(Ok(()))
        ) {
            return;
        }
    }
    let _ = timeout(SEND_TIMEOUT, socket.send(Message::Close(None))).await;
}

async fn is_active(db: &PgPool, user: Uuid) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT FROM users WHERE id = $1 AND is_active)")
        .bind(user)
        .fetch_one(db)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "status user tidak bisa diperiksa; WebSocket ditutup");
            false
        })
}
