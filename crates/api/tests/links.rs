//! POP, jalur antar-switch, dan mode maintenance.

mod common;

use axum::http::StatusCode;
use common::{AnyResult, App, TestResult, app};
use nms_api::users::Role;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ZERO: &str = "00000000-0000-0000-0000-000000000000";

async fn id(app: &App, token: &str, path: &str, body: Value) -> AnyResult<String> {
    let reply = app.call("POST", path, token, Some(body)).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    Ok(reply.json["id"].as_str().ok_or("tanpa id")?.into())
}

/// Perangkat dengan dua port.
async fn switch(
    app: &App,
    token: &str,
    name: &str,
    host: &str,
    pop: Option<&str>,
) -> AnyResult<(String, [Uuid; 2])> {
    let body = json!({"name": name, "hostname_or_ip": host, "pop_id": pop,
        "snmp": {"version": "v2c", "community": "x"}});
    let device = id(app, token, "/devices", body).await?;
    let mut ports = [Uuid::nil(); 2];
    for (index, port) in (1..).zip(&mut ports) {
        *port = sqlx::query_scalar(
            "INSERT INTO interfaces (device_id, if_index, if_name)
             VALUES ($1::uuid, $2, 'sfp' || $2) RETURNING id",
        )
        .bind(Uuid::parse_str(&device)?)
        .bind(index)
        .fetch_one(&app.db)
        .await?;
    }
    Ok((device, ports))
}

