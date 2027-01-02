mod common;

use axum::http::StatusCode;
use common::{TestResult, app};
use nms_api::users::Role;
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn networks_and_records_are_managed_by_admins(db: PgPool) -> TestResult {
    let app = app(db.clone())?;
    let admin = app.token("admin", Role::Admin).await?;
    let operator = app.token("operator", Role::Operator).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    let technician = app.token("teknisi", Role::Technician).await?;

    let body = json!({"cidr": " 192.0.2.1/24 ", "name": "Manajemen"});
    for token in [&operator, &viewer, &technician] {
        let reply = app
            .call("POST", "/ip-networks", token, Some(body.clone()))
            .await?;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
    }
    let reply = app.call("POST", "/ip-networks", &admin, Some(body)).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    // Alamat host di dalamnya dicatat sebagai jaringannya.
    assert_eq!(reply.json["cidr"], "192.0.2.0/24");
    let id = reply.json["id"].as_str().unwrap_or_default().to_owned();

    for (cidr, status) in [
        ("192.0.2.128/25", StatusCode::CONFLICT),
        ("198.51.0.0/16", StatusCode::UNPROCESSABLE_ENTITY),
        ("198.51.100.0/31", StatusCode::UNPROCESSABLE_ENTITY),
        ("2001:db8::/64", StatusCode::UNPROCESSABLE_ENTITY),
        ("198.51.100.0", StatusCode::UNPROCESSABLE_ENTITY),
        ("198.51.100.0/30", StatusCode::CREATED),
    ] {
        let body = json!({"cidr": cidr, "name": "Lain"});
        let reply = app.call("POST", "/ip-networks", &admin, Some(body)).await?;
        assert_eq!(reply.status, status, "{cidr}: {}", reply.text);
    }

    for (token, status) in [
        (&operator, StatusCode::OK),
        (&viewer, StatusCode::FORBIDDEN),
        (&technician, StatusCode::FORBIDDEN),
    ] {
        let addresses = format!("/ip-networks/{id}/addresses");
        for path in ["/ip-networks", &addresses] {
            let reply = app.call("GET", path, token, None).await?;
            assert_eq!(reply.status, status, "{path}");
        }
    }

    let record = |address: &str| json!({"address": address, "name": "CCTV", "kind": "Kamera"});
    let reply = app
        .call(
            "POST",
            "/ip-addresses",
            &operator,
            Some(record("192.0.2.10")),
        )
        .await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = app
        .call("POST", "/ip-addresses", &admin, Some(record("192.0.2.10")))
        .await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    let path = format!(
        "/ip-addresses/{}",
        reply.json["id"].as_str().unwrap_or_default()
    );
    for (address, message) in [
        ("192.0.2.10", "sudah dicatat untuk CCTV"),
        (
            "192.0.2.0",
            "alamat jaringan dan broadcast tidak bisa dipakai",
        ),
        (
            "192.0.2.255",
            "alamat jaringan dan broadcast tidak bisa dipakai",
        ),
        ("203.0.113.5", "belum ada jaringan yang memuat alamat ini"),
        ("192.0.2", "harus seperti 192.168.10.5"),
    ] {
        let reply = app
            .call("POST", "/ip-addresses", &admin, Some(record(address)))
            .await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{address}");
        assert_eq!(reply.json["error"]["fields"]["address"], message);
    }
    let body = json!({"address": "192.0.2.11"});
    let reply = app
        .call("POST", "/ip-addresses", &admin, Some(body))
        .await?;
    assert_eq!(reply.json["error"]["fields"]["name"], "wajib diisi");

    let change = json!({"name": "CCTV gudang", "kind": null, "notes": "Lantai 2"});
    let reply = app
        .call("PATCH", &path, &operator, Some(change.clone()))
        .await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = app.call("PATCH", &path, &admin, Some(change)).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json["name"], "CCTV gudang");
    assert_eq!(reply.json["kind"], Value::Null);
    assert_eq!(reply.json["notes"], "Lantai 2");

    // Catatan tidak pernah ikut hilang bersama jaringannya.
    let network = format!("/ip-networks/{id}");
    let reply = app.call("DELETE", &network, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text);
    for token in [&operator, &viewer] {
        for path in [&network, &path] {
            let reply = app.call("DELETE", path, token, None).await?;
            assert_eq!(reply.status, StatusCode::FORBIDDEN);
        }
    }
    let name = json!({"name": "Kantor", "notes": "VLAN 10"});
    let reply = app.call("PATCH", &network, &admin, Some(name)).await?;
    assert_eq!(reply.json["name"], "Kantor", "{}", reply.text);
    for path in [&path, &network] {
        let reply = app.call("DELETE", path, &admin, None).await?;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.text);
        let reply = app.call("DELETE", path, &admin, None).await?;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
    }
    let reply = app
        .call("GET", &format!("{network}/addresses"), &admin, None)
        .await?;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn devices_records_and_sightings_are_merged(db: PgPool) -> TestResult {
    let app = app(db.clone())?;
    let admin = app.token("admin", Role::Admin).await?;
    sqlx::raw_sql(
        "INSERT INTO ip_networks (cidr, name) VALUES ('192.0.2.0/24', 'Manajemen');
         INSERT INTO pops (name) VALUES ('POP A'), ('POP B');
         INSERT INTO devices (name, hostname_or_ip, snmp_version, vendor, model, enabled, pop_id)
         SELECT v.name, v.host, 'v2c', v.vendor, v.model, v.enabled,
                (SELECT id FROM pops WHERE name = 'POP A')
         FROM (VALUES ('Router', '198.51.100.2', 'MikroTik', NULL, true),
                      ('Switch', '192.0.2.3', 'MikroTik', 'CRS310', true),
                      ('Server', 'server.example', NULL, NULL, false)) v (name, host, vendor, model, enabled);
         INSERT INTO device_addresses (device_id, address)
         SELECT id, CASE name WHEN 'Router' THEN inet '192.0.2.1' ELSE inet '192.0.2.9' END
         FROM devices WHERE name <> 'Switch';
         INSERT INTO ip_sightings (device_id, address, mac, seen_at)
         SELECT d.id, v.address, v.mac, now() - v.age
         FROM devices d, (VALUES
             ('Router', inet '192.0.2.3', macaddr '02:00:00:00:00:03', interval '0'),
             ('Router', '192.0.2.40', '02:00:00:00:00:0a', '3 days'),
             ('Switch', '192.0.2.40', '02:00:00:00:00:40', '1 day'),
             ('Router', '192.0.2.50', '02:00:00:00:00:50', '8 days'),
             ('Router', '203.0.113.7', '02:00:00:00:00:07', '0')) v (device, address, mac, age)
         WHERE d.name = v.device",
    )
    .execute(&db)
    .await?;
    let pop: uuid::Uuid = sqlx::query_scalar("SELECT id FROM pops WHERE name = 'POP B'")
        .fetch_one(&db)
        .await?;
    let post = async |body: Value| app.call("POST", "/ip-addresses", &admin, Some(body)).await;

    let reply = post(json!({"address": "192.0.2.20", "name": "OLT", "pop_id": pop})).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    // Alamat milik perangkat yang dipantau hanya boleh diberi catatan.
    for (address, device) in [("192.0.2.1", "Router"), ("192.0.2.3", "Switch")] {
        let reply = post(json!({"address": address, "name": "Lain"})).await?;
        assert_eq!(
            reply.json["error"]["fields"]["address"],
            format!("dipakai {device}, yang dipantau NMS")
        );
    }
    let reply = post(json!({"address": "192.0.2.1", "notes": "Gateway"})).await?;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    assert_eq!(reply.json["name"], "Router");

    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM ip_networks")
        .fetch_one(&db)
        .await?;
    let reply = app
        .call("GET", &format!("/ip-networks/{id}/addresses"), &admin, None)
        .await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let rows: Vec<Value> = reply
        .json
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            json!([
                row["address"],
                row["state"],
                row["name"],
                row["kind"],
                row["pop_name"],
                row["notes"],
                row["mac"],
                row["device_enabled"],
            ])
        })
        .collect();
    assert_eq!(
        json!(rows),
        json!([
            [
                "192.0.2.1",
                "monitored",
                "Router",
                "MikroTik",
                "POP A",
                "Gateway",
                null,
                true
            ],
            [
                "192.0.2.3",
                "monitored",
                "Switch",
                "MikroTik CRS310",
                "POP A",
                null,
                "02:00:00:00:00:03",
                true
            ],
            [
                "192.0.2.9",
                "monitored",
                "Server",
                null,
                "POP A",
                null,
                null,
                false
            ],
            [
                "192.0.2.20",
                "recorded",
                "OLT",
                null,
                "POP B",
                null,
                null,
                null
            ],
            [
                "192.0.2.40",
                "unrecorded",
                null,
                null,
                null,
                null,
                "02:00:00:00:00:40",
                null
            ],
        ])
    );

    // POP dan perangkat yang dihapus tidak menghapus catatannya.
    sqlx::raw_sql("DELETE FROM devices; DELETE FROM pops")
        .execute(&db)
        .await?;
    let reply = app
        .call("GET", &format!("/ip-networks/{id}/addresses"), &admin, None)
        .await?;
    let states: Vec<_> = reply
        .json
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| (row["name"].clone(), row["state"].clone()))
        .collect();
    assert_eq!(
        states,
        [
            (json!("Router"), json!("recorded")),
            (json!("OLT"), json!("recorded"))
        ]
    );
    Ok(())
}

