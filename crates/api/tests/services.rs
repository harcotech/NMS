//! Pengelolaan layanan yang dipantau, riwayatnya, dan alert-nya.

mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use nms_api::users::Role;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

fn website(name: &str) -> Value {
    json!({"name": name, "kind": "http", "target": "https://contoh.id/masuk"})
}

#[sqlx::test(migrations = "../../migrations")]
async fn services_are_managed_by_admins(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let reply = app
        .call("POST", "/services", &admin, Some(website("Web Harga")))
        .await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    let web = &reply.json;
    assert_eq!(web["interval_sec"], 60);
    assert_eq!(
        (&web["timeout_sec"], &web["retries"]),
        (&json!(10), &json!(1))
    );
    assert_eq!(
        (&web["enabled"], &web["status"]),
        (&json!(true), &json!("unknown"))
    );
    assert_eq!(
        (&web["uptime_24h"], &web["recent"]),
        (&Value::Null, &json!([]))
    );
    let path = format!("/services/{}", web["id"].as_str().unwrap_or_default());

    let reply = app
        .call("POST", "/services", &admin, Some(website("web harga")))
        .await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    for (change, field) in [
        (json!({"name": ""}), "name"),
        (json!({"target": "contoh.id"}), "target"),
        (json!({"target": "http://127.0.0.1:8080"}), "target"),
        (json!({"target": "http://169.254.169.254/"}), "target"),
        (json!({"target": "https://a:b@contoh.id"}), "target"),
        (json!({"port": 443}), "port"),
        (json!({"interval_sec": 5}), "interval_sec"),
        (
            json!({"interval_sec": 20, "timeout_sec": 30}),
            "timeout_sec",
        ),
        (json!({"retries": 9}), "retries"),
        (json!({"expected_status": 99}), "expected_status"),
        (json!({"keyword": ""}), "keyword"),
    ] {
        let mut body = website("Lain");
        for (key, value) in change.as_object().ok_or("bukan objek")? {
            body[key] = value.clone();
        }
        for (method, path, body) in [
            ("POST", "/services", body),
            ("PATCH", path.as_str(), change.clone()),
        ] {
            let reply = app.call(method, path, &admin, Some(body)).await?;
            assert_eq!(
                reply.status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{method} {change}"
            );
            assert!(reply.json["error"]["fields"][field].is_string(), "{change}");
        }
    }
    for (body, field) in [
        (json!({"kind": "tcp", "target": "10.0.0.1"}), "port"),
        (
            json!({"kind": "tcp", "target": "10.0.0.1:22", "port": 22}),
            "target",
        ),
        (
            json!({"kind": "ping", "target": "https://contoh.id"}),
            "target",
        ),
        (
            json!({"kind": "ping", "target": "10.0.0.1", "keyword": "x"}),
            "keyword",
        ),
        (
            json!({"kind": "ping", "target": "10.0.0.1", "ignore_tls": true}),
            "ignore_tls",
        ),
    ] {
        let mut body = body;
        body["name"] = "Lain".into();
        let reply = app.call("POST", "/services", &admin, Some(body)).await?;
        assert!(
            reply.json["error"]["fields"][field].is_string(),
            "{}",
            reply.text
        );
    }
    for body in [
        json!({"name": "SSH Router", "kind": "tcp", "target": "10.0.0.1", "port": 22}),
        json!({"name": "Ping Router", "kind": "ping", "target": "router-1"}),
    ] {
        let reply = app.call("POST", "/services", &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    }

    let patch = json!({"keyword": "Masuk", "expected_status": 200, "enabled": false});
    let reply = app.call("PATCH", &path, &admin, Some(patch)).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json["name"], "Web Harga");
    assert_eq!(reply.json["keyword"], "Masuk");
    let patch = json!({"keyword": null});
    let reply = app.call("PATCH", &path, &admin, Some(patch)).await?;
    assert_eq!(reply.json["keyword"], Value::Null);
    assert_eq!(reply.json["expected_status"], 200);
    let reply = app
        .call("GET", "/services?search=ROUTER", &admin, None)
        .await?;
    assert_eq!(reply.json["total"], 2);
    // Yang dijeda paling akhir.
    let reply = app.call("GET", "/services", &admin, None).await?;
    assert_eq!(reply.json["items"][2]["name"], "Web Harga");
    let reply = app.call("GET", "/dashboard/summary", &admin, None).await?;
    let expected = json!({"total": 3, "up": 0, "down": 0, "unknown": 2, "disabled": 1});
    assert_eq!(reply.json["services"], expected);

    let checks = format!("{path}/checks");
    for role in [Role::Operator, Role::Viewer, Role::Technician] {
        let token = app.token(&format!("{role:?}").to_lowercase(), role).await?;
        let read = if role == Role::Technician {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::OK
        };
        for path in ["/services", &path, &checks] {
            let reply = app.call("GET", path, &token, None).await?;
            assert_eq!(reply.status, read, "{role:?} {path}");
        }
        for (method, path) in [
            ("POST", "/services"),
            ("PATCH", path.as_str()),
            ("DELETE", path.as_str()),
        ] {
            let body = Some(website("Baru"));
            let body = if method == "PATCH" {
                Some(json!({}))
            } else {
                body
            };
            let reply = app.call(method, path, &token, body).await?;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{role:?} {method}");
        }
    }
    let reply = app.call("GET", "/services", "", None).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    let reply = app.call("DELETE", &path, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    for method in ["GET", "DELETE"] {
        let reply = app.call(method, &path, &admin, None).await?;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn history_uptime_and_alerts_belong_to_one_service(db: PgPool) -> TestResult {
    let app = app(db)?;
    let operator = app.token("operator", Role::Operator).await?;
    sqlx::raw_sql(
        "INSERT INTO services (name, kind, target, status, status_since) VALUES
             ('Web', 'http', 'https://contoh.id', 'down', now()),
             ('Router', 'ping', '10.0.0.1', 'up', now());
         INSERT INTO service_checks (service_id, checked_at, ok, latency_ms, error)
         SELECT id, now() - n * interval '1 minute', n > 1, CASE WHEN n > 1 THEN n END,
                CASE WHEN n <= 1 THEN 'HTTP 502' END
         FROM services, generate_series(0, 59) n WHERE name = 'Web';
         INSERT INTO service_hours (service_id, hour, checks, failures)
         SELECT id, date_trunc('hour', now(), 'UTC') - age, 100, failures
         FROM services, (VALUES (interval '1 hour', 10), (interval '3 days', 30),
                                (interval '20 days', 20), (interval '40 days', 100))
              AS h (age, failures) WHERE name = 'Web';
         INSERT INTO alerts (service_id, rule_type, severity, message, dedup_key)
         SELECT id, 'service_down', 'critical', 'Layanan Web down: HTTP 502', 'uji'
         FROM services WHERE name = 'Web'",
    )
    .execute(&app.db)
    .await?;

    let reply = app.call("GET", "/services", &operator, None).await?;
    let web = &reply.json["items"][0];
    assert_eq!(web["name"], "Web");
    assert_eq!(web["uptime_24h"], 90.0);
    assert_eq!(web["uptime_7d"], 80.0);
    assert_eq!(web["uptime_30d"], 80.0);
    let recent = web["recent"].as_array().ok_or("tanpa riwayat")?;
    assert_eq!(recent.len(), 50);
    assert_eq!(
        (&recent[0]["ok"], &recent[49]["ok"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(reply.json["items"][1]["uptime_30d"], Value::Null);

    let id = web["id"].as_str().ok_or("tanpa id")?;
    let path = format!("/services/{id}/checks?bucket=1h");
    let reply = app.call("GET", &path, &operator, None).await?;
    let points = reply.json["points"].as_array().ok_or("tanpa titik")?;
    let failures: i64 = points.iter().filter_map(|p| p["failures"].as_i64()).sum();
    assert_eq!(failures, 2, "{}", reply.text);
    let missing = format!("/services/{}/checks", Uuid::new_v4());
    let reply = app.call("GET", &missing, &operator, None).await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    let path = format!("/alerts?service_id={id}");
    let reply = app.call("GET", &path, &operator, None).await?;
    assert_eq!(reply.json["total"], 1);
    let alert = &reply.json["items"][0];
    assert_eq!(
        (&alert["service_name"], &alert["device_id"]),
        (&json!("Web"), &Value::Null)
    );
    let other = format!("/alerts?service_id={}", Uuid::new_v4());
    let reply = app.call("GET", &other, &operator, None).await?;
    assert_eq!(reply.json["total"], 0);
    let path = format!("/alerts/{}", alert["id"].as_str().unwrap_or_default());
    for (action, status) in [
        ("acknowledge", StatusCode::OK),
        ("acknowledge", StatusCode::CONFLICT),
        ("resolve", StatusCode::OK),
    ] {
        let path = format!("{path}/{action}");
        let reply = app.call("POST", &path, &operator, None).await?;
        assert_eq!(reply.status, status, "{action}: {}", reply.text);
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_dashboard_gets_every_service_in_one_reply(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let router = mikrotik(&app.db, "Router inti", "10.0.0.1").await?;
    sqlx::query("UPDATE devices SET poll_interval_sec = 300 WHERE id = $1")
        .bind(router)
        .execute(&app.db)
        .await?;
    sqlx::query(
        "INSERT INTO services (name, kind, target, device_id, status)
         VALUES ('DNS', 'netwatch', 'dns', $1, 'unknown')",
    )
    .bind(router)
    .execute(&app.db)
    .await?;
    sqlx::raw_sql(
        "INSERT INTO services (name, kind, target, status, enabled, last_error) VALUES
             ('Aman', 'ping', '10.0.0.2', 'up', true, NULL),
             ('Web', 'http', 'https://contoh.id', 'down', true, 'HTTP 502'),
             ('Dijeda', 'ping', '10.0.0.3', 'unknown', false, NULL);
         INSERT INTO service_checks (service_id, checked_at, ok, latency_ms)
         SELECT id, date_trunc('hour', now(), 'UTC') - interval '2 hours' + n * interval '20 seconds',
                n % 3 > 0, CASE WHEN n % 3 > 0 THEN 10 * (n % 3) END
         FROM services, generate_series(0, 5) n WHERE name IN ('Web', 'Dijeda');
         INSERT INTO service_checks (service_id, checked_at, ok, latency_ms)
         SELECT id, now() - interval '2 days', true, 1 FROM services WHERE name = 'Web'",
    )
    .execute(&app.db)
    .await?;

    let from = (OffsetDateTime::now_utc() - time::Duration::hours(6)).format(&Rfc3339)?;
    let path = format!("/dashboard/services?bucket=1m&from={from}");
    let reply = app.call("GET", &path, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    // Yang dijeda tidak ikut, dan yang down lebih dulu.
    assert_eq!(reply.json["total"], 3);
    let services = reply.json["services"].as_array().ok_or("tanpa layanan")?;
    let names: Vec<_> = services.iter().map(|s| s["name"].as_str()).collect();
    assert_eq!(names, [Some("Web"), Some("DNS"), Some("Aman")]);
    assert_eq!(services[0]["last_error"], "HTTP 502");
    // Router dibaca tiap 5 menit, jadi jarak hasil Netwatch-nya juga 5 menit.
    assert_eq!(services[1]["interval_sec"], 300);
    let timed: Vec<_> = services.iter().map(|s| s["timed"].as_bool()).collect();
    assert_eq!(timed, [Some(true), Some(false), Some(true)]);
    let points = services[0]["points"].as_array().ok_or("tanpa titik")?;
    assert_eq!(points.len(), 2, "{}", reply.text);
    for point in points {
        assert_eq!(
            (&point["checks"], &point["failures"], &point["latency_ms"]),
            (&json!(3), &json!(1), &json!(15.0))
        );
    }
    assert_eq!(services[2]["points"], json!([]));

    let path = "/dashboard/services?bucket=1m&from=2026-01-01T00:00:00Z&to=2026-02-01T00:00:00Z";
    let reply = app.call("GET", path, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    Ok(())
}

/// Router dengan tiga Netwatch, seperti yang disimpan worker.
async fn mikrotik(db: &PgPool, name: &str, host: &str) -> Result<Uuid, Box<dyn std::error::Error>> {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, sys_object_id)
         VALUES ($1, $2, 'v2c', '1.3.6.1.4.1.14988.1') RETURNING id",
    )
    .bind(name)
    .bind(host)
    .fetch_one(db)
    .await?;
    sqlx::query(
        "INSERT INTO netwatch_probes (device_id, key, kind, host, status, copies)
         VALUES ($1, 'Google DNS', 'icmp', '8.8.8.8', 'up', 1),
                ($1, 'WhatsApp', 'tcp', '57.144.145.32', 'down', 1),
                ($1, 'Ganda', 'icmp', '1.1.1.1', 'up', 2)",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn netwatch_entries_are_chosen_by_admins(db: PgPool) -> TestResult {
    let router = mikrotik(&db, "MikroTik Pusat", "10.0.0.1").await?;
    let branch = mikrotik(&db, "MikroTik Cabang", "10.0.0.2").await?;
    sqlx::query(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version, sys_object_id)
         VALUES ('Switch', '10.0.0.3', 'v2c', '1.3.6.1.4.1.149880.1'),
                ('MikroTik Kosong', '10.0.0.4', 'v2c', '1.3.6.1.4.1.14988.1')",
    )
    .execute(&db)
    .await?;
    let app = app(db.clone())?;
    let admin = app.token("admin", Role::Admin).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    for (method, path) in [("GET", "/netwatch"), ("POST", "/services/netwatch")] {
        let body = (method == "POST").then(|| json!({"device_id": router, "keys": ["WhatsApp"]}));
        let reply = app.call(method, path, &viewer, body).await?;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {path}");
    }

    let list = app.call("GET", "/netwatch", &admin, None).await?.json;
    let found: Vec<(&str, usize)> = list
        .as_array()
        .ok_or("bukan daftar")?
        .iter()
        .map(|r| {
            (
                r["name"].as_str().unwrap_or_default(),
                r["probes"].as_array().map_or(0, Vec::len),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("MikroTik Cabang", 3),
            ("MikroTik Kosong", 0),
            ("MikroTik Pusat", 3)
        ]
    );
    let probe = &list[2]["probes"][0];
    assert_eq!(
        (&probe["key"], &probe["ambiguous"]),
        (&json!("Ganda"), &json!(true))
    );

    let add = async |device: Uuid, keys: &[&str]| {
        let body = json!({"device_id": device, "keys": keys});
        app.call("POST", "/services/netwatch", &admin, Some(body))
            .await
    };
    for (device, keys, field) in [
        (Uuid::new_v4(), &["WhatsApp"][..], "device_id"),
        (router, &[], "keys"),
        (router, &["Ganda"], "keys"),
        // Satu yang salah membatalkan semuanya.
        (router, &["WhatsApp", "Tidak ada"], "keys"),
    ] {
        let reply = add(device, keys).await?;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            reply.text
        );
        assert!(reply.json["error"]["fields"][field].is_string(), "{keys:?}");
    }
    let reply = add(router, &["Google DNS", "WhatsApp"]).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    assert_eq!(
        add(router, &["WhatsApp"]).await?.status,
        StatusCode::CONFLICT
    );
    // Nama yang sudah dipakai ditambah nama routernya.
    assert_eq!(
        add(branch, &["WhatsApp"]).await?.status,
        StatusCode::CREATED
    );

    let items = app.call("GET", "/services", &admin, None).await?.json;
    let names: Vec<&str> = items["items"]
        .as_array()
        .ok_or("bukan daftar")?
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert_eq!(
        names,
        ["Google DNS", "WhatsApp", "WhatsApp (MikroTik Cabang)"]
    );
    let ping = &items["items"][0];
    assert_eq!(
        (
            &ping["kind"],
            &ping["device_name"],
            &ping["probe_host"],
            &ping["probe_kind"]
        ),
        (
            &json!("netwatch"),
            &json!("MikroTik Pusat"),
            &json!("8.8.8.8"),
            &json!("icmp")
        )
    );

    let path = format!("/services/{}", ping["id"].as_str().unwrap_or_default());
    let reply = app
        .call("PATCH", &path, &admin, Some(json!({"target": "WhatsApp"})))
        .await?;
    assert!(reply.json["error"]["fields"]["target"].is_string());
    let change = json!({"name": "Ping Google", "enabled": false});
    let reply = app.call("PATCH", &path, &admin, Some(change)).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json["name"], "Ping Google");
    let mut body = website("Lewat pintu lain");
    body["kind"] = json!("netwatch");
    let reply = app.call("POST", "/services", &admin, Some(body)).await?;
    assert!(reply.json["error"]["fields"]["kind"].is_string());

    let id: Uuid = ping["id"].as_str().unwrap_or_default().parse()?;
    sqlx::query(
        "INSERT INTO service_checks (service_id, checked_at, ok, latency_ms, loss_percent)
         VALUES ($1, now(), true, 20, 0), ($1, now(), true, 40, 30)",
    )
    .bind(id)
    .execute(&db)
    .await?;
    let checks = app
        .call("GET", &format!("{path}/checks"), &admin, None)
        .await?;
    let point = &checks.json["points"][0];
    assert_eq!(
        (&point["loss_percent"], &point["loss_percent_max"]),
        (&json!(15.0), &json!(30.0)),
        "{}",
        checks.text
    );
    Ok(())
}