#[sqlx::test(migrations = "../../migrations")]
async fn pop_crud(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let body = json!({"name": "POP Pamah", "code": "PMH", "location": "Pamah"});
    let pamah = id(&app, &admin, "/pops", body).await?;
    let path = format!("/pops/{pamah}");
    id(&app, &admin, "/pops", json!({"name": "POP Mahadir"})).await?;

    for body in [
        json!({"name": "pop pamah"}),
        json!({"name": "x", "code": "pmh"}),
    ] {
        let reply = app.call("POST", "/pops", &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text);
    }
    for body in [
        json!({"name": ""}),
        json!({"name": "x", "code": ""}),
        json!({"name": "x", "asing": 1}),
    ] {
        let reply = app.call("POST", "/pops", &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let list = app.call("GET", "/pops?search=pmh", &admin, None).await?;
    assert_eq!(list.json["total"], 1);
    let patch = json!({"code": null, "notes": "kunci di pos"});
    let reply = app.call("PATCH", &path, &admin, Some(patch)).await?;
    assert_eq!(reply.json["code"], Value::Null);
    assert_eq!(reply.json["location"], "Pamah");
    assert_eq!(reply.json["notes"], "kunci di pos");

    let (device, _) = switch(&app, &admin, "sw", "10.0.0.1", Some(&pamah)).await?;
    let device = format!("/devices/{device}");
    let reply = app.call("GET", &device, &admin, None).await?;
    assert_eq!(reply.json["pop_name"], "POP Pamah");
    for (pop, total) in [(pamah.as_str(), 1), (ZERO, 0)] {
        let reply = app
            .call("GET", &format!("/devices?pop_id={pop}"), &admin, None)
            .await?;
        assert_eq!(reply.json["total"], total);
    }
    let reply = app
        .call("PATCH", &device, &admin, Some(json!({"pop_id": ZERO})))
        .await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.json["error"]["fields"]["pop_id"].is_string());

    // POP yang masih berisi perangkat ditolak; setelah dikosongkan boleh dihapus.
    let reply = app.call("GET", &path, &admin, None).await?;
    assert_eq!(reply.json["device_count"], 1);
    let reply = app.call("DELETE", &path, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text);
    let reply = app
        .call("PATCH", &device, &admin, Some(json!({"name": "sw-1"})))
        .await?;
    assert_eq!(reply.json["pop_id"], pamah.as_str());
    let reply = app
        .call("PATCH", &device, &admin, Some(json!({"pop_id": null})))
        .await?;
    assert_eq!(reply.json["pop_id"], Value::Null);
    for expected in [StatusCode::NO_CONTENT, StatusCode::NOT_FOUND] {
        let reply = app.call("DELETE", &path, &admin, None).await?;
        assert_eq!(reply.status, expected);
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn link_mapping(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let pamah = id(&app, &admin, "/pops", json!({"name": "POP Pamah"})).await?;
    let mahadir = id(&app, &admin, "/pops", json!({"name": "POP Mahadir"})).await?;
    let (sw1, one) = switch(&app, &admin, "sw1", "10.0.0.1", Some(&pamah)).await?;
    let (_, two) = switch(&app, &admin, "sw2", "10.0.0.2", Some(&mahadir)).await?;
    let (sw3, three) = switch(&app, &admin, "sw3", "10.0.0.3", None).await?;
    let link = |a: Uuid, b: Uuid| json!({"name": "POP Pamah -> POP Mahadir", "a_interface_id": a, "b_interface_id": b});

    let reply = app
        .call("POST", "/links", &admin, Some(link(one[1], two[0])))
        .await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    assert_eq!(reply.json["a"]["pop_name"], "POP Pamah");
    assert_eq!(reply.json["a"]["device_name"], "sw1");
    assert_eq!(reply.json["a"]["if_name"], "sfp2");
    assert_eq!(reply.json["b"]["pop_name"], "POP Mahadir");
    assert_eq!(reply.json["b"]["if_name"], "sfp1");
    assert_eq!(reply.json["status"], "unknown");
    assert_eq!(reply.json["notify_mode"], "any_side_down");
    let path = format!("/links/{}", reply.json["id"].as_str().ok_or("tanpa id")?);

    let missing = Uuid::nil();
    for (a, b, status, field) in [
        (one[0], one[0], 422, "b_interface_id"),
        (one[0], one[1], 422, "b_interface_id"),
        (missing, three[0], 422, "a_interface_id"),
        (three[0], missing, 422, "b_interface_id"),
        // Port terpakai, di sisi yang sama maupun sisi sebaliknya.
        (one[1], three[0], 409, ""),
        (three[0], one[1], 409, ""),
        (two[0], three[0], 409, ""),
        (two[0], one[1], 409, ""),
    ] {
        let reply = app.call("POST", "/links", &admin, Some(link(a, b))).await?;
        assert_eq!(reply.status.as_u16(), status, "{a} {b}: {}", reply.text);
        if !field.is_empty() {
            assert!(reply.json["error"]["fields"][field].is_string());
        }
    }
    let mut assigned = link(one[0], three[0]);
    assigned["status"] = json!("up");
    let reply = app.call("POST", "/links", &admin, Some(assigned)).await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    for (query, total) in [
        (String::new(), 1),
        (format!("?device_id={sw1}"), 1),
        (format!("?device_id={sw3}"), 0),
        (format!("?pop_id={mahadir}"), 1),
        ("?status=unknown".into(), 1),
        ("?status=down".into(), 0),
    ] {
        let reply = app
            .call("GET", &format!("/links{query}"), &admin, None)
            .await?;
        assert_eq!(reply.json["total"], total, "{query}");
        assert_eq!(reply.json["items"].as_array().map(Vec::len), Some(total));
    }

    // Status tetap bila hanya nama yang berubah, dan dimulai ulang bila portnya berganti.
    sqlx::query("UPDATE network_links SET status = 'down', down_since = now()")
        .execute(&app.db)
        .await?;
    let patch = json!({"name": "Jalur utama", "notify_mode": "both_down_only"});
    let reply = app.call("PATCH", &path, &admin, Some(patch)).await?;
    assert_eq!(reply.json["name"], "Jalur utama");
    assert_eq!(reply.json["notify_mode"], "both_down_only");
    assert_eq!(reply.json["status"], "down");
    let patch = json!({"b_interface_id": one[0]});
    let reply = app.call("PATCH", &path, &admin, Some(patch)).await?;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let patch = json!({"b_interface_id": three[1]});
    let reply = app.call("PATCH", &path, &admin, Some(patch)).await?;
    assert_eq!(reply.json["b"]["device_name"], "sw3");
    assert_eq!(reply.json["b"]["pop_id"], Value::Null);
    assert_eq!(reply.json["status"], "unknown");
    assert_eq!(reply.json["down_since"], Value::Null);

    for expected in [StatusCode::NO_CONTENT, StatusCode::NOT_FOUND] {
        let reply = app.call("DELETE", &path, &admin, None).await?;
        assert_eq!(reply.status, expected);
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn maintenance_and_roles(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let pop = id(&app, &admin, "/pops", json!({"name": "POP"})).await?;
    let (sw1, one) = switch(&app, &admin, "sw1", "10.0.0.1", None).await?;
    let (_, two) = switch(&app, &admin, "sw2", "10.0.0.2", None).await?;
    let body = json!({"name": "jalur", "a_interface_id": one[0], "b_interface_id": two[0]});
    let link = id(&app, &admin, "/links", body.clone()).await?;
    let (pop, link, device) = (
        format!("/pops/{pop}"),
        format!("/links/{link}"),
        format!("/devices/{sw1}"),
    );

    for target in [&device, &link] {
        let path = format!("{target}/maintenance");
        for bad in [json!(0), json!(10081), Value::Null] {
            let body = json!({"duration_minutes": bad});
            let reply = app.call("POST", &path, &operator, Some(body)).await?;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        }
        let body = json!({"duration_minutes": 60});
        let reply = app.call("POST", &path, &operator, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        assert!(reply.json["maintenance_until"].is_string());
        let reply = app.call("DELETE", &path, &operator, None).await?;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        assert_eq!(reply.json["maintenance_until"], Value::Null);
    }

    let minutes = json!({"duration_minutes": 5});
    // (metode, path, isi, operator, viewer)
    let cases = [
        ("GET", "/pops".to_owned(), None, 200, 200),
        ("GET", pop.clone(), None, 200, 200),
        ("POST", "/pops".into(), Some(json!({"name": "x"})), 403, 403),
        ("PATCH", pop.clone(), Some(json!({"name": "x"})), 403, 403),
        ("DELETE", pop.clone(), None, 403, 403),
        ("GET", "/links".into(), None, 200, 200),
        ("GET", link.clone(), None, 200, 200),
        ("POST", "/links".into(), Some(body), 403, 403),
        ("PATCH", link.clone(), Some(json!({"name": "x"})), 403, 403),
        ("DELETE", link.clone(), None, 403, 403),
        (
            "POST",
            format!("{link}/maintenance"),
            Some(minutes.clone()),
            200,
            403,
        ),
        ("DELETE", format!("{link}/maintenance"), None, 200, 403),
        (
            "POST",
            format!("{device}/maintenance"),
            Some(minutes.clone()),
            200,
            403,
        ),
        ("DELETE", format!("{device}/maintenance"), None, 200, 403),
        (
            "POST",
            format!("/links/{ZERO}/maintenance"),
            Some(minutes),
            404,
            403,
        ),
        (
            "DELETE",
            format!("/devices/{ZERO}/maintenance"),
            None,
            404,
            403,
        ),
    ];
    for (method, path, body, for_operator, for_viewer) in cases {
        for (token, expected) in [
            (&operator, for_operator),
            (&viewer, for_viewer),
            (&String::new(), 401),
        ] {
            let reply = app.call(method, &path, token, body.clone()).await?;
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
async fn link_history_covers_the_last_day(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let mut links = Vec::new();
    for (n, name) in ["putus", "stabil", "diganti", "berisik", "nonaktif"]
        .iter()
        .enumerate()
    {
        let (_, a) = switch(&app, &admin, &format!("a{n}"), &format!("10.0.{n}.1"), None).await?;
        let (_, b) = switch(&app, &admin, &format!("b{n}"), &format!("10.0.{n}.2"), None).await?;
        let body = json!({"name": name, "a_interface_id": a[0], "b_interface_id": b[0]});
        links.push(id(&app, &admin, "/links", body).await?);
    }
    sqlx::raw_sql(
        "INSERT INTO network_link_events (link_id, at, status, a_state, b_state, source, flip)
         SELECT l.id, now() - make_interval(hours => h), s, 'up', 'up', 'polling', false
         FROM network_links l JOIN (VALUES ('putus', 40, 'down'), ('putus', 30, 'up'),
             ('putus', 5, 'down'), ('putus', 4, 'up'), ('diganti', 2, 'up'), ('nonaktif', 1, 'up'))
             v (name, h, s) USING (name);
         INSERT INTO network_link_events (link_id, at, status, a_state, b_state, source, flip)
         SELECT l.id, now() - make_interval(secs => n), CASE n % 2 WHEN 0 THEN 'down' ELSE 'up' END,
                'up', 'up', 'trap', true
         FROM network_links l, generate_series(1, 600) n WHERE l.name = 'berisik';
         UPDATE network_links SET status = 'up', last_state_change_at = now() - interval '40 days'
         WHERE name IN ('putus', 'stabil', 'berisik');
         UPDATE network_links SET enabled = false WHERE name = 'nonaktif'",
    )
    .execute(&app.db)
    .await?;
    let reply = app
        .call("GET", "/dashboard/link-history", &viewer, None)
        .await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let from = reply.json["from"].as_str().ok_or("tanpa from")?;
    let found: Vec<(&str, Vec<&str>)> = reply.json["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|link| {
            let changes = link["changes"].as_array()?;
            let shown = changes.iter().filter_map(|c| c["status"].as_str());
            Some((link["name"].as_str()?, shown.collect()))
        })
        .collect();
    let names: Vec<&str> = found.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["berisik", "diganti", "putus", "stabil"]);
    assert_eq!(found[0].1.len(), 500);
    // Port baru belum pernah terbaca, jadi riwayat port lama berhenti di sana.
    assert_eq!(found[1].1, ["up", "unknown"]);
    // Keadaan saat rentang dimulai ikut, tetapi tidak yang lebih lama.
    assert_eq!(found[2].1, ["up", "down", "up"]);
    let first = &reply.json["links"][2]["changes"][0]["at"];
    assert!(first.as_str().is_some_and(|at| at < from));
    // Tanpa catatan sama sekali, status sekarang yang dipakai.
    assert_eq!(found[3].1, ["up"]);

    let changes = async |minutes: &str| -> Result<(StatusCode, usize), Box<dyn std::error::Error>> {
        let path = format!("/dashboard/link-history?minutes={minutes}");
        let reply = app.call("GET", &path, &viewer, None).await?;
        let count = reply.json["links"][2]["changes"]
            .as_array()
            .map_or(0, Vec::len);
        Ok((reply.status, count))
    };
    // Satu jam: hanya keadaan saat rentang dimulai. Tujuh hari: semua catatan.
    assert_eq!(changes("60").await?, (StatusCode::OK, 1));
    assert_eq!(changes("10080").await?, (StatusCode::OK, 4));
    for minutes in ["0", "10081"] {
        let (status, _) = changes(minutes).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{minutes}");
    }
    Ok(())
}
