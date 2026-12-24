mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{JWT_SECRET, ORIGIN, PASSWORD, TestResult, app};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use nms_api::users::Role;
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;

#[sqlx::test(migrations = "../../migrations")]
async fn login_and_me(db: PgPool) -> TestResult {
    let app = app(db)?;
    app.user("Harun", Role::Admin).await?;
    let reply = app.login("harun", PASSWORD).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let cookie = reply
        .headers
        .get(header::SET_COOKIE)
        .ok_or("tanpa cookie")?
        .to_str()?;
    for part in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/api/v1/auth"] {
        assert!(cookie.contains(part), "{part}");
    }
    let token = reply.json["access_token"].as_str().ok_or("tanpa token")?;
    let me = app.call("GET", "/auth/me", token, None).await?;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json["username"], "Harun");
    assert_eq!(me.json["role"], "admin");
    assert!(!me.text.contains("password"));

    // Yang tersimpan hanya hash, bukan password atau refresh token.
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users")
        .fetch_one(&app.db)
        .await?;
    assert!(hash.starts_with("$argon2id$"));
    let stored: Vec<u8> = sqlx::query_scalar("SELECT token_hash FROM refresh_tokens")
        .fetch_one(&app.db)
        .await?;
    let raw = reply.cookie()?.replace("nms_refresh=", "");
    assert_eq!(stored.len(), 32);
    assert_ne!(stored, raw.as_bytes());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn failed_logins_look_identical(db: PgPool) -> TestResult {
    let app = app(db)?;
    app.user("admin", Role::Admin).await?;
    app.user("nonaktif", Role::Viewer).await?;
    sqlx::query("UPDATE users SET is_active = false WHERE username = 'nonaktif'")
        .execute(&app.db)
        .await?;
    let wrong = app.login("admin", "salah-sekali-123").await?;
    let unknown = app.login("tidakada", PASSWORD).await?;
    let inactive = app.login("nonaktif", PASSWORD).await?;
    let huge = app.login("admin", &"x".repeat(5000)).await?;
    for reply in [&wrong, &unknown, &inactive, &huge] {
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert_eq!(reply.text, wrong.text);
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_rotates_and_reuse_closes_all_sessions(db: PgPool) -> TestResult {
    let app = app(db)?;
    app.user("admin", Role::Admin).await?;
    let first = app.login("admin", PASSWORD).await?.cookie()?;
    let other_device = app.login("admin", PASSWORD).await?.cookie()?;

    let refreshed = app.with_cookie("/auth/refresh", &first).await?;
    assert_eq!(refreshed.status, StatusCode::OK);
    let second = refreshed.cookie()?;
    assert_ne!(first, second);

    let reuse = app.with_cookie("/auth/refresh", &first).await?;
    assert_eq!(reuse.status, StatusCode::UNAUTHORIZED);
    for cookie in [&second, &other_device] {
        let reply = app.with_cookie("/auth/refresh", cookie).await?;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_refresh_succeeds_once(db: PgPool) -> TestResult {
    let app = app(db)?;
    app.user("admin", Role::Admin).await?;
    let cookie = app.login("admin", PASSWORD).await?.cookie()?;
    let (a, b, c) = tokio::join!(
        app.with_cookie("/auth/refresh", &cookie),
        app.with_cookie("/auth/refresh", &cookie),
        app.with_cookie("/auth/refresh", &cookie),
    );
    let ok = [a?, b?, c?]
        .iter()
        .filter(|r| r.status == StatusCode::OK)
        .count();
    assert_eq!(ok, 1);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_rejects_logged_out_expired_and_missing(db: PgPool) -> TestResult {
    let app = app(db)?;
    app.user("admin", Role::Admin).await?;
    let cookie = app.login("admin", PASSWORD).await?.cookie()?;
    let logout = app.with_cookie("/auth/logout", &cookie).await?;
    assert_eq!(logout.status, StatusCode::NO_CONTENT);
    let reply = app.with_cookie("/auth/refresh", &cookie).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    let cookie = app.login("admin", PASSWORD).await?.cookie()?;
    sqlx::query("UPDATE refresh_tokens SET created_at = now() - interval '2 hour', expires_at = now() - interval '1 hour'")
        .execute(&app.db)
        .await?;
    let reply = app.with_cookie("/auth/refresh", &cookie).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    let reply = app.call("POST", "/auth/refresh", "", None).await?;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn rejects_forged_and_expired_tokens(db: PgPool) -> TestResult {
    let app = app(db)?;
    let id = app.user("admin", Role::Admin).await?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let token = |secret: &str, alg, exp: i64, aud: &str| {
        let claims = json!({"sub": id, "iss": "nms", "aud": aud, "iat": now, "exp": exp});
        encode(
            &Header::new(alg),
            &claims,
            &EncodingKey::from_secret(secret.as_bytes())?,
        )
    };
    let valid = token(JWT_SECRET, Algorithm::HS256, now + 60, "nms")?;
    let reply = app.call("GET", "/auth/me", &valid, None).await?;
    assert_eq!(reply.status, StatusCode::OK);

    // {"alg":"none","typ":"JWT"} dengan payload yang sah.
    let payload = valid.split('.').nth(1).unwrap_or_default();
    let unsigned = format!("eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.{payload}.");
    for bad in [
        token(&"x".repeat(32), Algorithm::HS256, now + 60, "nms")?,
        token(JWT_SECRET, Algorithm::HS256, now - 60, "nms")?,
        token(JWT_SECRET, Algorithm::HS256, now + 60, "lain")?,
        token(JWT_SECRET, Algorithm::HS512, now + 60, "nms")?,
        unsigned,
        "bukan-token".into(),
    ] {
        let reply = app.call("GET", "/auth/me", &bad, None).await?;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{bad}");
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn cors_only_allows_listed_origin(db: PgPool) -> TestResult {
    let app = app(db)?;
    for (origin, allowed) in [(ORIGIN, true), ("https://jahat.example", false)] {
        let request = Request::options("/api/v1/devices")
            .header(header::ORIGIN, origin)
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
            .body(Body::empty())?;
        let reply = app.raw(request).await?;
        let header = reply.headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN);
        assert_eq!(header.is_some(), allowed, "{origin}");
    }
    assert!(nms_api::cors(&["*".into()]).is_err());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn errors_are_always_json(db: PgPool) -> TestResult {
    let app = app(db)?;
    let post = |body: &'static str| {
        Request::post("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
    };
    let nul = app.login("a\0b", PASSWORD).await?;
    for (reply, status, code) in [
        (
            app.call("GET", "/tidak-ada", "", None).await?,
            404,
            "not_found",
        ),
        (
            app.call("PUT", "/health", "", None).await?,
            405,
            "method_not_allowed",
        ),
        (app.raw(post("{rusak")?).await?, 400, "bad_request"),
        (app.raw(post("{}")?).await?, 422, "validation"),
        (nul, 400, "bad_request"),
    ] {
        assert_eq!(reply.status.as_u16(), status, "{}", reply.text);
        assert_eq!(reply.json["error"]["code"], code);
        assert!(reply.json["error"]["message"].is_string());
    }
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn login_attempts_are_limited(db: PgPool) -> TestResult {
    let app = app(db)?;
    for _ in 0..10 {
        let reply = app.login("siapa", "salah").await?;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    let reply = app.login("siapa", "salah").await?;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.json["error"]["code"], "rate_limited");
    let wait: u64 = reply.headers["retry-after"].to_str()?.parse()?;
    assert!((1..=60).contains(&wait));
    Ok(())
}
