//! Notifikasi terhadap gateway tiruan dan database sungguhan.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use nms_shared::channels::{Field, sync_env};
use nms_shared::config::{NotifyConfig, TelegramConfig, WahaConfig};
use nms_shared::crypto::SecretCipher;
use nms_shared::events::{Event, publish};
use nms_shared::services::is_allowed_address;
use nms_shared::timezone::AppTimezone;
use nms_worker::correlate::{self, Cause};
use nms_worker::gateway;
use nms_worker::notify::{self, Dispatcher};
use nms_worker::poll::Target;
use nms_worker::rules::Rules;
use nms_worker::{siren, store};
use serde_json::Value;
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::sleep;
use uuid::Uuid;

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;
type TestResult = AnyResult<()>;

const GROUP: &str = "120363@g.us";

#[derive(Default)]
struct Inbox {
    down: bool,
    sent: Vec<Value>,
}

#[derive(Clone, Default)]
struct Gateway(Arc<Mutex<Inbox>>);

impl Gateway {
    fn with<T>(&self, f: impl FnOnce(&mut Inbox) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn set_down(&self, down: bool) {
        self.with(|inbox| inbox.down = down);
    }

    /// Isi pesan sejak panggilan terakhir.
    fn texts(&self) -> Vec<String> {
        let sent = self.with(|inbox| std::mem::take(&mut inbox.sent));
        sent.iter()
            .map(|v| v["text"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    fn accept(&self, body: Value) -> (StatusCode, &'static str) {
        self.with(|inbox| {
            if inbox.down {
                return (StatusCode::UNPROCESSABLE_ENTITY, "session SCAN_QR_CODE");
            }
            // Seperti ID grup yang salah: gateway sehat, tetapi pesannya ditolak.
            if body["text"].as_str().is_some_and(|t| t.contains("DITOLAK"))
                && body["session"].is_string()
            {
                return (StatusCode::BAD_REQUEST, "ditolak untuk kunci-uji");
            }
            inbox.sent.push(body);
            (StatusCode::CREATED, "{}")
        })
    }
}

fn authorized(headers: &HeaderMap) -> bool {
    headers.get("x-api-key").is_some_and(|v| v == "kunci-uji")
}

async fn waha_send(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, &'static str) {
    if !authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, "Unauthorized");
    }
    gateway.accept(body)
}

async fn waha_session(State(gateway): State<Gateway>, Path(name): Path<String>) -> Json<Value> {
    let down = gateway.with(|inbox| inbox.down);
    let status = if down { "SCAN_QR_CODE" } else { "WORKING" };
    Json(serde_json::json!({"name": name, "status": status}))
}

async fn telegram_send(
    State(gateway): State<Gateway>,
    Json(body): Json<Value>,
) -> (StatusCode, &'static str) {
    gateway.accept(body)
}

async fn serve() -> AnyResult<(Gateway, String)> {
    let gateway = Gateway::default();
    let app = Router::new()
        .route("/api/sendText", post(waha_send))
        .route("/api/sessions/{name}", get(waha_session))
        .route("/bot1:token-uji/sendMessage", post(telegram_send))
        .with_state(gateway.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok((gateway, url))
}

fn config(url: &str, key: &str) -> NotifyConfig {
    NotifyConfig {
        waha: Some(WahaConfig {
            url: url.into(),
            api_key: Some(key.into()),
            session: "nms".into(),
            chat_ids: vec![GROUP.into()],
            min_severity: "critical",
        }),
        telegram: None,
    }
}

fn dispatcher(db: &PgPool) -> AnyResult<Dispatcher> {
    Ok(Dispatcher {
        db: db.clone(),
        cipher: SecretCipher::from_base64(&"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWY=".into())?,
        zone: AppTimezone::parse("Asia/Jakarta")?,
        http: gateway::client()?,
        // Relay tiruan ada di loopback.
        relay: siren::Relay::new(|_| true)?,
    })
}

async fn start(db: &PgPool) -> AnyResult<(Gateway, Dispatcher)> {
    let (gateway, url) = serve().await?;
    let dispatcher = dispatcher(db)?;
    sync_env(db, &dispatcher.cipher, &config(&url, "kunci-uji")).await?;
    Ok((gateway, dispatcher))
}

/// Satu putaran tanpa jeda. Mengembalikan jumlah pesan terkirim.
async fn round(dispatcher: &Dispatcher) -> AnyResult<usize> {
    let mut count = 0;
    for channel in dispatcher.due().await? {
        count += dispatcher.deliver(channel).await.unwrap_or(0);
    }
    Ok(count)
}

async fn sql(db: &PgPool, query: &'static str) -> TestResult {
    sqlx::raw_sql(query).execute(db).await?;
    Ok(())
}

const SKIP_WAIT: &str =
    "UPDATE notification_outbox SET next_retry_at = now() WHERE status <> 'sent'";

async fn seed(db: &PgPool) -> TestResult {
    sql(
        db,
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ('sw', '10.0.0.1', 'v2c');
         INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key, triggered_at)
         SELECT d.id, 'x', t.severity, t.message, t.message, now() - t.age
         FROM devices d, (VALUES
             ('critical', 'sw mati', interval '5 minutes'),
             ('warning', 'port putus', interval '1 minute'),
             ('critical', 'sudah lama', interval '2 days')) AS t (severity, message, age)",
    )
    .await
}

/// Dua switch dan satu jalur yang sedang `up`.
async fn seed_link(db: &PgPool) -> AnyResult<Uuid> {
    sql(
        db,
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, status)
         VALUES ('SW-PAMAH-01', '10.0.0.1', 'v2c', 'up'), ('SW-MAHADIR-01', '10.0.0.2', 'v2c', 'up');
         INSERT INTO interfaces (device_id, if_index, if_name, admin_status, oper_status)
         SELECT id, 1, 'sfp1', 1, 1 FROM devices;
         INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id,
                                    status)
         SELECT 'POP Pamah -> POP Mahadir', a.device_id, a.id, b.device_id, b.id, 'up'
         FROM interfaces a JOIN devices da ON da.id = a.device_id AND da.name = 'SW-PAMAH-01',
              interfaces b JOIN devices db ON db.id = b.device_id AND db.name = 'SW-MAHADIR-01'",
    )
    .await?;
    Ok(sqlx::query_scalar("SELECT id FROM network_links")
        .fetch_one(db)
        .await?)
}

