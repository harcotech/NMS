mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{AnyResult, App, TestResult, app};
use futures_util::{SinkExt, StreamExt};
use nms_api::users::Role;
use nms_api::ws;
use nms_shared::events::{Event, publish};
use sqlx::PgPool;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use uuid::Uuid;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn serve(app: &App) -> AnyResult<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/api/v1/ws", listener.local_addr()?);
    let router = app.router.clone();
    tokio::spawn(async move { axum::serve(listener, router).await });
    Ok(url)
}

async fn open(url: &str, ticket: &str) -> AnyResult<Socket> {
    let mut request = url.into_client_request()?;
    let protocols = format!("nms, ticket.{ticket}").parse()?;
    request
        .headers_mut()
        .insert("sec-websocket-protocol", protocols);
    let (socket, response) = connect_async(request).await?;
    let chosen = response.headers().get("sec-websocket-protocol");
    assert_eq!(chosen.and_then(|v| v.to_str().ok()), Some("nms"));
    Ok(socket)
}

async fn ticket(app: &App, token: &str) -> AnyResult<String> {
    let reply = app.call("POST", "/auth/ws-ticket", token, None).await?;
    Ok(reply.json["ticket"].as_str().ok_or("tanpa tiket")?.into())
}

/// Teks berikutnya yang memuat `needle`; `None` bila koneksi ditutup.
async fn wait_for(socket: &mut Socket, needle: &str) -> AnyResult<Option<String>> {
    let search = async {
        while let Some(message) = socket.next().await {
            match message {
                Ok(Message::Text(text)) if text.contains(needle) => return Some(text.to_string()),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
        None
    };
    Ok(timeout(Duration::from_secs(8), search).await?)
}

#[sqlx::test(migrations = "../../migrations")]
async fn events_reach_clients_even_after_database_reconnect(db: PgPool) -> TestResult {
    let app = app(db)?;
    let token = app.token("viewer", Role::Viewer).await?;
    let url = serve(&app).await?;
    let mut socket = open(&url, &ticket(&app, &token).await?).await?;
    tokio::spawn(ws::listen(app.db.clone(), Arc::clone(&app.hub)));
    // Listener siap.
    assert!(wait_for(&mut socket, "resync").await?.is_some());

    let device_id = Uuid::new_v4();
    publish(&app.db, &Event::Metrics { device_id }).await?;
    let event = wait_for(&mut socket, "metrics").await?.ok_or("tertutup")?;
    assert!(event.contains(&device_id.to_string()));
    // Payload asing tidak diteruskan ke browser.
    sqlx::query("SELECT pg_notify('nms_events', 'bukan json')")
        .execute(&app.db)
        .await?;

    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
         WHERE datname = current_database() AND query LIKE 'LISTEN%'",
    )
    .execute(&app.db)
    .await?;
    let next = wait_for(&mut socket, "").await?.ok_or("tertutup")?;
    assert!(next.contains("resync"), "{next}");
    publish(&app.db, &Event::Alerts { device_id }).await?;
    assert!(wait_for(&mut socket, "alerts").await?.is_some());

    app.hub.close();
    assert_eq!(wait_for(&mut socket, "tidak ada").await?, None);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn tickets_are_single_use(db: PgPool) -> TestResult {
    let app = app(db)?;
    let token = app.token("viewer", Role::Viewer).await?;
    let url = serve(&app).await?;
    let first = ticket(&app, &token).await?;
    let _socket = open(&url, &first).await?;
    assert!(open(&url, &first).await.is_err());
    // Tiket baru membatalkan tiket lama milik user yang sama.
    let stale = ticket(&app, &token).await?;
    ticket(&app, &token).await?;
    assert!(open(&url, &stale).await.is_err());
    assert!(open(&url, "asal").await.is_err());
    // Access token bukan tiket.
    assert!(open(&url, &token).await.is_err());
    Ok(())
}

/// Semua teks yang datang selama `period`.
async fn collect(socket: &mut Socket, period: Duration) -> Vec<String> {
    let mut texts = Vec::new();
    let read = async {
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message {
                texts.push(text.to_string());
            }
        }
    };
    let _ = timeout(period, read).await;
    texts
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_log_storm_does_not_flood_browsers(db: PgPool) -> TestResult {
    let app = app(db)?;
    let token = app.token("viewer", Role::Viewer).await?;
    let url = serve(&app).await?;
    let mut dashboard = open(&url, &ticket(&app, &token).await?).await?;
    let mut viewer = open(&url, &ticket(&app, &token).await?).await?;
    tokio::spawn(ws::listen(app.db.clone(), Arc::clone(&app.hub)));
    for socket in [&mut dashboard, &mut viewer] {
        assert!(wait_for(socket, "resync").await?.is_some());
    }
    let command = r#"{"type":"subscribe","topics":["logs"]}"#;
    viewer.send(Message::text(command)).await?;
    assert!(wait_for(&mut viewer, "subscribed").await?.is_some());

    // Tiap NOTIFY dalam transaksi terpisah; isi yang sama dalam satu transaksi digabung PostgreSQL.
    let storm = async {
        for _ in 0..500 {
            publish(&app.db, &Event::Logs).await?;
        }
        publish(
            &app.db,
            &Event::Alerts {
                device_id: Uuid::nil(),
            },
        )
        .await
    };
    let period = Duration::from_secs(4);
    let (published, to_dashboard, to_viewer) = tokio::join!(
        storm,
        collect(&mut dashboard, period),
        collect(&mut viewer, period)
    );
    published?;
    println!("500 event log: dashboard {to_dashboard:?}, halaman log {to_viewer:?}");
    // Dashboard hanya menerima alert; halaman log paling banyak satu pemberitahuan per detik.
    assert_eq!(to_dashboard.len(), 1);
    assert!(to_dashboard[0].contains("alerts"));
    assert!((1..=5).contains(&to_viewer.len()));
    assert!(to_viewer.iter().all(|t| t == r#"{"type":"logs"}"#));
    Ok(())
}
