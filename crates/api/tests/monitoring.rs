mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use nms_api::users::Role;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Satu perangkat up, dua interface, dan 10 menit sampel per 30 detik.
async fn seed(db: &PgPool) -> Result<(Uuid, Uuid), sqlx::Error> {
    let device: Uuid = sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, status)
         VALUES ('sw', '10.0.0.1', 'v2c', 'up') RETURNING id",
    )
    .fetch_one(db)
    .await?;
    sqlx::query(
        "INSERT INTO interfaces (device_id, if_index, if_name, speed_bps, oper_status, mac_address)
         VALUES ($1, 1, 'Gi0/1', 1000000, 1, '00:11:22:33:44:55'),
                ($1, 2, 'Gi0/2', 1000000, 1, NULL)",
    )
    .bind(device)
    .execute(db)
    .await?;
    // Batas menit dipakai supaya jumlah bucket pasti.
    sqlx::query(
        "INSERT INTO interface_metrics (interface_id, collected_at, rx_bps, tx_bps, rx_errors,
                                        tx_errors, rx_discards, tx_discards, oper_status)
         SELECT i.id, date_trunc('minute', now()) - make_interval(secs => 30 * n),
                100000 * i.if_index, 50000, 1000 - n, 0, 0, 0, CASE WHEN n <= 10 THEN 1 ELSE 2 END
         FROM interfaces i, generate_series(1, 20) n",
    )
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO device_metrics (device_id, collected_at, is_reachable, rtt_ms)
         SELECT $1, date_trunc('minute', now()) - make_interval(secs => 30 * n), n % 2 = 0, n
         FROM generate_series(1, 20) n",
    )
    .bind(device)
    .execute(db)
    .await?;
    let port = sqlx::query_scalar("SELECT id FROM interfaces WHERE if_index = 1")
        .fetch_one(db)
        .await?;
    Ok((device, port))
}

fn points(json: &Value) -> &[Value] {
    json["points"].as_array().map_or(&[], Vec::as_slice)
}