async fn set_link(dispatcher: &Dispatcher, link: Uuid, oper: i16) -> TestResult {
    sqlx::query("UPDATE interfaces SET oper_status = $1")
        .bind(oper)
        .execute(&dispatcher.db)
        .await?;
    correlate::apply(&dispatcher.db, &dispatcher.zone, link, Cause::default()).await?;
    Ok(())
}

/// Kanal cadangan ke gateway tiruan kedua.
async fn add_telegram(dispatcher: &Dispatcher) -> AnyResult<Gateway> {
    let (telegram, url) = serve().await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO notification_channels (name, provider, target, is_fallback)
         VALUES ('tg', 'telegram', '-1', true) RETURNING id",
    )
    .fetch_one(&dispatcher.db)
    .await?;
    sqlx::query(
        "UPDATE notification_channels SET base_url_enc = $2, secret_enc = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(Field::BaseUrl.seal(&dispatcher.cipher, id, &url.into())?)
    .bind(Field::Secret.seal(&dispatcher.cipher, id, &"1:token-uji".into())?)
    .execute(&dispatcher.db)
    .await?;
    Ok(telegram)
}

async fn wait_for(gateway: &Gateway, limit: Duration) -> AnyResult<(String, Duration)> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Some(text) = gateway.texts().into_iter().next() {
            return Ok((text, start.elapsed()));
        }
        sleep(Duration::from_millis(10)).await;
    }
    Err("pesan tidak datang".into())
}

#[sqlx::test(migrations = "../../migrations")]
async fn each_alert_is_sent_once_with_its_recovery(db: PgPool) -> TestResult {
    let (gateway, dispatcher) = start(&db).await?;
    seed(&db).await?;
    assert_eq!(round(&dispatcher).await?, 1);
    assert_eq!(round(&dispatcher).await?, 0);
    let sent = gateway.with(|inbox| inbox.sent.clone());
    assert_eq!(sent[0]["session"], "nms");
    assert_eq!(sent[0]["chatId"], GROUP);
    let texts = gateway.texts();
    assert!(texts[0].starts_with("[KRITIS] sw mati\nWaktu: ") && texts[0].ends_with(" WIB"));

    sql(
        &db,
        "UPDATE alerts SET status = 'resolved', resolved_at = triggered_at + interval '326 s'",
    )
    .await?;
    assert_eq!(round(&dispatcher).await?, 1);
    assert_eq!(round(&dispatcher).await?, 0);
    let texts = gateway.texts();
    assert!(texts[0].starts_with("[SELESAI] sw mati"), "{texts:?}");
    assert!(texts[0].ends_with("Durasi: 5m 26d"), "{texts:?}");
    Ok(())
}

