//! Pengelolaan VPN: hak akses, validasi, kerahasiaan kunci, dan export config.

mod common;

use axum::http::StatusCode;
use common::{App, TestResult, app};
use nms_api::users::Role;
use serde_json::{Value, json};
use sqlx::PgPool;

const PEERS: &str = "/vpn/peers";

async fn add(app: &App, token: &str, name: &str, nets: &[&str]) -> common::AnyResult<Value> {
    let body = json!({"name": name, "allowed_subnets": nets});
    let reply = app.call("POST", PEERS, token, Some(body)).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    Ok(reply.json)
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_admins_may_use_it(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let peer = add(&app, &admin, "Pamah", &["192.168.10.0/24"]).await?;
    let peer = format!("{PEERS}/{}", peer["id"].as_str().unwrap_or_default());
    let config = format!("{peer}/config?format=wg");
    let operator = app.token("operator", Role::Operator).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    for (token, status) in [("", 401), (&operator, 403), (&viewer, 403)] {
        for (method, path, body) in [
            ("GET", "/vpn/server", None),
            (
                "PATCH",
                "/vpn/server",
                Some(json!({"endpoint_host": "a.example"})),
            ),
            ("GET", PEERS, None),
            (
                "POST",
                PEERS,
                Some(json!({"name": "x", "allowed_subnets": []})),
            ),
            ("PATCH", &peer, Some(json!({"enabled": false}))),
            ("GET", &config, None),
            ("DELETE", &peer, None),
        ] {
            let reply = app.call(method, path, token, body).await?;
            assert_eq!(reply.status.as_u16(), status, "{method} {path}");
        }
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn keys_stay_secret_and_config_is_audited(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let server = app.call("GET", "/vpn/server", &admin, None).await?;
    assert_eq!(server.json["tunnel_cidr"], "10.99.10.0/24");
    assert_eq!(server.json["listen_port"], 51820);
    assert!(!server.text.contains("private"));
    let again = app.call("GET", "/vpn/server", &admin, None).await?;
    assert_eq!(server.json["public_key"], again.json["public_key"]);

    let peer = add(&app, &admin, "POP Pamah", &["192.168.10.0/24"]).await?;
    assert_eq!(peer["tunnel_ip"], "10.99.10.2");
    assert_eq!(
        (&peer["has_private_key"], &peer["connected"]),
        (&json!(true), &json!(false))
    );
    let path = format!("{PEERS}/{}", peer["id"].as_str().unwrap_or_default());
    let wg = format!("{path}/config?format=wg");
    // Tanpa alamat publik, config tidak berguna.
    assert_eq!(
        app.call("GET", &wg, &admin, None).await?.status,
        StatusCode::CONFLICT
    );
    let host = json!({"endpoint_host": "vpn.example.com"});
    assert_eq!(
        app.call("PATCH", "/vpn/server", &admin, Some(host))
            .await?
            .status,
        StatusCode::OK
    );

    let reply = app.call("GET", &wg, &admin, None).await?;
    assert_eq!(reply.headers["cache-control"], "no-store");
    assert_eq!(reply.json["sensitive"], true);
    let text = reply.json["content"].as_str().unwrap_or_default();
    let line = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert_eq!(line("Endpoint = "), "vpn.example.com:51820");
    assert_eq!(
        line("PublicKey = "),
        server.json["public_key"].as_str().unwrap_or_default()
    );
    let (private, shared) = (line("PrivateKey = "), line("PresharedKey = "));
    assert_eq!((private.len(), shared.len()), (44, 44));
    let mikrotik = app
        .call(
            "GET",
            &format!("{path}/config?format=mikrotik"),
            &admin,
            None,
        )
        .await?;
    let script = mikrotik.json["content"].as_str().unwrap_or_default();
    assert!(script.contains(&private) && script.contains("/interface wireguard"));
    let bad = app
        .call("GET", &format!("{path}/config?format=x"), &admin, None)
        .await?;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    // Tidak muncul di jawaban lain, dan tersimpan terenkripsi.
    let list = app.call("GET", PEERS, &admin, None).await?;
    assert!(!list.text.contains(&private) && !list.text.contains(&shared));
    assert_eq!(list.json["items"][0]["config_exported_by"], "admin");
    let plain: bool = sqlx::query_scalar(
        "SELECT position(convert_to($1, 'UTF8') IN client_private_key_enc) > 0
             OR position(convert_to($2, 'UTF8') IN preshared_key_enc) > 0 FROM vpn_peers",
    )
    .bind(&private)
    .bind(&shared)
    .fetch_one(&app.db)
    .await?;
    assert!(!plain);

    // Kunci baru, lalu kunci milik site sendiri.
    let body = json!({"regenerate_keys": true});
    let renewed = app.call("PATCH", &path, &admin, Some(body)).await?;
    assert_ne!(renewed.json["public_key"], peer["public_key"]);
    let text = app.call("GET", &wg, &admin, None).await?.text;
    assert!(!text.contains(&private) && !text.contains(&shared));
    let own = json!({"public_key": server.json["public_key"]});
    let own = app.call("PATCH", &path, &admin, Some(own)).await?;
    assert_eq!(own.json["has_private_key"], false);
    let reply = app.call("GET", &wg, &admin, None).await?;
    assert_eq!(reply.json["has_private_key"], false);
    assert!(reply.text.contains("ISI_KUNCI_PRIVAT"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn networks_and_names_are_checked(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let first = add(&app, &admin, "Pamah", &["192.168.10.0/24", "10.1.0.0/16"]).await?;
    sqlx::query(
        "INSERT INTO system_heartbeats (component, status, details_json)
         VALUES ('vpn_gateway', 'ok', '{\"networks\": [\"172.21.0.0/16\"]}')",
    )
    .execute(&app.db)
    .await?;
    for bad in [
        "0.0.0.0/0",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "192.168.10.0/25",
        "10.0.0.0/8",
        "10.99.10.0/28",
        "172.21.5.0/24",
        "192.168.20.1/24",
        "x",
        "::/0",
    ] {
        let body = json!({"name": "Lain", "allowed_subnets": [bad]});
        let reply = app.call("POST", PEERS, &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        assert!(
            reply.json["error"]["fields"]["allowed_subnets"].is_string(),
            "{bad}"
        );
    }
    for (field, body) in [
        (
            "name",
            json!({"name": "a\"; /system reset", "allowed_subnets": []}),
        ),
        (
            "public_key",
            json!({"name": "a", "allowed_subnets": [], "public_key": "x"}),
        ),
    ] {
        let reply = app.call("POST", PEERS, &admin, Some(body)).await?;
        assert!(
            reply.json["error"]["fields"][field].is_string(),
            "{field}: {}",
            reply.text
        );
    }
    for bad in ["", "http://a.example", "a.example:1", "127.0.0.1"] {
        let body = json!({"endpoint_host": bad});
        let reply = app.call("PATCH", "/vpn/server", &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let same = json!({"name": "PAMAH", "allowed_subnets": []});
    assert_eq!(
        app.call("POST", PEERS, &admin, Some(same)).await?.status,
        StatusCode::CONFLICT
    );

    // Jaringan sendiri tidak dianggap bentrok, dan alamat yang dibebaskan dipakai lagi.
    let path = format!("{PEERS}/{}", first["id"].as_str().unwrap_or_default());
    let body = json!({"allowed_subnets": ["192.168.10.0/25"], "enabled": false});
    let reply = app.call("PATCH", &path, &admin, Some(body)).await?;
    assert_eq!(
        reply.json["allowed_subnets"],
        json!(["192.168.10.0/25"]),
        "{}",
        reply.text
    );
    let second = add(&app, &admin, "Mahadir", &["10.1.0.0/16"]).await?;
    assert_eq!(second["tunnel_ip"], "10.99.10.3");
    assert_eq!(
        app.call("DELETE", &path, &admin, None).await?.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call("DELETE", &path, &admin, None).await?.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        add(&app, &admin, "Baru", &[]).await?["tunnel_ip"],
        "10.99.10.2"
    );
    Ok(())
}