/// Migrasi 0033 berjalan di server yang VPN-nya sudah terisi, dan tidak boleh gagal karena isinya.
#[sqlx::test(migrations = false)]
async fn networks_known_from_the_vpn_are_filled_in(db: PgPool) -> TestResult {
    let all = sqlx::migrate!("../../migrations");
    let (mut before, mut rest) = (Vec::new(), Vec::new());
    for migration in all.iter().cloned() {
        if migration.version < 33 {
            before.push(migration);
        } else {
            rest.push(migration);
        }
    }
    for migration in before {
        sqlx::raw_sql(migration.sql).execute(&db).await?;
    }
    sqlx::raw_sql(
        "INSERT INTO vpn_server (public_key, private_key_enc) VALUES (repeat('a', 44), '');
         INSERT INTO vpn_peers (name, public_key, preshared_key_enc, tunnel_ip, allowed_subnets)
         VALUES ('Kantor', repeat('b', 44), '', '10.99.10.2', '{192.0.2.0/24, 172.16.0.0/16}'),
                ('Cabang', repeat('c', 44), '', '10.99.10.3', '{192.0.2.0/25, 198.51.100.0/30}')",
    )
    .execute(&db)
    .await?;
    for migration in rest {
        sqlx::raw_sql(migration.sql).execute(&db).await?;
    }
    let networks: Vec<(String, String)> =
        sqlx::query_as("SELECT cidr::text, name FROM ip_networks ORDER BY cidr")
            .fetch_all(&db)
            .await?;
    let known = [
        ("10.99.10.0/24", "VPN NMS"),
        ("192.0.2.0/24", "Kantor"),
        ("198.51.100.0/30", "Cabang"),
    ];
    assert_eq!(
        networks,
        known.map(|(cidr, name)| (cidr.to_owned(), name.to_owned()))
    );
    let server: Vec<(String, String)> =
        sqlx::query_as("SELECT host(address), name FROM ip_addresses")
            .fetch_all(&db)
            .await?;
    assert_eq!(server, [("10.99.10.1".to_owned(), "Server NMS".to_owned())]);
    Ok(())
}
