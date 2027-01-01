mod common;

use std::time::Duration;

use axum::http::StatusCode;
use common::{App, TestResult, app};
use nms_api::users::Role;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::net::UdpSocket;

const COMMUNITY: &str = "komunitas-rahasia";

fn v2c(name: &str, host: &str) -> Value {
    json!({"name": name, "hostname_or_ip": host, "snmp": {"version": "v2c", "community": COMMUNITY}})
}

async fn create(app: &App, token: &str, body: Value) -> common::AnyResult<String> {
    let reply = app.call("POST", "/devices", token, Some(body)).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    Ok(format!(
        "/devices/{}",
        reply.json["id"].as_str().ok_or("tanpa id")?
    ))
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_protected_route_needs_login(db: PgPool) -> TestResult {
    let app = app(db)?;
    let device = "/devices/00000000-0000-0000-0000-000000000000";
    let user = "/users/00000000-0000-0000-0000-000000000000";
    let test = format!("{device}/test-snmp");
    let zero = "00000000-0000-0000-0000-000000000000";
    for (method, path) in [
        ("GET", "/auth/me"),
        ("GET", "/users"),
        ("POST", "/users"),
        ("PATCH", user),
        ("DELETE", user),
        ("GET", "/devices"),
        ("POST", "/devices"),
        ("GET", device),
        ("PATCH", device),
        ("DELETE", device),
        ("POST", &test),
        ("GET", &format!("{device}/interfaces")),
        ("GET", &format!("{device}/metrics")),
        ("PATCH", &format!("{device}/health")),
        ("PATCH", &format!("/interfaces/{zero}")),
        ("GET", &format!("/interfaces/{zero}/metrics")),
        ("GET", "/dashboard/summary"),
        ("GET", "/alerts"),
        ("POST", &format!("/alerts/{zero}/acknowledge")),
        ("POST", &format!("/alerts/{zero}/resolve")),
        ("POST", "/auth/ws-ticket"),
        ("GET", "/ws"),
        ("POST", &format!("{device}/maintenance")),
        ("DELETE", &format!("{device}/maintenance")),
        ("GET", "/pops"),
        ("POST", "/pops"),
        ("GET", &format!("/pops/{zero}")),
        ("PATCH", &format!("/pops/{zero}")),
        ("DELETE", &format!("/pops/{zero}")),
        ("GET", "/links"),
        ("POST", "/links"),
        ("GET", &format!("/links/{zero}")),
        ("PATCH", &format!("/links/{zero}")),
        ("DELETE", &format!("/links/{zero}")),
        ("POST", &format!("/links/{zero}/maintenance")),
        ("DELETE", &format!("/links/{zero}/maintenance")),
        ("GET", &format!("/links/{zero}/events")),
        ("GET", "/logs"),
        ("GET", "/optics"),
        ("GET", "/optics/normals"),
        ("GET", &format!("/interfaces/{zero}/optics")),
        ("PATCH", &format!("/interfaces/{zero}/optics")),
        ("GET", "/reports/availability"),
        ("GET", "/notifications/channels"),
        ("POST", "/notifications/channels"),
        ("PATCH", &format!("/notifications/channels/{zero}")),
        ("DELETE", &format!("/notifications/channels/{zero}")),
        ("POST", "/notifications/test"),
        ("GET", "/vpn/server"),
        ("PATCH", "/vpn/server"),
        ("GET", "/vpn/peers"),
        ("POST", "/vpn/peers"),
        ("PATCH", &format!("/vpn/peers/{zero}")),
        ("DELETE", &format!("/vpn/peers/{zero}")),
        ("GET", &format!("/vpn/peers/{zero}/config")),
        ("GET", "/notifications/outbox"),
        ("POST", "/notifications/outbox/1/retry"),
    ] {
        let reply = app.call(method, path, "", None).await?;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {path}");
        assert_eq!(reply.json["error"]["code"], "unauthorized");
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn role_matrix(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    // Nama host tak valid secara DNS membuat uji SNMP selesai tanpa menunggu.
    let device = create(&app, &admin, v2c("sw", "sw.invalid")).await?;
    let test = format!("{device}/test-snmp");
    let user = "/users/00000000-0000-0000-0000-000000000000";

    let creds = json!({"snmp": {"version": "v2c", "community": "x"}});
    // (metode, path, isi, operator, viewer)
    let cases = [
        ("GET", "/devices", None, 200, 200),
        ("GET", device.as_str(), None, 200, 200),
        (
            "PATCH",
            &device,
            Some(json!({"name": "baru", "enabled": false})),
            200,
            403,
        ),
        (
            "PATCH",
            &device,
            Some(json!({"hostname_or_ip": "10.9.9.9"})),
            403,
            403,
        ),
        ("PATCH", &device, Some(json!({"snmp_port": 1161})), 403, 403),
        ("PATCH", &device, Some(creds), 403, 403),
        ("POST", &test, None, 200, 403),
        ("POST", "/devices", Some(v2c("lain", "10.0.0.2")), 403, 403),
        ("DELETE", &device, None, 403, 403),
        ("GET", "/users", None, 403, 403),
        ("PATCH", user, Some(json!({"role": "admin"})), 403, 403),
        ("DELETE", user, None, 403, 403),
    ];
    for (method, path, body, for_operator, for_viewer) in cases {
        for (token, expected) in [(&operator, for_operator), (&viewer, for_viewer)] {
            let reply = app.call(method, path, token, body.clone()).await?;
            assert_eq!(
                reply.status.as_u16(),
                expected,
                "{method} {path}: {}",
                reply.text
            );
        }
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn crud_and_filters(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let mut body = v2c("Lantai 1", "10.0.0.1");
    body["vendor"] = json!("Contoh");
    let one = create(&app, &admin, body).await?;
    create(&app, &admin, v2c("Lantai 2", "sw2.example.com")).await?;

    let duplicate = app
        .call(
            "POST",
            "/devices",
            &admin,
            Some(v2c("lain", "SW2.example.com")),
        )
        .await?;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);

    for (query, total) in [
        ("", 2),
        ("?search=LANTAI", 2),
        ("?search=sw2", 1),
        ("?search=%25", 0),
        ("?status=unknown", 2),
        ("?status=up", 0),
    ] {
        let reply = app
            .call("GET", &format!("/devices{query}"), &admin, None)
            .await?;
        assert_eq!(reply.json["total"], total, "{query}");
        assert_eq!(reply.json["items"].as_array().map(Vec::len), Some(total));
    }
    for bad in [
        "?limit=0",
        "?limit=201",
        "?offset=-1",
        "?status=x",
        "?asing=1",
    ] {
        let reply = app
            .call("GET", &format!("/devices{bad}"), &admin, None)
            .await?;
        assert!(reply.status.is_client_error(), "{bad}");
    }

    // Field yang tidak dikirim tetap; null mengosongkan.
    let reply = app
        .call(
            "PATCH",
            &one,
            &admin,
            Some(json!({"poll_interval_sec": 30})),
        )
        .await?;
    assert_eq!(reply.json["vendor"], "Contoh");
    assert_eq!(reply.json["poll_interval_sec"], 30);
    let reply = app
        .call("PATCH", &one, &admin, Some(json!({"vendor": null})))
        .await?;
    assert_eq!(reply.json["vendor"], Value::Null);
    assert_eq!(reply.json["name"], "Lantai 1");

    let reply = app.call("DELETE", &one, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = app.call("GET", &one, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM device_snmp_credentials")
        .fetch_one(&app.db)
        .await?;
    assert_eq!(left, 1);
    let reply = app.call("GET", "/devices/bukan-uuid", &admin, None).await?;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn rejects_invalid_input(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let key = json!({"protocol": "sha256", "password": "rahasia-auth"});
    let short = json!({"protocol": "sha256", "password": "pendek"});
    let privacy = json!({"protocol": "aes128", "password": "rahasia-priv"});
    for (field, value) in [
        ("name", json!("")),
        ("hostname_or_ip", json!("10.0.0.300")),
        ("hostname_or_ip", json!("http://sw1")),
        ("hostname_or_ip", json!("0.0.0.0")),
        ("snmp_port", json!(0)),
        ("snmp_port", json!(65536)),
        ("poll_interval_sec", json!(9)),
        ("poll_interval_sec", json!(86401)),
        // Mass assignment.
        ("status", json!("up")),
        ("id", json!("00000000-0000-0000-0000-000000000000")),
        ("snmp", json!({"version": "v1", "community": "x"})),
        ("snmp", json!({"version": "v2c", "community": ""})),
        (
            "snmp",
            json!({"version": "v2c", "community": "x", "username": "u"}),
        ),
        ("snmp", json!({"version": "v3", "username": ""})),
        (
            "snmp",
            json!({"version": "v3", "username": "u", "auth": short}),
        ),
        (
            "snmp",
            json!({"version": "v3", "username": "u", "privacy": privacy}),
        ),
        (
            "snmp",
            json!({"version": "v3", "username": "u", "auth": key, "community": "x"}),
        ),
    ] {
        let mut body = v2c("sw", "10.0.0.1");
        body[field] = value.clone();
        let reply = app.call("POST", "/devices", &admin, Some(body)).await?;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field} {value}"
        );
        assert_eq!(reply.json["error"]["code"], "validation");
        assert!(!reply.text.contains("rahasia-"));
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn credentials_are_encrypted_and_never_returned(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let (auth, privacy) = ("rahasia-auth-123", "rahasia-priv-456");
    let device = create(&app, &admin, v2c("sw", "10.0.0.1")).await?;
    let before = app.call("GET", &device, &admin, None).await?;
    assert_eq!(before.json["snmp"]["version"], "v2c");
    assert_eq!(before.json["snmp"]["has_community"], true);

    let v3 = json!({"snmp": {"version": "v3", "username": "monitor",
        "auth": {"protocol": "sha256", "password": auth},
        "privacy": {"protocol": "aes256c", "password": privacy}}});
    let after = app.call("PATCH", &device, &admin, Some(v3)).await?;
    assert_eq!(after.status, StatusCode::OK, "{}", after.text);
    assert_eq!(
        after.json["snmp"],
        json!({"version": "v3", "has_community": false, "username": "monitor",
            "security_level": "authPriv", "auth_protocol": "sha256", "has_auth_password": true,
            "priv_protocol": "aes256c", "has_priv_password": true})
    );
    create(&app, &admin, v2c("sw2", "10.0.0.2")).await?;

    // Seluruh isi tabel, dengan bytea sebagai hex, tidak boleh memuat rahasianya.
    let dump: String =
        sqlx::query_scalar("SELECT string_agg(c::text, ' ') FROM device_snmp_credentials c")
            .fetch_one(&app.db)
            .await?;
    let list = app.call("GET", "/devices", &admin, None).await?;
    for secret in [COMMUNITY, auth, privacy] {
        let hex: String = secret.bytes().map(|b| format!("{b:02x}")).collect();
        assert!(!dump.contains(secret) && !dump.contains(&hex));
        for reply in [&before, &after, &list] {
            assert!(!reply.text.contains(secret) && !reply.text.contains(&hex));
        }
    }
    assert!(!list.text.contains("_enc"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn snmp_test_sends_stored_community_and_reports_timeout(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    // Perangkat bisu: menerima permintaan, tidak pernah menjawab.
    let silent = UdpSocket::bind("127.0.0.1:0").await?;
    let mut body = v2c("sw", "127.0.0.1");
    body["snmp_port"] = json!(silent.local_addr()?.port());
    let device = create(&app, &admin, body).await?;
    let reply = app
        .call("POST", &format!("{device}/test-snmp"), &admin, None)
        .await?;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json["success"], false);
    assert_eq!(reply.json["error"]["code"], "timeout");
    assert!(!reply.text.contains(COMMUNITY));

    let mut packet = [0u8; 1500];
    let (length, _) =
        tokio::time::timeout(Duration::from_secs(1), silent.recv_from(&mut packet)).await??;
    let sent = packet.get(..length).unwrap_or_default();
    assert!(
        sent.windows(COMMUNITY.len())
            .any(|w| w == COMMUNITY.as_bytes())
    );
    Ok(())
}
