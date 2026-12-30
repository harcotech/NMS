//! Kanal notifikasi dan riwayat pengiriman.

mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use nms_api::users::Role;
use serde_json::json;
use sqlx::PgPool;

const PATH: &str = "/notifications/channels";

#[sqlx::test(migrations = "../../migrations")]
async fn channels_never_reveal_their_secrets(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let waha = json!({"name": "Grup NOC", "provider": "waha", "base_url": "http://waha.rahasia:3000",
        "target": "120363@g.us", "secret": "kunci-rahasia"});
    let created = app.call("POST", PATH, &admin, Some(waha.clone())).await?;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    assert_eq!(created.json["has_secret"], true);
    let id = created.json["id"].as_str().ok_or("tanpa id")?.to_owned();
    let list = app.call("GET", PATH, &admin, None).await?;
    for reply in [&created, &list] {
        assert!(!reply.text.contains("rahasia"), "{}", reply.text);
    }
    let stored: (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT base_url_enc, secret_enc FROM notification_channels")
            .fetch_one(&app.db)
            .await?;
    for bytes in [stored.0, stored.1] {
        assert!(!bytes.windows(7).any(|w| w == b"rahasia"));
    }

    let again = app.call("POST", PATH, &admin, Some(waha)).await?;
    assert_eq!(again.status, StatusCode::CONFLICT);
    for (field, body) in [
        (
            "target",
            json!({"name": "x", "provider": "waha", "base_url": "http://x", "target": "08"}),
        ),
        (
            "base_url",
            json!({"name": "x", "provider": "waha", "target": "1@g.us"}),
        ),
        (
            "base_url",
            json!({"name": "x", "provider": "waha", "base_url": "x", "target": "1@g.us"}),
        ),
        (
            "secret",
            json!({"name": "x", "provider": "telegram", "target": "-1"}),
        ),
        (
            "session",
            json!({"name": "x", "provider": "waha", "base_url": "http://x", "target": "1@g.us",
                "session": "../x"}),
        ),
        (
            "base_url",
            json!({"name": "x", "provider": "waha", "base_url": "http://169.254.169.254",
                "target": "1@g.us"}),
        ),
        (
            "body",
            json!({"name": "x", "provider": "fonnte", "target": "1"}),
        ),
    ] {
        let reply = app.call("POST", PATH, &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            reply.json["error"]["fields"][field].is_string(),
            "{}",
            reply.text
        );
    }

    let path = format!("{PATH}/{id}");
    for session in ["", "a b", "a/b"] {
        let body = json!({"session": session});
        let reply = app.call("PATCH", &path, &admin, Some(body)).await?;
        assert!(
            reply.json["error"]["fields"]["session"].is_string(),
            "{}",
            reply.text
        );
    }
    // Token lama tidak ikut ke alamat baru.
    let moved = json!({"base_url": "http://lain:3000"});
    let reply = app.call("PATCH", &path, &admin, Some(moved)).await?;
    assert!(reply.json["error"]["fields"]["secret"].is_string());
    let moved = json!({"base_url": "http://lain:3000", "secret": null, "min_severity": "warning"});
    let reply = app.call("PATCH", &path, &admin, Some(moved)).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json["has_secret"], false);
    assert_eq!(reply.json["min_severity"], "warning");

    sqlx::query("UPDATE notification_channels SET from_env = true")
        .execute(&app.db)
        .await?;
    for (method, body) in [("PATCH", Some(json!({"enabled": false}))), ("DELETE", None)] {
        let reply = app.call(method, &path, &admin, body).await?;
        assert_eq!(reply.status, StatusCode::CONFLICT);
    }
    sqlx::query("UPDATE notification_channels SET from_env = false")
        .execute(&app.db)
        .await?;
    let reply = app.call("DELETE", &path, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn sirens_have_their_own_settings(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let settings = json!({"output": 0, "seconds": 30, "triggers": ["link_down", "device_down"],
        "quiet_from": "22:00", "quiet_to": "05:30"});
    let siren = |change: serde_json::Value| {
        let mut body = json!({"name": "Sirine NOC", "provider": "shelly",
            "target": "192.168.10.50", "siren": settings.clone()});
        for (key, value) in change.as_object().into_iter().flatten() {
            match key.strip_prefix("siren.") {
                Some(key) => body["siren"][key] = value.clone(),
                None => body[key] = value.clone(),
            }
        }
        body
    };
    for (field, change) in [
        ("target", json!({"target": "http://192.168.10.50/"})),
        ("target", json!({"target": "169.254.169.254"})),
        ("target", json!({"target": "127.0.0.1:8080"})),
        ("target", json!({"target": "localhost"})),
        ("base_url", json!({"base_url": "http://x"})),
        ("secret", json!({"secret": "x"})),
        ("session", json!({"session": "x"})),
        ("is_fallback", json!({"is_fallback": true})),
        ("siren", json!({"siren": null})),
        ("siren.output", json!({"siren.output": 8})),
        ("siren.seconds", json!({"siren.seconds": 4})),
        ("siren.seconds", json!({"siren.seconds": 121})),
        ("siren.triggers", json!({"siren.triggers": []})),
        ("body", json!({"siren.triggers": ["disk_space"]})),
        ("siren.quiet_to", json!({"siren.quiet_to": null})),
        ("siren.quiet_to", json!({"siren.quiet_to": "22:00"})),
        ("body", json!({"siren.quiet_to": "25:00"})),
    ] {
        let reply = app.call("POST", PATH, &admin, Some(siren(change))).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            reply.json["error"]["fields"][field].is_string(),
            "{field}: {}",
            reply.text
        );
    }
    let created = app
        .call("POST", PATH, &admin, Some(siren(json!({}))))
        .await?;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    assert_eq!(created.json["siren"], settings);
    let id = created.json["id"].as_str().ok_or("tanpa id")?.to_owned();

    // Sirine saja tidak berarti gangguan dikirim ke grup.
    let summary = app.call("GET", "/dashboard/summary", &admin, None).await?;
    let seen = &summary.json["notifications"];
    assert_eq!(seen["gateways"], 0);
    assert_eq!(seen["sirens"], 1);
    assert_eq!(seen["sirens_unchecked"], 1);

    let path = format!("{PATH}/{id}");
    let quiet_off = json!({"seconds": 60, "triggers": ["interface_down"]});
    let body = json!({"name": "Sirine", "siren": quiet_off});
    let reply = app.call("PATCH", &path, &admin, Some(body)).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let expected = json!({"output": 0, "seconds": 60, "triggers": ["interface_down"],
        "quiet_from": null, "quiet_to": null});
    assert_eq!(reply.json["siren"], expected);
    for body in [json!({"secret": "x"}), json!({"is_fallback": true})] {
        let reply = app.call("PATCH", &path, &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let test = json!({"channel_id": id});
    let reply = app
        .call("POST", "/notifications/test", &admin, Some(test))
        .await?;
    assert_eq!(reply.json["text"], "Uji sirine NMS.", "{}", reply.text);

    // Kanal pesan tidak punya pengaturan sirine.
    let telegram = json!({"name": "TG", "provider": "telegram", "target": "-1", "secret": "1:a"});
    let mut wrong = telegram.clone();
    wrong["siren"] = settings.clone();
    let reply = app.call("POST", PATH, &admin, Some(wrong)).await?;
    assert!(reply.json["error"]["fields"]["siren"].is_string());
    let reply = app.call("POST", PATH, &admin, Some(telegram)).await?;
    assert!(reply.json["siren"].is_null(), "{}", reply.text);

    let reply = app.call("DELETE", &path, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn test_messages_and_failures_are_visible(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    // Tanpa kanal, dan kanal yang belum diperiksa, tidak boleh terlihat seperti gateway yang siap.
    let gateways = async |all: i64, down: i64, unchecked: i64| -> TestResult {
        let summary = app.call("GET", "/dashboard/summary", &viewer, None).await?;
        let seen = &summary.json["notifications"];
        assert_eq!(seen["gateways"], all);
        assert_eq!(seen["gateways_down"], down);
        assert_eq!(seen["gateways_unchecked"], unchecked);
        Ok(())
    };
    gateways(0, 0, 0).await?;
    let body = json!({"name": "TG", "provider": "telegram", "target": "-1", "secret": "1:a"});
    let created = app.call("POST", PATH, &admin, Some(body)).await?;
    gateways(1, 0, 1).await?;
    let channel = json!({"channel_id": created.json["id"]});
    let test = "/notifications/test";
    for token in [&operator, &viewer] {
        let reply = app.call("POST", test, token, Some(channel.clone())).await?;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
    }
    let reply = app
        .call("POST", test, &admin, Some(channel.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text);
    let id = reply.json["id"].as_i64().ok_or("tanpa id")?;

    let retry = format!("/notifications/outbox/{id}/retry");
    let reply = app.call("POST", &retry, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    sqlx::raw_sql(
        "UPDATE notification_outbox SET status = 'dead', attempts = 9, last_error = 'mati';
         INSERT INTO notification_channel_health (channel_id, ok, detail)
         SELECT id, false, 'sesi SCAN_QR_CODE' FROM notification_channels",
    )
    .execute(&app.db)
    .await?;
    let summary = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    let expected = json!({
        "failed": 0, "dead": 1, "gateways": 1, "gateways_down": 1, "gateways_unchecked": 0,
        "sirens": 0, "sirens_down": 0, "sirens_unchecked": 0
    });
    assert_eq!(summary.json["notifications"], expected);
    let list = app.call("GET", PATH, &operator, None).await?;
    assert_eq!(list.json["items"][0]["healthy"], false);
    let dead = "/notifications/outbox?status=dead";
    let list = app.call("GET", dead, &operator, None).await?;
    assert_eq!(list.json["items"][0]["last_error"], "mati");
    let reply = app.call("GET", dead, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = app.call("POST", &retry, &operator, None).await?;
    assert_eq!(reply.json["status"], "pending", "{}", reply.text);

    // Mematikan kanal membatalkan antreannya.
    let path = format!("{PATH}/{}", created.json["id"].as_str().ok_or("id")?);
    let off = json!({"enabled": false});
    app.call("PATCH", &path, &admin, Some(off)).await?;
    let list = app.call("GET", dead, &operator, None).await?;
    assert_eq!(list.json["total"], 1);
    let reply = app.call("POST", test, &admin, Some(channel)).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    Ok(())
}
