mod common;

use axum::http::StatusCode;
use common::{Reply, TestResult, app};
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
async fn replaced_interfaces_are_hidden_unless_linked(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let (device, _) = seed(&app.db).await?;
    // <a>: 10 dan 11 digantikan 12. <b>: semuanya hilang, tersisa yang terbaru. Port lepas tanpa pengganti tampil.
    sqlx::query(
        "INSERT INTO interfaces (device_id, if_index, if_name, if_descr, oper_status, last_seen_at)
         SELECT $1, i, name, descr, oper, now() - age * interval '1 minute'
         FROM (VALUES (10, '<a>', 'x', 6, 9), (11, NULL, '<A>', 6, 5), (12, '<a>', 'x', 1, 0),
                      (20, '<b>', 'x', 6, 9), (21, '<b>', 'x', 6, 5), (30, 'sfp1', 'x', 6, 5),
                      (40, NULL, NULL, 6, 5), (41, NULL, NULL, 1, 0))
              t (i, name, descr, oper, age)",
    )
    .bind(device)
    .execute(&app.db)
    .await?;
    // <l2tp-x-1> dikenali worker sebagai pengganti <l2tp-x>; <c-1> bukan pengganti <c>.
    sqlx::query(
        "INSERT INTO interfaces (device_id, if_index, if_name, oper_status, session_name)
         VALUES ($1, 50, '<l2tp-x>', 6, NULL), ($1, 51, '<l2tp-x-1>', 1, '<l2tp-x>'),
                ($1, 60, '<c>', 6, NULL), ($1, 61, '<c-1>', 1, NULL)",
    )
    .bind(device)
    .execute(&app.db)
    .await?;
    let path = format!("/devices/{device}/interfaces");
    let list = async |query: &str| -> common::AnyResult<(Vec<i64>, Value, Value)> {
        let reply = app
            .call("GET", &format!("{path}{query}"), &viewer, None)
            .await?;
        let items = reply.json["items"].as_array().ok_or("tanpa items")?;
        Ok((
            items
                .iter()
                .filter_map(|i| i["if_index"].as_i64())
                .collect(),
            reply.json["total"].clone(),
            reply.json["hidden"].clone(),
        ))
    };
    let shown = vec![1, 2, 12, 21, 30, 40, 41, 51, 60, 61];
    assert_eq!(list("").await?, (shown, json!(10), json!(4)));
    assert_eq!(list("?limit=2&offset=2").await?.0, [12, 21]);
    let all = list("?include_inactive=true").await?;
    assert_eq!((all.0.len(), all.1, all.2), (14, json!(14), json!(0)));

    // Dipakai jalur: selalu tampil.
    sqlx::query(
        "WITH far AS (
             INSERT INTO devices (name, hostname_or_ip, snmp_version)
             VALUES ('jauh', '10.0.0.2', 'v2c') RETURNING id
         ), port AS (
             INSERT INTO interfaces (device_id, if_index) SELECT id, 1 FROM far RETURNING id, device_id
         )
         INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id)
         SELECT 'jalur', i.device_id, i.id, port.device_id, port.id FROM interfaces i, port
         WHERE i.device_id = $1 AND i.if_index = 10",
    )
    .bind(device)
    .execute(&app.db)
    .await?;
    assert_eq!(
        list("").await?.0,
        [1, 2, 10, 12, 21, 30, 40, 41, 51, 60, 61]
    );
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

