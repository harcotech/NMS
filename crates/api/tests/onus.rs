mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use nms_api::users::Role;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn onus_are_counted_per_pon(db: PgPool) -> TestResult {
    let app = app(db.clone())?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let reply = app.call("GET", "/pons", &viewer, None).await?;
    assert_eq!((reply.status, reply.json), (StatusCode::OK, json!([])));

    sqlx::raw_sql(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, status, enabled)
         VALUES ('OLT A', '10.0.0.1', 'v2c', 'up', true), ('OLT B', '10.0.0.2', 'v2c', 'down', true),
                ('Mati', '10.0.0.3', 'v2c', 'up', false);
         INSERT INTO interfaces (device_id, if_index, if_name, oper_status)
         SELECT id, 5, 'EPON0/1', 1 FROM devices WHERE name = 'OLT A';
         INSERT INTO onus (device_id, pon, number, interface_id, is_online, was_online, changed_at,
                           seen_at)
         SELECT d.id, 'EPON0/1', n, i.id, n > 3, n > 3,
                CASE n WHEN 1 THEN timestamptz '2026-12-30 01:00Z'
                       WHEN 2 THEN timestamptz '2026-12-30 02:00Z' END, now()
         FROM devices d JOIN interfaces i ON i.device_id = d.id, generate_series(1, 8) n;
         INSERT INTO onus (device_id, pon, number, is_online, was_online, seen_at)
         SELECT id, 'PON 1', 1, true, true, now() FROM devices WHERE name <> 'OLT A'",
    )
    .execute(&db)
    .await?;
    let reply = app.call("GET", "/pons", &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let mut pons = reply.json;
    let (a, b) = (pons[0]["device_id"].take(), pons[1]["device_id"].take());
    assert!(pons[0]["interface_id"].take().is_string());
    let offline = json!([
        {"number": 2, "since": "2026-12-30T02:00:00Z"},
        {"number": 1, "since": "2026-12-30T01:00:00Z"},
        {"number": 3, "since": null},
    ]);
    assert_eq!(
        pons,
        json!([
            {"device_id": null, "device_name": "OLT A", "device_status": "up", "name": "EPON0/1",
             "interface_id": null, "oper_status": 1, "total": 8, "online": 5, "offline": offline},
            {"device_id": null, "device_name": "OLT B", "device_status": "down", "name": "PON 1",
             "interface_id": null, "oper_status": null, "total": 1, "online": 1, "offline": []},
        ])
    );
    for (device, name) in [(a, "OLT A"), (b, "OLT B")] {
        let path = format!("/pons?device_id={}", device.as_str().unwrap_or_default());
        let reply = app.call("GET", &path, &viewer, None).await?;
        assert_eq!(reply.json.as_array().map(Vec::len), Some(1), "{name}");
        assert_eq!(reply.json[0]["device_name"], name);
    }
    let reply = app.call("GET", "/pons?device_id=x", &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    let reply = app.call("GET", "/pons", "", None).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    Ok(())
}