#[sqlx::test(migrations = "../../migrations")]
async fn summary_and_interfaces(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let empty = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.text);
    assert_eq!(empty.json["traffic"], json!({"rx_bps": 0, "tx_bps": 0}));

    let (device, port) = seed(&app.db).await?;
    let reply = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    let expected = json!({"total": 1, "up": 1, "down": 0, "unknown": 0, "disabled": 0});
    assert_eq!(reply.json["devices"], expected);
    assert_eq!(
        reply.json["traffic"],
        json!({"rx_bps": 300_000, "tx_bps": 100_000})
    );
    let top = &reply.json["top_interfaces"];
    assert_eq!(top[0]["if_name"], "Gi0/2");
    assert_eq!(top[0]["utilization_percent"], 20.0);

    let list = format!("/devices/{device}/interfaces");
    let reply = app
        .call("GET", &format!("{list}?limit=1"), &viewer, None)
        .await?;
    assert_eq!(reply.json["total"], 2);
    let first = &reply.json["items"][0];
    assert_eq!(first["mac_address"], "00:11:22:33:44:55");
    assert_eq!(first["latest"]["rx_bps"], 100_000);

    // Hanya operator ke atas yang boleh mengubah pemantauan.
    let path = format!("/interfaces/{port}");
    let off = Some(json!({"is_monitored": false}));
    let reply = app.call("PATCH", &path, &viewer, off.clone()).await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let operator = app.token("operator", Role::Operator).await?;
    let reply = app.call("PATCH", &path, &operator, off).await?;
    assert_eq!(reply.json["is_monitored"], false);
    let reply = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    assert_eq!(reply.json["traffic"]["rx_bps"], 200_000);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn time_series(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let (device, port) = seed(&app.db).await?;
    let path = format!("/interfaces/{port}/metrics");
    let reply = app.call("GET", &path, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json["bucket"], "1m");
    let series = points(&reply.json);
    assert_eq!(series.len(), 10);
    assert_eq!(series[0]["up_percent"], 0.0);
    assert_eq!(series[9]["up_percent"], 100.0);
    assert_eq!(series[9]["rx_bps"], 100_000);
    // Counter naik 1 per sampel, dua sampel per menit.
    assert_eq!(series[9]["errors"], 2);

    let reply = app
        .call("GET", &format!("{path}?bucket=1d"), &viewer, None)
        .await?;
    let total: i64 = points(&reply.json)
        .iter()
        .filter_map(|p| p["errors"].as_i64())
        .sum();
    assert_eq!(total, 19);

    let metrics = format!("/devices/{device}/metrics");
    let reply = app.call("GET", &metrics, &viewer, None).await?;
    assert_eq!(points(&reply.json)[0]["availability_percent"], 50.0);

    for (query, status) in [
        ("?from=2026-01-02T00:00:00Z&to=2026-01-01T00:00:00Z", 422),
        ("?from=2020-01-01T00:00:00Z&to=2026-01-01T00:00:00Z", 422),
        (
            "?from=2026-01-01T00:00:00Z&to=2026-03-01T00:00:00Z&bucket=1m",
            422,
        ),
        ("?from=2026-01-01T00:00:00Z&to=2026-03-01T00:00:00Z", 200),
        ("?from=kemarin", 400),
        ("?bucket=2m", 400),
    ] {
        let reply = app
            .call("GET", &format!("{path}{query}"), &viewer, None)
            .await?;
        assert_eq!(reply.status.as_u16(), status, "{query}: {}", reply.text);
    }
    let missing = format!("/interfaces/{}/metrics", Uuid::nil());
    let reply = app.call("GET", &missing, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn alert_workflow(db: PgPool) -> TestResult {
    let app = app(db)?;
    let operator = app.token("operator", Role::Operator).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let (device, port) = seed(&app.db).await?;
    sqlx::query(
        "INSERT INTO alerts (device_id, interface_id, rule_type, severity, message, dedup_key, triggered_at)
         VALUES ($1, NULL, 'device_down', 'critical', 'down', 'a', now()),
                ($1, $2, 'interface_down', 'warning', 'link', 'b', now() - interval '1 hour')",
    )
    .bind(device)
    .bind(port)
    .execute(&app.db)
    .await?;
    let list = app.call("GET", "/alerts", &viewer, None).await?;
    assert_eq!(list.json["total"], 2);
    assert_eq!(list.json["items"][1]["if_name"], "Gi0/1");
    let id = list.json["items"][0]["id"].as_str().ok_or("tanpa id")?;
    let (ack, resolve) = (
        format!("/alerts/{id}/acknowledge"),
        format!("/alerts/{id}/resolve"),
    );

    for path in [&ack, &resolve] {
        let reply = app.call("POST", path, &viewer, None).await?;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
    }
    let reply = app.call("POST", &ack, &operator, None).await?;
    assert_eq!(reply.json["status"], "acknowledged");
    assert_eq!(reply.json["acknowledged_by"], "operator");
    let reply = app.call("POST", &ack, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);

    for (query, total) in [
        ("?status=active", 2),
        ("?status=open", 1),
        ("?status=acknowledged&severity=critical", 1),
        ("?severity=info", 0),
        (&format!("?device_id={}", Uuid::nil()), 0),
    ] {
        let reply = app
            .call("GET", &format!("/alerts{query}"), &viewer, None)
            .await?;
        assert_eq!(reply.json["total"], total, "{query}");
    }
    let reply = app.call("POST", &resolve, &operator, None).await?;
    assert_eq!(reply.json["status"], "resolved");
    let reply = app.call("POST", &resolve, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let missing = format!("/alerts/{}/resolve", Uuid::nil());
    let reply = app.call("POST", &missing, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = app.call("GET", "/alerts?limit=201", &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn availability_report(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let (device, _) = seed(&app.db).await?;
    sqlx::query(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ('baru', '10.0.0.2', 'v2c')",
    )
    .execute(&app.db)
    .await?;
    sqlx::query(
        "INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key, triggered_at)
         VALUES ($1, 'device_down', 'critical', 'x', 'a', now() - interval '5 minutes'),
                ($1, 'interface_down', 'warning', 'x', 'b', now()),
                ($1, 'device_down', 'critical', 'x', 'c', now() - interval '3 days')",
    )
    .bind(device)
    .execute(&app.db)
    .await?;
    let day = |offset: i64| -> Result<String, time::error::Format> {
        (time::OffsetDateTime::now_utc() + time::Duration::days(offset))
            .format(&time::format_description::well_known::Rfc3339)
    };
    let path = format!("/reports/availability?from={}&to={}", day(-1)?, day(1)?);
    let reply = app.call("GET", &path, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let items = &reply.json["items"];
    assert_eq!(items[0]["device_name"], "sw");
    assert_eq!(items[0]["availability_percent"], 50.0);
    assert_eq!(items[0]["samples"], 20);
    assert_eq!(items[0]["outages"], 1);
    assert_eq!(items[1]["device_name"], "baru");
    assert_eq!(items[1]["availability_percent"], Value::Null);

    let backwards = format!("/reports/availability?from={}&to={}", day(1)?, day(-1)?);
    let reply = app.call("GET", &backwards, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = app.call("GET", &path, "", None).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    Ok(())
}