#[sqlx::test(migrations = "../../migrations")]
async fn optics_snapshot_and_trend(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let (device, port) = seed(&app.db).await?;
    let path = format!("/interfaces/{port}/optics");
    let reply = app.call("GET", &path, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert!(reply.json["snapshot"].is_null() && points(&reply.json).is_empty());

    sqlx::raw_sql(
        "INSERT INTO interface_optics (interface_id, sfp_vendor, rx_power_dbm, tx_power_dbm,
                                       temperature_c, rx_warn_low_dbm, rx_crit_low_dbm,
                                       is_supported)
         SELECT id, 'ACME', -21.5, -2.25, 41.5, -20, -25, true FROM interfaces WHERE if_index = 1;
         INSERT INTO interface_optics_metrics (interface_id, collected_at, rx_power_dbm)
         SELECT id, date_trunc('minute', now()) - make_interval(secs => 30 * n), -20 - n % 2
         FROM interfaces, generate_series(1, 4) n WHERE if_index = 1",
    )
    .execute(&app.db)
    .await?;
    let reply = app.call("GET", &path, &viewer, None).await?;
    let snapshot = &reply.json["snapshot"];
    assert_eq!(snapshot["status"], "warning");
    assert_eq!(snapshot["rx_power_dbm"], -21.5);
    assert_eq!(snapshot["temperature_c"], 41.5);
    assert!(snapshot["voltage_v"].is_null());
    let trend = points(&reply.json);
    assert_eq!(trend.len(), 2);
    assert_eq!(trend[0]["rx_power_dbm"], -20.5);
    assert_eq!(trend[0]["rx_power_dbm_min"], -21.0);

    let list = format!("/devices/{device}/interfaces");
    let reply = app.call("GET", &list, &viewer, None).await?;
    let optics = &reply.json["items"][0]["optics"];
    assert_eq!(optics["optical_status"], "warning");
    assert_eq!(optics["rx_power_dbm"], -21.5);
    assert_eq!(optics["temperature_c"], 41.5);
    assert!(reply.json["items"][1]["optics"]["optical_status"].is_null());

    let missing = format!("/interfaces/{}/optics", Uuid::nil());
    let reply = app.call("GET", &missing, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(
        app.call("GET", &path, "", None).await?.status,
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn optical_limits_are_suggested_from_the_normal_level(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let (_, port) = seed(&app.db).await?;
    // Port 1: normal -6, lalu melemah dua jam terakhir dan sempat gelap. Nilai lama sudah tidak berlaku.
    // Port 2: baru dibaca sebelas kali.
    sqlx::raw_sql(
        "UPDATE interfaces SET speed_bps = 10000000000;
         INSERT INTO interface_optics (interface_id, rx_power_dbm, wavelength_nm, is_supported,
                                       rx_warn_low_dbm)
         SELECT id, -9.5, 1310, true, CASE if_index WHEN 2 THEN -20 END FROM interfaces;
         INSERT INTO interface_optics_metrics (interface_id, collected_at, rx_power_dbm)
         SELECT id, now() - n * interval '5 minutes',
                CASE WHEN n <= 24 THEN -9.5 WHEN n <= 200 THEN -40 WHEN n <= 300 THEN -6.04 END
         FROM interfaces, generate_series(1, 400) n WHERE if_index = 1;
         INSERT INTO interface_optics_metrics (interface_id, collected_at, rx_power_dbm)
         SELECT id, now() - interval '8 days' - n * interval '5 minutes', -1
         FROM interfaces, generate_series(1, 1000) n WHERE if_index = 1;
         INSERT INTO interface_optics_metrics (interface_id, collected_at, rx_power_dbm)
         SELECT id, now() - n * interval '5 minutes', -5
         FROM interfaces, generate_series(1, 11) n WHERE if_index = 2",
    )
    .execute(&app.db)
    .await?;
    let reply = app.call("GET", "/optics/normals", &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = app.call("GET", "/optics/normals", &operator, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let first = &reply.json[0];
    assert_eq!(first["interface_id"], json!(port));
    assert_eq!(first["readings"], 124);
    assert_eq!(first["normal_dbm"], -6.0);
    assert_eq!(first["rx_power_dbm"], -9.5);
    assert_eq!(first["has_limits"], false);
    assert_eq!(
        first["suggestion"],
        json!({"rx_warn_low_dbm": -9.0, "rx_crit_low_dbm": -12.0})
    );
    assert!(first["unsuggested"].is_null());
    let second = &reply.json[1];
    assert_eq!(second["unsuggested"], "few_readings");
    assert_eq!(second["has_limits"], true);
    assert!(second["suggestion"].is_null());

    // Usulannya langsung diterima sebagai batas.
    let path = format!("/interfaces/{port}/optics");
    let limits = Some(first["suggestion"].clone());
    let reply = app.call("PATCH", &path, &operator, limits).await?;
    assert_eq!(reply.json["status"], "warning", "{}", reply.text);
    let one = format!("/optics/normals?interface_id={port}");
    let reply = app.call("GET", &one, &operator, None).await?;
    assert_eq!(reply.json.as_array().map(Vec::len), Some(1));
    assert_eq!(reply.json[0]["has_limits"], true);

    // Yang tidak dipantau tidak bisa dinilai, dan SFP yang dicabut tidak punya nilai normal.
    sqlx::raw_sql(
        "UPDATE interfaces SET is_monitored = false WHERE if_index = 1;
         UPDATE interface_optics SET is_supported = false",
    )
    .execute(&app.db)
    .await?;
    let reply = app.call("GET", "/optics/normals", &operator, None).await?;
    assert_eq!(reply.json, json!([]));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn optical_limits_and_port_list(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let (_, port) = seed(&app.db).await?;
    let path = format!("/interfaces/{port}/optics");
    let limits = json!({"rx_warn_low_dbm": -20, "rx_crit_low_dbm": -25.5});
    let set = |token, body| app.call("PATCH", &path, token, Some(body));
    assert_eq!(
        set(&viewer, limits.clone()).await?.status,
        StatusCode::FORBIDDEN
    );
    // Belum ada SFP yang bisa diberi batas.
    assert_eq!(
        set(&operator, limits.clone()).await?.status,
        StatusCode::CONFLICT
    );
    let missing = format!("/interfaces/{}/optics", Uuid::nil());
    let reply = app
        .call("PATCH", &missing, &operator, Some(limits.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    sqlx::raw_sql(
        "INSERT INTO interface_optics (interface_id, rx_power_dbm, is_supported)
         SELECT id, -21.5 - if_index, true FROM interfaces",
    )
    .execute(&app.db)
    .await?;
    let reply = set(&operator, limits).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json["status"], "warning");
    assert_eq!(reply.json["rx_crit_low_dbm"], -25.5);

    // Batas kritis harus lebih rendah, juga terhadap nilai yang sudah tersimpan.
    for (field, value) in [
        ("rx_warn_low_dbm", json!(-61)),
        ("rx_crit_low_dbm", json!(11)),
        ("rx_crit_low_dbm", json!(-19)),
    ] {
        let reply = set(&operator, json!({ field: value })).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            reply.json["error"]["fields"][field].is_string(),
            "{}",
            reply.text
        );
    }

    let list = |query: &'static str| {
        let (app, viewer) = (&app, &viewer);
        async move {
            app.call("GET", &format!("/optics{query}"), viewer, None)
                .await
        }
    };
    let reply = list("").await?;
    assert_eq!(reply.json["total"], 2, "{}", reply.text);
    assert_eq!(reply.json["items"][0]["interface_id"], json!(port));
    assert_eq!(reply.json["items"][0]["device_name"], "sw");
    assert_eq!(reply.json["items"][1]["snapshot"]["status"], "unknown");
    for (query, total) in [
        ("?status=warning", 1),
        ("?status=critical", 0),
        ("?search=GI0/2", 1),
        ("?pop_id=00000000-0000-0000-0000-000000000000", 0),
    ] {
        assert_eq!(list(query).await?.json["total"], total, "{query}");
    }

    // Yang tidak dipantau tidak dibaca lagi, jadi nilainya berhenti di pembacaan terakhir.
    for (off, on, total) in [
        (
            "UPDATE interfaces SET is_monitored = false WHERE if_index = 1",
            "UPDATE interfaces SET is_monitored = true",
            1,
        ),
        (
            "UPDATE devices SET enabled = false",
            "UPDATE devices SET enabled = true",
            0,
        ),
    ] {
        sqlx::raw_sql(off).execute(&app.db).await?;
        assert_eq!(list("").await?.json["total"], total, "{off}");
        sqlx::raw_sql(on).execute(&app.db).await?;
    }

    // Port tanpa sambungan disembunyikan dan dihitung, kecuali diminta atau dipakai sebuah jalur.
    sqlx::raw_sql("UPDATE interfaces SET oper_status = 2 WHERE if_index = 1")
        .execute(&app.db)
        .await?;
    let counts = |reply: &Value| json!([reply["total"], reply["hidden"]]);
    let reply = list("").await?;
    assert_eq!(counts(&reply.json), json!([1, 1]), "{}", reply.text);
    assert_eq!(reply.json["items"][0]["if_index"], 2);
    assert_eq!(
        counts(&list("?status=warning").await?.json),
        json!([0, 1]),
        "saringan lain tetap berlaku"
    );
    let reply = list("?include_inactive=true").await?;
    assert_eq!(counts(&reply.json), json!([2, 0]));
    assert_eq!(reply.json["items"][0]["is_active"], false);
    sqlx::raw_sql(
        "INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id)
         SELECT 'jalur', a.device_id, a.id, b.device_id, b.id FROM interfaces a, interfaces b
         WHERE a.if_index = 1 AND b.if_index = 2",
    )
    .execute(&app.db)
    .await?;
    let reply = list("").await?;
    assert_eq!(counts(&reply.json), json!([2, 0]), "{}", reply.text);
    assert_eq!(reply.json["items"][0]["is_active"], true);
    assert_eq!(reply.json["items"][0]["oper_status"], 2);

    // `null` mematikan pemeriksaan; yang tidak dikirim tetap.
    let reply = set(&operator, json!({"rx_warn_low_dbm": null})).await?;
    assert!(reply.json["rx_warn_low_dbm"].is_null());
    assert_eq!(reply.json["rx_crit_low_dbm"], -25.5);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn summary_covers_pops_links_and_nms_itself(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let reply = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    // Worker yang belum pernah berjalan terlihat sebagai masalah.
    let expected = json!([{"component": "worker", "status": "down", "last_heartbeat_at": null}]);
    assert_eq!(reply.json["system"], expected);
    assert_eq!(reply.json["pops"], json!({"total": 0, "items": []}));
    assert_eq!(reply.json["timezone"], "Asia/Jakarta");

    sqlx::raw_sql(
        "INSERT INTO pops (name) VALUES ('Aman'), ('Kosong'), ('Mahadir'), ('Mati'), ('Pamah');
         INSERT INTO devices (name, hostname_or_ip, snmp_version, status, pop_id)
         SELECT p.name, p.name, 'v2c', CASE p.name WHEN 'Mati' THEN 'down' ELSE 'up' END, p.id
         FROM pops p WHERE p.name <> 'Kosong';
         INSERT INTO interfaces (device_id, if_index) SELECT id, 1 FROM devices;
         INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id,
                                    status, down_since)
         SELECT 'jalur', a.device_id, a.id, b.device_id, b.id, 'down', now()
         FROM interfaces a JOIN devices da ON da.id = a.device_id AND da.name = 'Pamah',
              interfaces b JOIN devices db ON db.id = b.device_id AND db.name = 'Mahadir';
         INSERT INTO alerts (device_id, rule_type, severity, message, dedup_key)
         SELECT id, 'optical_power', 'warning', 'redaman', 'o' FROM devices LIMIT 1;
         INSERT INTO system_heartbeats (component, status, last_heartbeat_at)
         VALUES ('worker', 'ok', now()), ('trap_receiver', 'ok', now() - interval '2 minutes'),
                ('lama', 'ok', now() - interval '8 days')",
    )
    .execute(&app.db)
    .await?;
    let reply = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    let pops: Vec<(&str, &str)> = reply.json["pops"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["name"].as_str()?, p["status"].as_str()?)))
        .collect();
    let expected = [
        ("Mati", "down"),
        ("Mahadir", "degraded"),
        ("Pamah", "degraded"),
        ("Kosong", "unknown"),
        ("Aman", "up"),
    ];
    assert_eq!(pops, expected);
    assert_eq!(reply.json["links"]["down"], 1);
    assert_eq!(
        reply.json["optical_warnings"],
        json!({"critical": 0, "warning": 1})
    );
    let system = &reply.json["system"];
    assert_eq!(system.as_array().map(Vec::len), Some(2));
    assert_eq!(
        (&system[0]["status"], &system[1]["status"]),
        (&json!("down"), &json!("ok"))
    );
    assert!(system[1].get("free_bytes").is_none());

    // Backup dinilai per hari, bukan per menit. Sisa disk yang sudah lama dibaca tidak ditampilkan.
    sqlx::raw_sql(
        r#"DELETE FROM system_heartbeats;
           INSERT INTO system_heartbeats (component, status, last_heartbeat_at, details_json)
           VALUES ('backup', 'ok', now() - interval '25 hours', '{}'),
                  ('disk', 'degraded', now(), '{"free_bytes": 9, "total_bytes": 40}'),
                  ('syslog_collector', 'degraded', now(), '{"full": true}')"#,
    )
    .execute(&app.db)
    .await?;
    let system = |reply: &Reply, part: &str| {
        let mut items = reply.json["system"].as_array().into_iter().flatten();
        items.find(|c| c["component"] == part).cloned()
    };
    let reply = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    let status = |part| system(&reply, part).map(|c| c["status"].clone());
    assert_eq!(status("backup"), Some(json!("ok")));
    assert_eq!(status("disk"), Some(json!("degraded")));
    let disk = system(&reply, "disk").unwrap_or_default();
    assert_eq!(
        (&disk["free_bytes"], &disk["total_bytes"]),
        (&json!(9), &json!(40))
    );
    let syslog = system(&reply, "syslog_collector").unwrap_or_default();
    assert_eq!(syslog["logs_full"], true);
    sqlx::raw_sql(
        "UPDATE system_heartbeats SET last_heartbeat_at = now() - interval '2 minutes'
         WHERE component = 'disk';
         UPDATE system_heartbeats SET status = 'down', last_heartbeat_at = 'epoch'
         WHERE component = 'backup'",
    )
    .execute(&app.db)
    .await?;
    let reply = app.call("GET", "/dashboard/summary", &viewer, None).await?;
    assert_eq!(system(&reply, "disk"), None);
    let backup = json!({"component": "backup", "status": "down", "last_heartbeat_at": null});
    assert_eq!(system(&reply, "backup"), Some(backup));
    Ok(())
}

/// Alert tentang server NMS sendiri tidak punya perangkat maupun layanan.
#[sqlx::test(migrations = "../../migrations")]
async fn alerts_about_the_server_itself(db: PgPool) -> TestResult {
    let app = app(db)?;
    let operator = app.token("operator", Role::Operator).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO alerts (rule_type, severity, message, dedup_key)
         VALUES ('disk_space', 'critical', 'penuh', 'system:disk_space') RETURNING id",
    )
    .fetch_one(&app.db)
    .await?;
    let list = app.call("GET", "/alerts", &operator, None).await?;
    assert_eq!(list.json["items"][0]["message"], "penuh");
    assert!(list.json["items"][0]["device_id"].is_null());
    let path = format!("/alerts/{id}/resolve");
    let reply = app.call("POST", &path, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    // Alert lain tetap wajib menyebut sumbernya.
    let orphan = sqlx::query(
        "INSERT INTO alerts (rule_type, severity, message, dedup_key)
         VALUES ('device_down', 'critical', 'x', 'x')",
    );
    assert!(orphan.execute(&app.db).await.is_err());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn total_traffic_is_averaged_per_bucket(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    // Dua catatan per 5 menit, dan satu di luar rentang.
    sqlx::raw_sql(
        "INSERT INTO traffic_totals (collected_at, rx_bps, tx_bps)
         SELECT date_bin('5 minutes', now(), 'epoch') - make_interval(mins => m), rx, 10
         FROM (VALUES (4, 100), (3, 300), (9, 500), (90, 900)) v (m, rx)",
    )
    .execute(&app.db)
    .await?;
    let path = "/dashboard/traffic?bucket=5m";
    let reply = app.call("GET", path, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let found: Vec<_> = points(&reply.json)
        .iter()
        .map(|p| (p["rx_bps"].as_i64(), p["rx_bps_max"].as_i64()))
        .collect();
    assert_eq!(
        found,
        [(Some(500), Some(500)), (Some(200), Some(300))],
        "{}",
        reply.text
    );
    let reply = app
        .call("GET", "/dashboard/traffic?bucket=2m", &viewer, None)
        .await?;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn device_health_and_its_limits(db: PgPool) -> TestResult {
    let app = app(db.clone())?;
    let (device, _) = seed(&db).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let path = format!("/devices/{device}");
    let limits = format!("{path}/health");

    // Belum pernah dibaca: kosong, dengan batas umum.
    let reply = app.call("GET", &path, &viewer, None).await?;
    let nothing = |reported: bool| {
        json!({"reports_load": reported, "reports_temperature": reported,
               "cpu_percent": null, "memory_percent": null, "temperature_c": null,
               "cpu_limit": 90.0, "memory_limit": 90.0, "temperature_limit": 80.0})
    };
    assert_eq!(reply.json["health"], nothing(false));

    sqlx::query(
        "UPDATE devices SET status = 'up', last_seen_at = now(), health_at = now(),
                cpu_percent = 12.5, memory_percent = 40, temperature_c = 51",
    )
    .execute(&db)
    .await?;
    sqlx::query("UPDATE device_metrics SET cpu_percent = 10 + 20 * (rtt_ms::int % 2)")
        .execute(&db)
        .await?;
    let board = app.call("GET", "/dashboard/devices", &viewer, None).await?;
    let list = app.call("GET", "/devices", &viewer, None).await?;
    for health in [&board.json[0]["health"], &list.json["items"][0]["health"]] {
        assert_eq!(health["cpu_percent"], 12.5);
        assert_eq!(health["memory_percent"], 40.0);
        assert_eq!(health["temperature_c"], 51.0);
    }
    let reply = app
        .call("GET", &format!("{path}/metrics"), &viewer, None)
        .await?;
    let point = &points(&reply.json)[0];
    assert_eq!(point["cpu_percent"], 20.0);
    assert_eq!(point["cpu_percent_max"], 30.0);
    assert_eq!(point["temperature_c"], Value::Null);

    // Berhenti melaporkan, lalu mati: nilai lamanya tidak ditampilkan.
    for change in [
        "UPDATE devices SET health_at = now() - interval '16 minutes'",
        "UPDATE devices SET health_at = now(), status = 'down'",
    ] {
        sqlx::query(change).execute(&db).await?;
        let reply = app.call("GET", &path, &viewer, None).await?;
        assert_eq!(reply.json["health"], nothing(true), "{change}");
    }

    let change = json!({"cpu_limit": 70, "temperature_limit": null});
    let reply = app
        .call("PATCH", &limits, &viewer, Some(change.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = app.call("PATCH", &limits, &operator, Some(change)).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let health = &reply.json["health"];
    assert_eq!(health["cpu_limit"], 70.0);
    assert_eq!(health["memory_limit"], 90.0);
    assert_eq!(health["temperature_limit"], Value::Null);
    // Dinyalakan lagi, dan yang tidak dikirim tidak berubah.
    let back = json!({"temperature_limit": 65.5});
    let reply = app.call("PATCH", &limits, &operator, Some(back)).await?;
    assert_eq!(reply.json["health"]["temperature_limit"], 65.5);
    assert_eq!(reply.json["health"]["cpu_limit"], 70.0);
    let stored: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT rule_type, severity, enabled FROM alert_rules
         WHERE device_id IS NOT NULL ORDER BY rule_type",
    )
    .fetch_all(&db)
    .await?;
    let rule = |name: &str| (name.to_owned(), "critical".to_owned(), true);
    assert_eq!(stored, [rule("high_cpu"), rule("high_temperature")]);

    for (body, field) in [
        (json!({"cpu_limit": 0}), "cpu_limit"),
        (json!({"memory_limit": 101}), "memory_limit"),
        (json!({"temperature_limit": 10}), "temperature_limit"),
    ] {
        let reply = app.call("PATCH", &limits, &operator, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(reply.text.contains(field), "{}", reply.text);
    }
    let missing = format!("/devices/{}/health", Uuid::nil());
    let reply = app
        .call("PATCH", &missing, &operator, Some(json!({})))
        .await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    Ok(())
}
