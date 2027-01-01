//! Pengaturan dan perintah OTDR: siapa yang boleh, dan apa yang diserahkan ke worker.

mod common;

use axum::http::{StatusCode, header};
use common::{App, TestResult, app};
use nms_api::users::Role;
use serde_json::json;
use sqlx::PgPool;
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

#[sqlx::test(migrations = "../../migrations")]
async fn admins_choose_ports_and_operators_switch_them(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let technician = app.token("teknisi", Role::Technician).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let (device, port) = router(&app).await?;
    let (settings, switch) = (
        format!("/devices/{device}/otdr"),
        format!("/interfaces/{port}/otdr"),
    );
    let commands = format!("{settings}/commands");
    let choice = json!({"interface_ids": [port]});

    for (token, denied) in [
        (
            &operator,
            vec![
                ("GET", &settings),
                ("GET", &commands),
                ("DELETE", &settings),
            ],
        ),
        (
            &viewer,
            vec![("GET", &settings), ("POST", &switch), ("DELETE", &switch)],
        ),
        (
            &technician,
            vec![("GET", &settings), ("POST", &switch), ("DELETE", &switch)],
        ),
    ] {
        for (method, path) in denied {
            let reply = app.call(method, path, token, None).await?;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {path}");
        }
    }
    let reply = app
        .call("PUT", &settings, &operator, Some(choice.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    // Belum ada site VPN, jadi perintah tulis tidak boleh dikirim ke sana.
    let reply = app.call("GET", &settings, &admin, None).await?;
    assert_eq!(reply.json["blocked"], "not_vpn");
    let reply = app
        .call("PUT", &settings, &admin, Some(choice.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let site = json!({"name": "Pamah", "allowed_subnets": ["192.168.10.0/24"]});
    app.call("POST", "/vpn/peers", &admin, Some(site)).await?;
    let reply = app.call("POST", &switch, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT, "belum diizinkan");

    let other = json!({"interface_ids": [Uuid::nil()]});
    let reply = app.call("PUT", &settings, &admin, Some(other)).await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = app.call("PUT", &settings, &admin, Some(choice)).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(
        (&reply.json["ready"], &reply.json["ports"][0]["allowed"]),
        (&json!(true), &json!(true))
    );

    let reply = app.call("GET", &commands, &admin, None).await?;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let text = reply.json["content"].as_str().ok_or("tanpa isi")?;
    assert!(text.contains("addresses=10.99.10.1/32") && text.contains("nms-otdr-off-26"));
    let secret = text
        .split("authentication-password=\"")
        .nth(1)
        .and_then(|t| t.split('"').next())
        .ok_or("tanpa sandi")?;
    let stored: Vec<u8> = sqlx::query_scalar("SELECT auth_key_enc FROM otdr_devices")
        .fetch_one(&app.db)
        .await?;
    assert!(!String::from_utf8_lossy(&stored).contains(secret));

    // Worker tiruan: catat portnya mati begitu perintahnya masuk.
    let db = app.db.clone();
    let worker = tokio::spawn(async move {
        loop {
            let done = sqlx::query(
                "UPDATE otdr_cuts SET command = NULL, off_at = now(),
                        ends_at = now() + interval '60 minutes' WHERE command = 'off'",
            )
            .execute(&db)
            .await;
            if done.is_ok_and(|d| d.rows_affected() > 0) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
    let reply = app.call("POST", &switch, &operator, None).await?;
    assert_eq!(reply.json["success"], true, "{}", reply.text);
    worker.await?;
    let list = format!("/devices/{device}/interfaces");
    let reply = app.call("GET", &list, &technician, None).await?;
    assert_eq!(reply.json["items"][0]["otdr_allowed"], true);
    assert!(reply.json["items"][0]["otdr_until"].is_string());

    // Selama masih mati, izinnya tidak bisa dicabut.
    let reply = app.call("DELETE", &settings, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    sqlx::query("UPDATE otdr_cuts SET ended_at = now()")
        .execute(&app.db)
        .await?;
    let reply = app.call("DELETE", &switch, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT, "tidak sedang mati");
    let reply = app.call("DELETE", &settings, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.text.contains("/snmp community remove"));
    let reply = app.call("GET", &settings, &admin, None).await?;
    assert_eq!(reply.json["ready"], false);
    Ok(())
}
