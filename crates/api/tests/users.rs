mod common;

use axum::http::StatusCode;
use common::{PASSWORD, TestResult, app};
use nms_api::users::Role;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn admin_manages_users(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let body = json!({"username": "budi", "email": "budi@example.com", "password": PASSWORD, "role": "viewer"});
    let created = app
        .call("POST", "/users", &admin, Some(body.clone()))
        .await?;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    assert!(!created.text.contains("password") && !created.text.contains("argon2"));
    let path = format!("/users/{}", created.json["id"].as_str().ok_or("tanpa id")?);

    let duplicate = app.call("POST", "/users", &admin, Some(body)).await?;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);

    let list = app.call("GET", "/users?limit=1", &admin, None).await?;
    assert_eq!(list.json["total"], 2);
    assert_eq!(list.json["items"].as_array().map(Vec::len), Some(1));

    let patch = Some(json!({"role": "operator"}));
    let updated = app.call("PATCH", &path, &admin, patch).await?;
    assert_eq!(updated.json["role"], "operator");
    assert_eq!(updated.json["email"], "budi@example.com");

    let deleted = app.call("DELETE", &path, &admin, None).await?;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let again = app.call("DELETE", &path, &admin, None).await?;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn rejects_invalid_and_unknown_fields(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let good = json!({"username": "budi", "email": "budi@example.com", "password": PASSWORD, "role": "viewer"});
    for (field, value) in [
        ("username", json!("a b")),
        ("username", json!("ab")),
        ("email", json!("bukan-email")),
        ("password", json!("pendek")),
        ("role", json!("root")),
        ("is_active", json!(true)),
        ("password_hash", json!("x")),
    ] {
        let mut body = good.clone();
        body[field] = value;
        let reply = app.call("POST", "/users", &admin, Some(body)).await?;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{field}");
        assert!(!reply.text.contains("pendek"));
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn deactivation_password_and_role_changes_apply_at_once(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let id = app.user("budi", Role::Admin).await?;
    let path = format!("/users/{id}");
    let session = app.login("budi", PASSWORD).await?;
    let token = session.json["access_token"].as_str().ok_or("tanpa token")?;

    // Token lama langsung mengikuti role baru.
    app.call("PATCH", &path, &admin, Some(json!({"role": "viewer"})))
        .await?;
    let reply = app.call("GET", "/users", token, None).await?;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    let new = json!({"password": "password-baru-sekali"});
    app.call("PATCH", &path, &admin, Some(new)).await?;
    let reply = app.with_cookie("/auth/refresh", &session.cookie()?).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        app.login("budi", PASSWORD).await?.status,
        StatusCode::UNAUTHORIZED
    );
    let session = app.login("budi", "password-baru-sekali").await?;
    assert_eq!(session.status, StatusCode::OK);

    app.call("PATCH", &path, &admin, Some(json!({"is_active": false})))
        .await?;
    let reply = app.call("GET", "/auth/me", token, None).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let reply = app.with_cookie("/auth/refresh", &session.cookie()?).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn last_admin_is_protected(db: PgPool) -> TestResult {
    let app = app(db)?;
    let a = app.user("satu", Role::Admin).await?;
    let token = app.token("dua", Role::Admin).await?;
    let b: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username = 'dua'")
        .fetch_one(&app.db)
        .await?;
    // Dua penghapusan bersamaan: tepat satu admin harus tersisa.
    let (path_a, path_b) = (format!("/users/{a}"), format!("/users/{b}"));
    let (x, y) = tokio::join!(
        app.call("DELETE", &path_a, &token, None),
        app.call("DELETE", &path_b, &token, None),
    );
    x?;
    y?;
    let left: Vec<String> = sqlx::query_scalar("SELECT username FROM users")
        .fetch_all(&app.db)
        .await?;
    assert_eq!(left.len(), 1);

    let name = left.first().ok_or("kosong")?;
    let login = app.login(name, PASSWORD).await?;
    let token = login.json["access_token"].as_str().ok_or("tanpa token")?;
    let path = format!(
        "/users/{}",
        login.json["user"]["id"].as_str().ok_or("tanpa id")?
    );
    for (method, body) in [
        ("DELETE", None),
        ("PATCH", Some(json!({"is_active": false}))),
        ("PATCH", Some(json!({"role": "viewer"}))),
    ] {
        let reply = app.call(method, &path, token, body).await?;
        assert_eq!(reply.status, StatusCode::CONFLICT);
    }
    Ok(())
}
