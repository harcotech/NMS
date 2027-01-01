//! Log terpusat dan riwayat jalur.

mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use nms_api::logs::{LIMITS, QUERY};
use nms_api::users::Role;
use nms_shared::db::maintain_device_logs;
use serde_json::Value;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn messages(json: &Value) -> Vec<&str> {
    let items = json["items"].as_array().into_iter().flatten();
    items.filter_map(|log| log["message"].as_str()).collect()
}

/// Dua switch di dua POP, dan satu pengirim yang belum terdaftar. `pesan 1` paling baru.
async fn seed(db: &PgPool) -> TestResult {
    maintain_device_logs(db, 14).await?;
    sqlx::raw_sql(
        "INSERT INTO pops (name) VALUES ('Pamah'), ('Mahadir');
         INSERT INTO devices (name, hostname_or_ip, snmp_version, pop_id)
         SELECT 'SW-' || upper(name), name, 'v2c', id FROM pops;
         INSERT INTO device_logs (device_id, source_ip, severity, message, received_at)
         SELECT (SELECT id FROM devices WHERE name = t.device), '192.168.10.2', t.severity,
                t.message, date_trunc('day', now(), 'UTC') + interval '1 hour' - t.n * interval '1 s'
         FROM (VALUES (1, 'SW-PAMAH', 3, 'pesan 1: Port sfp1 link DOWN'),
                      (2, 'SW-MAHADIR', 6, 'pesan 2: login 100% ok'),
                      (3, NULL, 4, 'pesan 3: belum terdaftar'),
                      (4, 'SW-PAMAH', 6, 'pesan 4: link up'),
                      (4, 'SW-PAMAH', NULL, 'pesan 5: tanpa tingkat')) AS t (n, device, severity, message)",
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Log RouterOS yang tersimpan sebelum topiknya dibaca.
#[sqlx::test(migrations = "../../migrations")]
async fn stored_topics_become_severities(db: PgPool) -> TestResult {
    maintain_device_logs(&db, 14).await?;
    sqlx::query(
        "INSERT INTO device_logs (source_ip, severity, message)
         SELECT '192.0.2.1', severity, message FROM (VALUES
             (NULL::smallint, 'system,error,critical login failure'), (NULL, 'interface,info ether1 link down'),
             (NULL, 'bridge,stp berubah'), (NULL, 'Halo, info biasa'), (4, 'system,info sudah ada'))
             AS t (severity, message)",
    )
    .execute(&db)
    .await?;
    sqlx::raw_sql(include_str!("../../../migrations/0027_log_topics.sql"))
        .execute(&db)
        .await?;
    let rows: Vec<Option<i16>> = sqlx::query_scalar("SELECT severity FROM device_logs ORDER BY id")
        .fetch_all(&db)
        .await?;
    assert_eq!(rows, [Some(2), Some(6), None, None, Some(4)]);
    Ok(())
}

/// Rentang yang memuat semua log uji, kapan pun test dijalankan.
fn whole_day() -> String {
    let start = OffsetDateTime::now_utc().date();
    format!("from={start}T00:00:00Z&to={start}T23:59:59Z")
}

#[sqlx::test(migrations = "../../migrations")]
async fn logs_are_filtered_and_paged(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    seed(&app.db).await?;
    let day = whole_day();
    let ids: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT id, pop_id FROM devices ORDER BY name DESC")
            .fetch_all(&app.db)
            .await?;
    let (pamah, mahadir) = (ids[0], ids[1]);
    for (query, expected) in [
        (String::new(), &["1", "2", "3", "5", "4"][..]),
        (format!("&device_id={}", pamah.0), &["1", "5", "4"]),
        (format!("&pop_id={}", mahadir.1), &["2"]),
        ("&severity=4".into(), &["1", "3"]),
        ("&q=link".into(), &["1", "4"]),
        (format!("&q=LINK&severity=3&pop_id={}", pamah.1), &["1"]),
        // Karakter khusus dicari apa adanya.
        ("&q=100%25".into(), &["2"]),
        ("&q=p_san".into(), &[]),
    ] {
        let path = format!("/logs?{day}{query}");
        let reply = app.call("GET", &path, &viewer, None).await?;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        let found: Vec<&str> = messages(&reply.json)
            .iter()
            .filter_map(|m| m.get(6..7))
            .collect();
        assert_eq!(found, expected, "{query}");
        assert!(reply.json["next_cursor"].is_null());
    }

    // Halaman tidak melewatkan atau mengulang baris, juga saat waktunya sama persis.
    let mut seen = Vec::new();
    let mut cursor = String::new();
    loop {
        let path = format!("/logs?{day}&limit=2{cursor}");
        let reply = app.call("GET", &path, &viewer, None).await?;
        seen.extend(messages(&reply.json).iter().map(ToString::to_string));
        if seen.len() == 2 {
            assert_eq!(reply.json["items"][0]["pop_name"], "Pamah");
            // Log baru yang masuk tidak menggeser halaman berikutnya.
            sqlx::query(
                "INSERT INTO device_logs (source_ip, message, received_at)
                 SELECT '10.0.0.9', 'baru', max(received_at) + interval '1 s' FROM device_logs",
            )
            .execute(&app.db)
            .await?;
        }
        match reply.json["next_cursor"].as_str() {
            Some(next) => cursor = format!("&cursor={next}"),
            None => break,
        }
    }
    assert_eq!(seen.len(), 5);
    assert!(seen[4].contains("pesan 4"));

    for (query, status) in [
        ("limit=201", 422),
        ("severity=8", 422),
        ("q=ab", 422),
        ("cursor=x", 400),
        ("offset=1", 400),
        ("from=2026-01-02T00:00:00Z&to=2026-01-01T00:00:00Z", 422),
        ("from=2025-01-01T00:00:00Z&to=2026-01-01T00:00:00Z", 422),
    ] {
        let reply = app
            .call("GET", &format!("/logs?{query}"), &viewer, None)
            .await?;
        assert_eq!(reply.status.as_u16(), status, "{query}: {}", reply.text);
    }
    let reply = app.call("GET", "/logs", "", None).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    Ok(())
}

/// Gate 6: tidak ada filter yang membaca seluruh isi log.
#[sqlx::test(migrations = "../../migrations")]
async fn every_log_filter_uses_an_index(db: PgPool) -> TestResult {
    maintain_device_logs(&db, 14).await?;
    sqlx::raw_sql(
        "INSERT INTO pops (name) SELECT 'p' || n FROM generate_series(1, 20) n;
         INSERT INTO devices (name, hostname_or_ip, snmp_version, pop_id)
         SELECT name, name, 'v2c', id FROM pops;
         INSERT INTO device_logs (device_id, source_ip, severity, message, received_at)
         SELECT d.id, '10.0.0.1', CASE WHEN n % 5000 = 0 THEN 2 ELSE 6 END,
                CASE WHEN n % 10000 = 0 THEN 'kipas rusak ' ELSE 'port link up ' END || md5(n::text),
                date_trunc('day', now(), 'UTC') + n * interval '1 s'
         FROM generate_series(1, 60000) n
         JOIN (SELECT id, row_number() OVER () AS r FROM devices) d ON d.r = n % 20 + 1",
    )
    .execute(&db)
    .await?;
    sqlx::raw_sql("ANALYZE").execute(&db).await?;
    let (device, pop): (Uuid, Uuid) = sqlx::query_as("SELECT id, pop_id FROM devices LIMIT 1")
        .fetch_one(&db)
        .await?;
    let from = OffsetDateTime::now_utc().replace_time(time::Time::MIDNIGHT);
    let cursor = from + Duration::hours(5);
    for (name, cursor, device, pop, severity, text) in [
        ("waktu", None, None, None, None, None),
        ("halaman lanjut", Some(cursor), None, None, None, None),
        ("perangkat", None, Some(device), None, None, None),
        ("POP", None, None, Some(pop), None, None),
        ("tingkat", None, None, None, Some(2i16), None),
        ("teks umum", None, None, None, None, Some("%link up%")),
        ("teks jarang", None, None, None, None, Some("%kipas rusak%")),
        (
            "teks tidak ada",
            None,
            None,
            None,
            None,
            Some("%tidak pernah ada%"),
        ),
    ] {
        let mut tx = db.begin().await?;
        sqlx::query(LIMITS).execute(&mut *tx).await?;
        let explain = sqlx::AssertSqlSafe(format!("EXPLAIN (ANALYZE, BUFFERS) {QUERY}"));
        let plan: Vec<String> = sqlx::query_scalar(explain)
            .bind(from)
            .bind(from + Duration::DAY)
            .bind(cursor)
            .bind(cursor.map(|_| i64::MAX))
            .bind(device)
            .bind(pop)
            .bind(severity)
            .bind(text)
            .bind(51i64)
            .fetch_all(&mut *tx)
            .await?;
        let plan = plan.join("\n");
        let time = plan.lines().last().unwrap_or_default();
        println!("{name}: {time}");
        assert!(!plan.contains("Seq Scan on device_logs"), "{name}:\n{plan}");
        // Hanya partisi hari ini yang dibuka.
        assert_eq!(plan.matches("on device_logs_").count().min(1), 1, "{plan}");
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn link_history_is_paged(db: PgPool) -> TestResult {
    let app = app(db)?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    sqlx::raw_sql(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version)
         VALUES ('a', 'a', 'v2c'), ('b', 'b', 'v2c');
         INSERT INTO interfaces (device_id, if_index) SELECT id, 1 FROM devices;
         INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id)
         SELECT 'x', a.device_id, a.id, b.device_id, b.id
         FROM interfaces a JOIN interfaces b ON a.id < b.id;
         INSERT INTO network_link_events (link_id, at, status, a_state, b_state, source, flip)
         SELECT id, now() - n * interval '1 minute', CASE n WHEN 1 THEN 'up' ELSE 'down' END,
                'down', 'unreachable', 'trap', true
         FROM network_links, generate_series(1, 3) n",
    )
    .execute(&app.db)
    .await?;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM network_links")
        .fetch_one(&app.db)
        .await?;
    let path = format!("/links/{id}/events?limit=2");
    let first = app.call("GET", &path, &viewer, None).await?;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text);
    assert_eq!(first.json["items"][0]["status"], "up");
    assert_eq!(first.json["items"][0]["b_state"], "unreachable");
    let cursor = first.json["next_cursor"].as_str().ok_or("tanpa cursor")?;
    let rest = app
        .call("GET", &format!("{path}&cursor={cursor}"), &viewer, None)
        .await?;
    assert_eq!(rest.json["items"].as_array().map(Vec::len), Some(1));
    assert!(rest.json["next_cursor"].is_null());
    let missing = format!("/links/{}/events", Uuid::nil());
    let reply = app.call("GET", &missing, &viewer, None).await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    Ok(())
}
