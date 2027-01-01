//! Login SSH perangkat dan perintah port: siapa yang boleh, dan apa yang diserahkan ke worker.

mod common;

use axum::http::StatusCode;
use common::{App, TestResult, app};
use nms_api::users::Role;
use serde_json::json;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use uuid::Uuid;

async fn router(app: &App) -> common::AnyResult<(Uuid, Uuid)> {
    let device: Uuid = sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, sys_object_id)
         VALUES ('CRS', '192.168.10.2', 'v2c', '1.3.6.1.4.1.14988.1') RETURNING id",
    )
    .fetch_one(&app.db)
    .await?;
    let port: Uuid = sqlx::query_scalar(
        "INSERT INTO interfaces (device_id, if_index, if_name, oper_status)
         VALUES ($1, 26, 'sfp-sfpplus1', 1) RETURNING id",
    )
    .bind(device)
    .fetch_one(&app.db)
    .await?;
    Ok((device, port))
}

/// Worker tiruan: jalankan `sql` sampai ada baris yang berubah.
fn worker(db: &PgPool, sql: &'static str) -> JoinHandle<()> {
    let db = db.clone();
    tokio::spawn(async move {
        loop {
            let done = sqlx::query(sql).execute(&db).await;
            if done.is_ok_and(|d| d.rows_affected() > 0) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_prepare_ports_and_operators_switch_them(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let technician = app.token("teknisi", Role::Technician).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let (device, port) = router(&app).await?;
    let settings = format!("/devices/{device}/port-control");
    let (login, test, ports) = (
        format!("{settings}/login"),
        format!("{settings}/login/test"),
        format!("{settings}/ports"),
    );
    let (disable, enable) = (
        format!("/interfaces/{port}/disable"),
        format!("/interfaces/{port}/enable"),
    );
    let secret = "Sangat-Rahasia-77";
    let account = json!({"username": "nms", "password": secret});
    let choice = json!({"interface_ids": [port]});

    for (token, may_switch) in [(&operator, true), (&viewer, false), (&technician, false)] {
        for (method, path, body) in [
            ("GET", &settings, None),
            ("DELETE", &settings, None),
            ("PUT", &login, Some(&account)),
            ("POST", &test, None),
            ("PUT", &ports, Some(&choice)),
        ] {
            let reply = app.call(method, path, token, body.cloned()).await?;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {path}");
        }
        for path in [&disable, &enable] {
            let reply = app.call("POST", path, token, None).await?;
            let expected = if may_switch {
                StatusCode::CONFLICT
            } else {
                StatusCode::FORBIDDEN
            };
            assert_eq!(reply.status, expected, "{path}");
        }
    }

    // Belum ada site VPN, jadi password tidak boleh dikirim ke sana.
    let reply = app.call("GET", &settings, &admin, None).await?;
    assert_eq!(reply.json["blocked"], "not_vpn");
    let reply = app
        .call("PUT", &login, &admin, Some(account.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let site = json!({"name": "Pamah", "allowed_subnets": ["192.168.10.0/24"]});
    app.call("POST", "/vpn/peers", &admin, Some(site)).await?;
    let reply = app.call("GET", &settings, &admin, None).await?;
    let commands = reply.json["site_commands"]
        .as_str()
        .ok_or("tanpa perintah")?;
    assert!(
        commands.contains("src-address=10.99.10.1 dst-address=192.168.10.0/24"),
        "{commands}"
    );
    let commands = reply.json["user_commands"]
        .as_str()
        .ok_or("tanpa perintah")?;
    assert!(commands.contains("address=10.99.10.1/32") && !commands.contains("password"));

    for bad in [
        json!({"username": "-oProxyCommand=x", "password": "a"}),
        json!({"username": "nms", "password": "a\nb"}),
    ] {
        let reply = app.call("PUT", &login, &admin, Some(bad)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let answer = worker(
        &app.db,
        "UPDATE device_ssh SET tested_at = now(), test_error = 'login SSH ditolak' WHERE tested_at IS NULL",
    );
    let reply = app
        .call("PUT", &login, &admin, Some(account.clone()))
        .await?;
    answer.await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json["login"]["verified"], false);
    assert_eq!(reply.json["login"]["test_error"], "login SSH ditolak");
    let reply = app
        .call("PUT", &ports, &admin, Some(choice.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::CONFLICT, "login belum berhasil");
    let answer = worker(
        &app.db,
        "UPDATE device_ssh SET tested_at = now(), host_key = 'ssh-ed25519 AAAA' WHERE tested_at IS NULL",
    );
    let reply = app.call("POST", &test, &admin, None).await?;
    answer.await?;
    assert_eq!(reply.json["login"]["verified"], true, "{}", reply.text);
    assert!(!reply.text.contains(secret) && !reply.text.contains("AAAA"));
    let stored: Vec<u8> = sqlx::query_scalar("SELECT password_enc FROM device_ssh")
        .fetch_one(&app.db)
        .await?;
    assert!(!String::from_utf8_lossy(&stored).contains(secret));

    let other = json!({"interface_ids": [Uuid::nil()]});
    let reply = app.call("PUT", &ports, &admin, Some(other)).await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = app.call("PUT", &ports, &admin, Some(choice)).await?;
    assert_eq!(
        reply.json["ports"][0]["controllable"], true,
        "{}",
        reply.text
    );

    let answer = worker(
        &app.db,
        "UPDATE port_cuts SET command = NULL, off_at = now(), ends_at = now() + interval '60 minutes'
         WHERE command = 'off'",
    );
    let reply = app.call("POST", &disable, &operator, None).await?;
    answer.await?;
    assert_eq!(reply.json["success"], true, "{}", reply.text);
    let list = format!("/devices/{device}/interfaces");
    let reply = app.call("GET", &list, &technician, None).await?;
    assert_eq!(reply.json["items"][0]["controllable"], true);
    assert!(reply.json["items"][0]["off_until"].is_string());

    // Selama masih mati, tidak bisa dimatikan lagi dan login-nya tidak bisa dihapus.
    let reply = app.call("POST", &disable, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let reply = app.call("DELETE", &settings, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let answer = worker(
        &app.db,
        "UPDATE port_cuts SET command = NULL, ended_at = now() WHERE command = 'on'",
    );
    let reply = app.call("POST", &enable, &operator, None).await?;
    answer.await?;
    assert_eq!(reply.json["success"], true, "{}", reply.text);
    assert!(reply.json["off_until"].is_null());

    let reply = app.call("DELETE", &settings, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = app.call("GET", &settings, &admin, None).await?;
    assert!(reply.json["login"].is_null());
    assert_eq!(reply.json["ports"][0]["controllable"], false);
    Ok(())
}
