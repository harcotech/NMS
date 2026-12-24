//! Notifikasi WhatsApp terhadap server WAHA tiruan dan database sungguhan.

use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use nms_shared::config::WahaConfig;
use nms_worker::notify::Notifier;
use serde_json::Value;
use sqlx::PgPool;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Default)]
struct Waha(Arc<Mutex<(bool, Vec<Value>)>>);

impl Waha {
    fn with<T>(&self, f: impl FnOnce(&mut (bool, Vec<Value>)) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn texts(&self) -> Vec<String> {
        self.with(|(_, sent)| sent.drain(..).map(|v| v["text"].to_string()).collect())
    }
}

async fn receive(
    State(waha): State<Waha>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, &'static str) {
    if headers.get("x-api-key").is_none_or(|v| v != "kunci-uji") {
        return (StatusCode::UNAUTHORIZED, "Unauthorized");
    }
    waha.with(|(down, sent)| {
        if *down {
            return (StatusCode::UNPROCESSABLE_ENTITY, "session SCAN_QR_CODE");
        }
        sent.push(body);
        (StatusCode::CREATED, "{}")
    })
}

async fn start(key: &str) -> Result<(Waha, Notifier), Box<dyn std::error::Error>> {
    let waha = Waha::default();
    let app = Router::new()
        .route("/api/sendText", post(receive))
        .with_state(waha.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, app).await });
    let notifier = Notifier::new(WahaConfig {
        url,
        api_key: Some(key.into()),
        session: "nms".into(),
        chat_ids: vec!["1@g.us".into()],
        severities: &["critical"],
    })?;
    Ok((waha, notifier))
}

async fn seed(db: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ('sw', '10.0.0.1', 'v2c');
         INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key, triggered_at)
         SELECT d.id, 'x', t.severity, t.message, t.message, now() - t.age
         FROM devices d, (VALUES
             ('critical', 'sw mati', interval '5 minutes'),
             ('warning', 'port putus', interval '1 minute'),
             ('critical', 'sudah lama', interval '2 days')) AS t (severity, message, age)",
    )
    .execute(db)
    .await
    .map(drop)
}

#[sqlx::test(migrations = "../../migrations")]
async fn sends_each_alert_once_and_its_recovery(db: PgPool) -> TestResult {
    let (waha, notifier) = start("kunci-uji").await?;
    seed(&db).await?;
    assert_eq!(notifier.deliver(&db, "1@g.us").await?, 1);
    assert_eq!(notifier.deliver(&db, "1@g.us").await?, 0);
    let sent = waha.with(|(_, sent)| sent.clone());
    assert_eq!(sent[0]["session"], "nms");
    assert_eq!(sent[0]["chatId"], "1@g.us");
    assert_eq!(sent[0]["text"], "*NMS*\n🔴 Kritis: sw mati");
    waha.texts();

    // Tujuan lain punya catatan sendiri.
    assert_eq!(notifier.deliver(&db, "2@c.us").await?, 1);
    waha.texts();

    sqlx::query("UPDATE alerts SET status = 'resolved', resolved_at = now()")
        .execute(&db)
        .await?;
    assert_eq!(notifier.deliver(&db, "1@g.us").await?, 1);
    assert_eq!(notifier.deliver(&db, "1@g.us").await?, 0);
    let recovery = waha.texts();
    assert!(
        recovery[0].contains("Selesai: sw mati (5 menit)"),
        "{recovery:?}"
    );
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn failed_message_is_sent_later(db: PgPool) -> TestResult {
    let (waha, notifier) = start("kunci-uji").await?;
    seed(&db).await?;
    waha.with(|(down, _)| *down = true);
    let error = notifier
        .deliver(&db, "1@g.us")
        .await
        .err()
        .unwrap_or_default();
    assert!(
        error.contains("422") && error.contains("SCAN_QR_CODE"),
        "{error}"
    );
    waha.with(|(down, _)| *down = false);
    assert_eq!(notifier.deliver(&db, "1@g.us").await?, 1);
    Ok(())
}

#[tokio::test]
async fn wrong_key_is_reported_without_leaking_it() -> TestResult {
    let (_, notifier) = start("kunci-salah").await?;
    let error = notifier.test().await.err().unwrap_or_default();
    assert!(error.contains("401"), "{error}");
    assert!(!error.contains("kunci-salah"));
    Ok(())
}