/// Pengaturan bawaan: kanal hanya menerima `critical`.
#[sqlx::test(migrations = "../../migrations")]
async fn a_monitored_interface_going_down_reaches_the_group_at_once(db: PgPool) -> TestResult {
    let (gateway, dispatcher) = start(&db).await?;
    let poller = common::poller(&db)?;
    let device = common::device(&poller, "MikroTik", 161).await?;
    let port: Uuid = sqlx::query_scalar(
        "INSERT INTO interfaces (device_id, if_index, if_name, oper_status)
         VALUES ($1, 20, '<ovpn-SERVER300>', 1) RETURNING id",
    )
    .bind(device)
    .fetch_one(&db)
    .await?;
    let target = Target::find(&db, device)
        .await?
        .ok_or("perangkat tidak ada")?;
    let rules = Rules::load(&db).await?;
    let runner = tokio::spawn(notify::run(dispatcher));
    sleep(Duration::from_millis(500)).await;
    for (oper, start) in [
        (6, "[DOWN] MikroTik <ovpn-SERVER300>\nWaktu: "),
        (1, "[UP] MikroTik <ovpn-SERVER300>\nWaktu: "),
    ] {
        let now = OffsetDateTime::now_utc();
        store::save_port(&db, &target, &rules, port, Some((None, Some(oper))), now).await?;
        // Pesan kedua menunggu jeda tiga detik antarpesan.
        let limit = if oper == 6 { 1 } else { 5 };
        let (text, elapsed) = wait_for(&gateway, Duration::from_secs(limit)).await?;
        println!("status {oper} sampai diterima grup: {elapsed:?}");
        assert!(text.starts_with(start), "{text}");
        assert_eq!(text.contains("\nDurasi Down: 0m "), oper == 1, "{text}");
    }
    runner.abort();
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn up_is_only_claimed_when_the_interface_is_up(db: PgPool) -> TestResult {
    let (gateway, dispatcher) = start(&db).await?;
    // vpn-a kembali dengan ifIndex baru; vpn-b tetap hilang dan pantauannya dimatikan.
    sql(
        &db,
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ('sw', '10.0.0.1', 'v2c');
         INSERT INTO interfaces (device_id, if_index, if_name, oper_status)
         SELECT d.id, t.i, t.name, t.oper FROM devices d,
             (VALUES (1, '<vpn-a>', 6), (2, '<vpn-a>', 1), (3, '<vpn-b>', 6)) AS t (i, name, oper);
         INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key)
         SELECT device_id, id, 'interface_down', 'critical', 'sw ' || if_name || ' down', id::text
         FROM interfaces WHERE oper_status = 6",
    )
    .await?;
    assert_eq!(round(&dispatcher).await?, 2);
    let down = gateway.texts().join("\n");
    assert!(
        down.contains("[DOWN] sw <vpn-a>\n") && down.contains("[DOWN] sw <vpn-b>\n"),
        "{down}"
    );
    sql(
        &db,
        "UPDATE alerts SET status = 'resolved', resolved_at = triggered_at + interval '326 s'",
    )
    .await?;
    assert_eq!(round(&dispatcher).await?, 2);
    let done = gateway.texts().join("\n");
    assert!(done.contains("[UP] sw <vpn-a>\n"), "{done}");
    assert!(done.contains("Durasi Down: 5m 26d"), "{done}");
    assert!(done.contains("[SELESAI] sw <vpn-b> down\n"), "{done}");
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn link_messages_reach_the_group_at_once_and_survive_an_outage(db: PgPool) -> TestResult {
    let (gateway, dispatcher) = start(&db).await?;
    let link = seed_link(&db).await?;
    let runner = tokio::spawn(notify::run(dispatcher.clone()));
    // Beri waktu LISTEN terpasang.
    sleep(Duration::from_millis(500)).await;
    set_link(&dispatcher, link, 2).await?;
    let (text, elapsed) = wait_for(&gateway, Duration::from_secs(3)).await?;
    println!("status down sampai diterima grup: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    assert!(
        text.starts_with("[DOWN] Jalur POP Pamah -> POP Mahadir"),
        "{text}"
    );
    let clock = text
        .lines()
        .find(|l| l.starts_with("Waktu: "))
        .ok_or("tanpa waktu")?;
    assert!(
        clock.ends_with(" WIB") && clock.matches(':').count() == 3,
        "{clock}"
    );

    // Gateway mati selama jalur pulih lalu putus lagi: semuanya tetap sampai, berurutan.
    gateway.set_down(true);
    for oper in [1, 2, 1] {
        set_link(&dispatcher, link, oper).await?;
    }
    // Jeda antarpesan 3 detik, lalu percobaan pertama yang gagal.
    let failed = "SELECT count(*) FROM notification_outbox WHERE status = 'failed'";
    let begin = Instant::now();
    while sqlx::query_scalar::<_, i64>(failed).fetch_one(&db).await? < 3 {
        assert!(
            begin.elapsed() < Duration::from_secs(10),
            "belum pernah dicoba"
        );
        sleep(Duration::from_millis(50)).await;
    }
    gateway.set_down(false);
    let (text, elapsed) = wait_for(&gateway, Duration::from_secs(20)).await?;
    println!("gateway hidup sampai terkirim: {elapsed:?}");
    let order: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with('['))
        .filter_map(|l| l.split(' ').next())
        .collect();
    assert_eq!(order, ["[UP]", "[DOWN]", "[UP]"]);
    sleep(Duration::from_secs(4)).await;
    assert!(gateway.texts().is_empty());
    runner.abort();
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn telegram_takes_over_while_whatsapp_fails(db: PgPool) -> TestResult {
    let (whatsapp, dispatcher) = start(&db).await?;
    let telegram = add_telegram(&dispatcher).await?;
    seed(&db).await?;
    whatsapp.set_down(true);
    round(&dispatcher).await?;
    // Selama jeda kanal utama tidak dicoba, dan satu kegagalan belum memakai cadangan.
    assert!(dispatcher.due().await?.is_empty());
    sql(&db, SKIP_WAIT).await?;
    round(&dispatcher).await?;
    assert_eq!(round(&dispatcher).await?, 1);
    assert_eq!(telegram.texts().len(), 1);

    whatsapp.set_down(false);
    sql(&db, SKIP_WAIT).await?;
    sql(
        &db,
        "UPDATE alerts SET status = 'resolved', resolved_at = now()",
    )
    .await?;
    round(&dispatcher).await?;
    let late = whatsapp.texts().join("\n");
    assert!(
        late.contains("[KRITIS]") && late.contains("[SELESAI]"),
        "{late}"
    );
    assert!(telegram.texts()[0].starts_with("[SELESAI]"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn errors_and_health_do_not_leak_secrets(db: PgPool) -> TestResult {
    let (gateway, dispatcher) = start(&db).await?;
    dispatcher.check_health().await?;
    gateway.set_down(true);
    dispatcher.check_health().await?;
    let health: (bool, Option<String>) =
        sqlx::query_as("SELECT ok, detail FROM notification_channel_health")
            .fetch_one(&db)
            .await?;
    assert_eq!(health, (false, Some("sesi WhatsApp SCAN_QR_CODE".into())));

    gateway.set_down(false);
    let (_, url) = serve().await?;
    sync_env(&db, &dispatcher.cipher, &config(&url, "kunci-salah")).await?;
    let error = dispatcher.test_all().await.err().unwrap_or_default();
    assert!(
        error.contains("401") && !error.contains("kunci-salah"),
        "{error}"
    );
    // Port tertutup: alamat gateway juga tidak ikut tercatat.
    let closed = NotifyConfig {
        waha: None,
        telegram: Some(TelegramConfig {
            token: "1:token-uji".into(),
            chat_id: "-1".into(),
        }),
    };
    sync_env(&db, &dispatcher.cipher, &closed).await?;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM notification_channels WHERE enabled")
        .fetch_one(&db)
        .await?;
    sqlx::query("UPDATE notification_channels SET base_url_enc = $2 WHERE id = $1")
        .bind(id)
        .bind(Field::BaseUrl.seal(&dispatcher.cipher, id, &"http://127.0.0.1:1".into())?)
        .execute(&db)
        .await?;
    let error = dispatcher.test_all().await.err().unwrap_or_default();
    assert!(error.contains("tidak bisa dihubungi"), "{error}");
    assert!(
        !error.contains("token-uji") && !error.contains("127.0.0.1"),
        "{error}"
    );
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn settings_follow_the_env_file(db: PgPool) -> TestResult {
    let (gateway, dispatcher) = start(&db).await?;
    seed(&db).await?;
    // Alert yang sudah dikabarkan versi sebelumnya tidak dikirim lagi.
    sql(
        &db,
        "INSERT INTO alert_notifications (alert_id, chat_id, kind)
         SELECT id, '120363@g.us', 'raised' FROM alerts WHERE message = 'sw mati'",
    )
    .await?;
    let (_, url) = serve().await?;
    let env = config(&url, "kunci-uji");
    assert_eq!(sync_env(&db, &dispatcher.cipher, &env).await?, 1);
    assert_eq!(round(&dispatcher).await?, 0);
    assert!(gateway.texts().is_empty());

    // Kanal yang hilang dari .env dimatikan bersama antreannya, tanpa kanal ganda.
    publish(&db, &Event::Notifications).await?;
    sql(
        &db,
        "INSERT INTO notification_outbox (channel_id, dedup_key, payload_json)
         SELECT id, 'x', '{}' FROM notification_channels",
    )
    .await?;
    let none = NotifyConfig {
        waha: None,
        telegram: None,
    };
    sync_env(&db, &dispatcher.cipher, &none).await?;
    let state: (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE enabled) FROM notification_channels",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(state, (1, 0));
    assert!(dispatcher.due().await?.is_empty());
    assert!(dispatcher.test_all().await.is_err());
    sync_env(&db, &dispatcher.cipher, &env).await?;
    assert_eq!(round(&dispatcher).await?, 0);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn maintenance_and_links_hold_back_port_alerts(db: PgPool) -> TestResult {
    let (gateway, dispatcher) = start(&db).await?;
    seed_link(&db).await?;
    sql(
        &db,
        "INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key,
                             triggered_at)
         SELECT device_id, id, 'interface_errors', 'critical', 'banyak error', 'x',
                now() - interval '2 days'
         FROM interfaces WHERE device_id = (SELECT id FROM devices WHERE name = 'SW-MAHADIR-01');
         -- Sudah dikabarkan lewat pesan jalurnya.
         INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key)
         SELECT device_id, id, 'interface_down', 'critical', 'port putus', 'y' FROM interfaces
         LIMIT 1",
    )
    .await?;
    for table in ["devices", "network_links"] {
        // Nama tabel tetap dari daftar di atas, bukan input.
        let set = |value: &str| {
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "DELETE FROM notification_outbox;
                 UPDATE {table} SET maintenance_until = {value}"
            )))
        };
        set("now() + interval '1 hour'").execute(&db).await?;
        assert_eq!(round(&dispatcher).await?, 0, "{table}");
        set("now()").execute(&db).await?;
        assert_eq!(round(&dispatcher).await?, 1, "{table}");
        assert!(gateway.texts()[0].starts_with("[KRITIS] banyak error"));
        set("NULL").execute(&db).await?;
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_refused_message_does_not_block_the_queue(db: PgPool) -> TestResult {
    let (whatsapp, dispatcher) = start(&db).await?;
    let telegram = add_telegram(&dispatcher).await?;
    sql(
        &db,
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ('sw', '10.0.0.1', 'v2c');
         INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key, triggered_at)
         SELECT d.id, 'x', 'critical', t.message, t.message, now() - t.age
         FROM devices d, (VALUES ('pertama', interval '3 s'), ('DITOLAK', interval '2 s'),
                                 ('ketiga', interval '1 s')) AS t (message, age)",
    )
    .await?;
    for _ in 0..4 {
        round(&dispatcher).await?;
    }
    let received = whatsapp.texts().join("\n");
    assert!(
        received.contains("pertama") && received.contains("ketiga"),
        "{received}"
    );
    let refused: (String, i32, String) = sqlx::query_as(
        "SELECT o.status, o.attempts, o.last_error FROM notification_outbox o
         JOIN notification_channels c ON c.id = o.channel_id AND c.provider = 'waha'
         WHERE o.status <> 'sent'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!((refused.0.as_str(), refused.1), ("dead", 1));
    // Gateway tiruan mengulang API key di jawabannya.
    assert!(
        refused.2.contains("400") && refused.2.contains("[disembunyikan]"),
        "{}",
        refused.2
    );
    assert!(!refused.2.contains("kunci-uji"), "{}", refused.2);
    // Hanya yang ditolak yang lewat cadangan, tanpa menunggu percobaan kedua.
    let backup = telegram.texts();
    assert_eq!(backup.len(), 1);
    assert!(backup[0].contains("DITOLAK"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_logged_out_session_keeps_messages_waiting(db: PgPool) -> TestResult {
    let (whatsapp, dispatcher) = start(&db).await?;
    seed(&db).await?;
    // WAHA menjawab 422 walaupun pesannya tidak salah.
    whatsapp.set_down(true);
    for _ in 0..3 {
        round(&dispatcher).await?;
        sql(&db, SKIP_WAIT).await?;
    }
    let status: String = sqlx::query_scalar("SELECT status FROM notification_outbox")
        .fetch_one(&db)
        .await?;
    assert_eq!(status, "failed");
    whatsapp.set_down(false);
    assert_eq!(round(&dispatcher).await?, 1);
    Ok(())
}

/// Relay tiruan: mencatat lama tiap bunyi, atau menjawab dengan status lain.
#[derive(Clone)]
struct Relay {
    rings: Arc<Mutex<Vec<u32>>>,
    status: Arc<Mutex<StatusCode>>,
}

impl Relay {
    fn rings(&self) -> Vec<u32> {
        std::mem::take(&mut *self.rings.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn answer(&self, status: StatusCode) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }
}

async fn relay_get(
    State(relay): State<Relay>,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, String) {
    let status = *relay.status.lock().unwrap_or_else(PoisonError::into_inner);
    if status != StatusCode::OK {
        // 202: perangkat lain yang menjawab apa saja.
        return (status, "<html>".into());
    }
    let on = query.get("turn").is_some_and(|v| v == "on");
    if let Some(seconds) = query.get("timer").filter(|_| on) {
        let mut rings = relay.rings.lock().unwrap_or_else(PoisonError::into_inner);
        rings.push(seconds.parse().unwrap_or_default());
    }
    (status, format!(r#"{{"ison": {on}, "has_timer": {on}}}"#))
}

/// Kanal sirine 30 detik untuk jalur dan perangkat, di keluaran 1 relay tiruan.
async fn add_siren(db: &PgPool) -> AnyResult<Relay> {
    let relay = Relay {
        rings: Arc::default(),
        status: Arc::new(Mutex::new(StatusCode::OK)),
    };
    let app = Router::new()
        .route("/relay/1", get(relay_get))
        .with_state(relay.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?.to_string();
    tokio::spawn(async move { axum::serve(listener, app).await });
    sqlx::query(
        "WITH c AS (INSERT INTO notification_channels (name, provider, target)
                    VALUES ('sirine', 'shelly', $1) RETURNING id)
         INSERT INTO notification_sirens (channel_id, output, triggers)
         SELECT id, 1, '{link_down,device_down}' FROM c",
    )
    .bind(address)
    .execute(db)
    .await?;
    Ok(relay)
}

async fn alert(db: &PgPool, rule: &str, severity: &str) -> TestResult {
    sqlx::query(
        "INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key)
         SELECT id, $1, $2, $1, gen_random_uuid()::text FROM devices LIMIT 1",
    )
    .bind(rule)
    .bind(severity)
    .execute(db)
    .await?;
    Ok(())
}

/// Keadaan dan alasan pesan sirine, urut waktu masuk.
async fn siren_log(db: &PgPool) -> AnyResult<Vec<(String, Option<String>)>> {
    Ok(sqlx::query_as(
        "SELECT o.status, o.last_error FROM notification_outbox o
         JOIN notification_sirens s ON s.channel_id = o.channel_id ORDER BY o.id",
    )
    .fetch_all(db)
    .await?)
}

const REST_IS_OVER: &str = "UPDATE notification_outbox SET sent_at = sent_at - interval '91 s'
     WHERE status = 'sent'";

#[sqlx::test(migrations = "../../migrations")]
async fn the_siren_rings_once_for_simultaneous_outages(db: PgPool) -> TestResult {
    let (whatsapp, dispatcher) = start(&db).await?;
    // Alert `sw mati` sudah ada sebelum sirinenya dipasang.
    seed(&db).await?;
    let relay = add_siren(&db).await?;
    dispatcher.check_health().await?;
    let healthy: Vec<bool> = sqlx::query_scalar(
        "SELECT ok FROM notification_channel_health h
         JOIN notification_sirens s ON s.channel_id = h.channel_id",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(healthy, [true]);
    round(&dispatcher).await?;
    assert!(relay.rings().is_empty(), "gangguan lama atau pemeriksaan");

    // Dipilih menurut jenisnya, bukan tingkatnya.
    alert(&db, "device_down", "warning").await?;
    alert(&db, "device_down", "critical").await?;
    alert(&db, "high_utilization", "critical").await?;
    alert(&db, "interface_down", "critical").await?;
    round(&dispatcher).await?;
    assert_eq!(relay.rings(), [30]);
    assert!(whatsapp.texts().join("\n").contains("high_utilization"));

    // Selama bunyi dan jedanya, yang baru menunggu; yang sudah selesai tidak dibunyikan.
    alert(&db, "device_down", "critical").await?;
    round(&dispatcher).await?;
    assert!(relay.rings().is_empty());
    sql(
        &db,
        "UPDATE alerts SET status = 'resolved', resolved_at = now()",
    )
    .await?;
    alert(&db, "device_down", "critical").await?;
    round(&dispatcher).await?;
    assert!(relay.rings().is_empty());
    sql(&db, REST_IS_OVER).await?;
    round(&dispatcher).await?;
    assert_eq!(relay.rings(), [30]);
    let log = siren_log(&db).await?;
    let status: Vec<&str> = log.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(status, ["sent", "sent", "skipped", "sent"]);
    assert!(
        log[2]
            .1
            .as_deref()
            .is_some_and(|why| why.contains("selesai"))
    );
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_broken_link_rings_the_siren_at_once_but_its_recovery_does_not(db: PgPool) -> TestResult {
    let (whatsapp, dispatcher) = start(&db).await?;
    let relay = add_siren(&db).await?;
    let link = seed_link(&db).await?;
    let runner = tokio::spawn(notify::run(dispatcher.clone()));
    sleep(Duration::from_millis(500)).await;
    set_link(&dispatcher, link, 2).await?;
    let began = Instant::now();
    let mut rings = Vec::new();
    while rings.is_empty() && began.elapsed() < Duration::from_secs(1) {
        sleep(Duration::from_millis(10)).await;
        rings = relay.rings();
    }
    println!("sampai sirine berbunyi: {:?}", began.elapsed());
    assert_eq!(rings, [30]);
    let (text, _) = wait_for(&whatsapp, Duration::from_secs(1)).await?;
    assert!(text.starts_with("[DOWN]"), "{text}");
    runner.abort();

    sql(&db, REST_IS_OVER).await?;
    set_link(&dispatcher, link, 1).await?;
    round(&dispatcher).await?;
    assert!(whatsapp.texts().join("\n").contains("[UP]"));
    assert!(relay.rings().is_empty());
    assert_eq!(siren_log(&db).await?.len(), 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn quiet_hours_silence_outages_but_not_the_test_button(db: PgPool) -> TestResult {
    let (_, dispatcher) = start(&db).await?;
    seed(&db).await?;
    let relay = add_siren(&db).await?;
    // Jendela dua jam di sekitar sekarang; bisa melewati tengah malam.
    sql(
        &db,
        "UPDATE notification_sirens SET
             quiet_from = (now() AT TIME ZONE 'Asia/Jakarta' - interval '1 hour')::time,
             quiet_to = (now() AT TIME ZONE 'Asia/Jakarta' + interval '1 hour')::time",
    )
    .await?;
    alert(&db, "device_down", "critical").await?;
    sql(
        &db,
        "INSERT INTO notification_outbox (channel_id, dedup_key, payload_json)
         SELECT channel_id, 'test:1', '{}' FROM notification_sirens",
    )
    .await?;
    round(&dispatcher).await?;
    assert_eq!(relay.rings(), [3]);
    let mut log = siren_log(&db).await?;
    log.sort();
    assert_eq!(log[1], ("skipped".into(), Some("jam tenang".into())));

    // Di luar jam tenang; pesan uji tidak membuat gangguan ikut menunggu.
    sql(
        &db,
        "UPDATE notification_sirens SET quiet_from = quiet_to,
             quiet_to = quiet_to + interval '1 hour'",
    )
    .await?;
    alert(&db, "device_down", "critical").await?;
    round(&dispatcher).await?;
    assert_eq!(relay.rings(), [30]);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unreachable_siren_gives_up_without_using_the_backup(db: PgPool) -> TestResult {
    let (whatsapp, dispatcher) = start(&db).await?;
    let telegram = add_telegram(&dispatcher).await?;
    seed(&db).await?;
    let relay = add_siren(&db).await?;
    whatsapp.texts();
    alert(&db, "device_down", "critical").await?;
    for (status, reason) in [
        (StatusCode::UNAUTHORIZED, "password"),
        (StatusCode::NOT_FOUND, "bukan relay Shelly"),
        (StatusCode::ACCEPTED, "bukan relay Shelly"),
        (StatusCode::BAD_GATEWAY, "502"),
    ] {
        relay.answer(status);
        round(&dispatcher).await?;
        let log = siren_log(&db).await?;
        assert_eq!(log[0].0, "failed");
        assert!(
            log[0].1.as_deref().is_some_and(|why| why.contains(reason)),
            "{log:?}"
        );
        sql(&db, SKIP_WAIT).await?;
    }
    for _ in 0..12 {
        round(&dispatcher).await?;
        sql(&db, SKIP_WAIT).await?;
    }
    let last: (String, i32) = sqlx::query_as(
        "SELECT status, attempts FROM notification_outbox
         WHERE channel_id = (SELECT channel_id FROM notification_sirens)",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(last, ("dead".into(), 15));
    // Pesannya sudah sampai lewat WhatsApp.
    assert!(whatsapp.texts().join("\n").contains("device_down"));
    assert!(telegram.texts().is_empty());
    Ok(())
}

/// Kanal lama di database, atau nama yang di DNS menunjuk ke NMS sendiri, tidak melewati pemeriksaan API.
#[sqlx::test(migrations = "../../migrations")]
async fn a_siren_never_reaches_the_nms_itself(db: PgPool) -> TestResult {
    let dispatcher = Dispatcher {
        relay: siren::Relay::new(is_allowed_address)?,
        ..dispatcher(&db)?
    };
    let relay = add_siren(&db).await?;
    seed(&db).await?;
    for (name, reason) in [
        ("127.0.0.1", "alamat relay tidak diizinkan"),
        ("localhost", "alamat tujuan tidak boleh diperiksa"),
    ] {
        sqlx::query(
            "UPDATE notification_channels SET target = $1 || substring(target FROM ':[0-9]+$')",
        )
        .bind(name)
        .execute(&db)
        .await?;
        dispatcher.check_health().await?;
        let (ok, detail): (bool, Option<String>) =
            sqlx::query_as("SELECT ok, detail FROM notification_channel_health")
                .fetch_one(&db)
                .await?;
        assert!(!ok);
        assert!(
            detail.as_deref().is_some_and(|why| why.contains(reason)),
            "{detail:?}"
        );
        alert(&db, "device_down", "critical").await?;
        round(&dispatcher).await?;
        assert!(relay.rings().is_empty(), "{name}");
        sql(&db, SKIP_WAIT).await?;
    }
    Ok(())
}

/// Hanya ada sirine, jadi jalur yang sudah putus belum pernah dikabarkan ke kanal mana pun.
#[sqlx::test(migrations = "../../migrations")]
async fn a_new_siren_rings_only_for_what_happens_after_it(db: PgPool) -> TestResult {
    let (_, dispatcher) = start(&db).await?;
    let link = seed_link(&db).await?;
    sql(
        &db,
        "UPDATE notification_channels SET enabled = false;
         UPDATE network_links SET notify_mode = 'any_side_down'",
    )
    .await?;
    set_link(&dispatcher, link, 1).await?;
    sql(
        &db,
        "UPDATE interfaces i SET oper_status = 2 FROM network_links l
         WHERE i.id = l.a_interface_id",
    )
    .await?;
    correlate::apply(&db, &dispatcher.zone, link, Cause::default()).await?;
    let relay = add_siren(&db).await?;
    correlate::tend(&db, &dispatcher.zone).await?;
    round(&dispatcher).await?;
    assert!(relay.rings().is_empty(), "putus sebelum sirine dipasang");

    // Sisi satunya ikut putus: ini kejadian baru.
    set_link(&dispatcher, link, 2).await?;
    round(&dispatcher).await?;
    assert_eq!(relay.rings(), [30]);
    Ok(())
}
