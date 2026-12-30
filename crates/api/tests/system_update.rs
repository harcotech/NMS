//! Pembaruan dari web: hak akses, isi permintaan, dan pembacaan status dari server.

mod common;

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use common::{AnyResult, TestResult, app, app_with_updates};
use nms_api::users::Role;
use sqlx::PgPool;
use uuid::Uuid;

const PATH: &str = "/system/update";

struct Dir(PathBuf);

impl Dir {
    fn new() -> AnyResult<Self> {
        let dir = std::env::temp_dir().join(format!("nms-update-{}", Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("request"))?;
        std::fs::create_dir_all(dir.join("status"))?;
        Ok(Self(dir))
    }
    fn status(&self, name: &str, text: &str) -> std::io::Result<()> {
        std::fs::write(self.0.join("status").join(name), text)
    }
    fn requested(&self, name: &str) -> PathBuf {
        self.0.join("request").join(name)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all::<&Path>(&self.0);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_admins_may_update(db: PgPool) -> TestResult {
    let dir = Dir::new()?;
    dir.status("deployed", "aaa\n")?;
    let app = app_with_updates(db, Some(dir.0.clone()))?;
    let operator = app.token("operator", Role::Operator).await?;
    let viewer = app.token("viewer", Role::Viewer).await?;
    for (token, status) in [("", 401), (&operator, 403), (&viewer, 403)] {
        for (method, path) in [
            ("GET", PATH.to_owned()),
            ("POST", PATH.to_owned()),
            ("POST", format!("{PATH}/check")),
        ] {
            let reply = app.call(method, &path, token, None).await?;
            assert_eq!(reply.status.as_u16(), status, "{method} {path}");
        }
    }
    assert!(!dir.requested("update").exists());
    assert!(!dir.requested("check").exists());
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_update_is_requested_once_and_followed(db: PgPool) -> TestResult {
    let dir = Dir::new()?;
    let app = app_with_updates(db, Some(dir.0.clone()))?;
    let admin = app.token("admin", Role::Admin).await?;

    // Server belum menjalankan deploy.sh yang mengenal fitur ini.
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert_eq!(reply.json["available"], false);
    let reply = app.call("POST", PATH, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);

    dir.status("deployed", "aaa\n")?;
    dir.status("check", "latest=bbb\nchecked_at=1700000000\nerror=\n")?;
    dir.status("commits", "bbb\t1700000000\tPerbaiki <b>\tgrafik\n")?;
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert_eq!(reply.json["available"], true);
    assert_eq!(reply.json["current"], "aaa");
    assert_eq!(reply.json["latest"], "bbb");
    assert_eq!(reply.json["check_error"], serde_json::Value::Null);
    assert_eq!(reply.json["commits"][0]["subject"], "Perbaiki <b>\tgrafik");
    assert_eq!(reply.json["requested_at"], serde_json::Value::Null);
    assert_eq!(reply.json["building"], serde_json::Value::Null);
    // Server yang belum menulis nomor versi tetap terbaca.
    assert_eq!(reply.json["latest_version"], serde_json::Value::Null);
    dir.status("versions", "bbb\tv1.0.0\n")?;
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert_eq!(reply.json["current_version"], serde_json::Value::Null);
    assert_eq!(reply.json["latest_version"], "v1.0.0");
    assert_eq!(reply.json["commits"][0]["version"], "v1.0.0");

    dir.status(
        "check",
        "latest=bbb\nbuilding=v1.0.1\nchecked_at=1700000000\nerror=\n",
    )?;
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert_eq!(reply.json["building"], "v1.0.1");
    assert_eq!(reply.json["latest"], "bbb");

    let reply = app.call("POST", PATH, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text);
    assert_eq!(std::fs::read(dir.requested("update"))?, b"");
    let reply = app.call("POST", PATH, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert!(reply.json["requested_at"].is_string());

    std::fs::remove_file(dir.requested("update"))?;
    dir.status(
        "run",
        "state=running\nstarted_at=1700000000\nfinished_at=\n",
    )?;
    dir.status(
        "log",
        "\n==> Mengambil kode terbaru\n\n==> Membangun\n#1 x\n",
    )?;
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert_eq!(reply.json["run"]["state"], "running");
    assert_eq!(reply.json["run"]["step"], "Membangun");
    assert_eq!(reply.json["run"]["log"], serde_json::json!([]));
    let reply = app.call("POST", PATH, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);

    dir.status(
        "run",
        "state=failed\nstarted_at=1700000000\nfinished_at=1700000100\n",
    )?;
    dir.status("log", "==> Membangun\n#1 x\n\nGAGAL: build gagal.\n")?;
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert_eq!(reply.json["run"]["error"], "build gagal.");
    assert_eq!(reply.json["run"]["log"].as_array().map(Vec::len), Some(3));
    // Setelah gagal boleh dicoba lagi.
    let reply = app.call("POST", PATH, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn without_a_directory_it_is_unavailable(db: PgPool) -> TestResult {
    let app = app(db)?;
    let admin = app.token("admin", Role::Admin).await?;
    let reply = app.call("GET", PATH, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json["available"], false);
    let reply = app.call("POST", PATH, &admin, None).await?;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    Ok(())
}
