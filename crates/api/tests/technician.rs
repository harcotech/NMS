//! Teknisi hanya mendapat data dashboard. Semua route lain ditolak, tanpa membocorkan alamat perangkat.

mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use nms_api::users::Role;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "../../migrations")]
async fn technicians_only_reach_the_dashboard(db: PgPool) -> TestResult {
    let app = app(db)?;
    let token = app.token("teknisi", Role::Technician).await?;
    let device: Uuid = sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, status)
         VALUES ('sw-pamah', '10.9.8.7', 'v3', 'up') RETURNING id",
    )
    .fetch_one(&app.db)
    .await?;
    let port: Uuid = sqlx::query_scalar(
        "INSERT INTO interfaces (device_id, if_index, if_name, oper_status)
         VALUES ($1, 1, 'sfp1', 1) RETURNING id",
    )
    .bind(device)
    .fetch_one(&app.db)
    .await?;
    sqlx::query("INSERT INTO devices (name, hostname_or_ip, snmp_version, enabled) VALUES ('mati', '10.9.8.6', 'v2c', false)")
        .execute(&app.db)
        .await?;

    let interfaces = format!("/devices/{device}/interfaces");
    for path in [
        "/auth/me",
        "/dashboard/summary",
        "/dashboard/devices",
        "/links?limit=200",
        "/alerts?status=active",
        "/optics",
        "/pons",
        &interfaces,
    ] {
        let reply = app.call("GET", path, &token, None).await?;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.text);
        assert!(!reply.text.contains("10.9.8."), "{path}");
        assert!(!reply.text.contains("snmp"), "{path}");
    }
    let reply = app.call("GET", "/dashboard/devices", &token, None).await?;
    assert_eq!(reply.json.as_array().map(Vec::len), Some(1));
    assert_eq!(reply.json[0]["name"], "sw-pamah");
    let reply = app.call("POST", "/auth/ws-ticket", &token, None).await?;
    assert_eq!(reply.status, StatusCode::OK);

    let device = format!("/devices/{device}");
    let id = Uuid::new_v4();
    for (method, path) in [
        ("GET", "/devices".to_owned()),
        ("GET", device.clone()),
        ("PATCH", device.clone()),
        ("DELETE", device.clone()),
        ("GET", format!("{device}/metrics")),
        ("PATCH", format!("{device}/health")),
        ("POST", format!("{device}/maintenance")),
        ("POST", format!("{device}/test-snmp")),
        ("PATCH", format!("/interfaces/{port}")),
        ("GET", "/optics/normals".to_owned()),
        ("GET", format!("/interfaces/{port}/optics")),
        ("PATCH", format!("/interfaces/{port}/optics")),
        ("GET", "/logs".to_owned()),
        ("GET", "/pops".to_owned()),
        ("GET", "/services".to_owned()),
        ("GET", "/dashboard/traffic".to_owned()),
        ("GET", "/dashboard/link-history".to_owned()),
        ("GET", "/dashboard/services".to_owned()),
        ("GET", format!("/services/{id}")),
        ("POST", "/links".to_owned()),
        ("GET", format!("/links/{id}")),
        ("GET", "/reports/availability".to_owned()),
        ("POST", format!("/alerts/{id}/acknowledge")),
        ("POST", format!("/alerts/{id}/resolve")),
        ("GET", "/notifications/channels".to_owned()),
        ("GET", "/vpn/server".to_owned()),
        ("GET", "/system/update".to_owned()),
        ("POST", "/system/update".to_owned()),
        ("GET", "/users".to_owned()),
        ("POST", "/users".to_owned()),
    ] {
        let reply = app.call(method, &path, &token, Some(json!({}))).await?;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    let reply = app.call("GET", "/dashboard/devices", "", None).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_can_create_technicians(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let body = json!({"username": "teknisi1", "email": "t@example.com", "role": "technician",
                      "password": common::PASSWORD});
    let reply = app.call("POST", "/users", &admin, Some(body)).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    assert_eq!(reply.json["role"], "technician");
    let login = app.login("teknisi1", common::PASSWORD).await?;
    assert_eq!(login.json["user"]["role"], "technician");
    Ok(())
}
