//! `nms-api`: jalankan server.
//! `nms-api migrate`: terapkan migrasi lalu keluar.
//! `nms-api create-admin USERNAME EMAIL`: buat admin; password diminta lewat terminal.

use std::io::IsTerminal;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use nms_api::auth::AuthKeys;
use nms_api::error::ApiError;
use nms_api::limit::Limits;
use nms_api::password::{NewPassword, Passwords};
use nms_api::users::{self, NewUser, Role};
use nms_api::ws::{self, Hub};
use nms_api::{AppState, cors, router};
use nms_shared::config::{ApiConfig, DatabaseConfig, load_dotenv};
use nms_shared::{db, shutdown, telemetry};
use validator::Validate;

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> AnyResult<()> {
    load_dotenv()?;
    telemetry::init()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => serve().await,
        ["migrate"] => {
            db::migrate(&db::pool(DatabaseConfig::load()?)).await?;
            tracing::info!("migrasi selesai");
            Ok(())
        }
        ["create-admin", username, email] => create_admin(username, email).await,
        _ => Err("argumen: (kosong) | migrate | create-admin USERNAME EMAIL".into()),
    }
}

async fn serve() -> AnyResult<()> {
    let config = ApiConfig::load()?;
    let state = AppState {
        db: db::pool(config.common.database),
        cipher: config.common.cipher,
        auth: Arc::new(AuthKeys::new(config.auth)?),
        passwords: Passwords::new().map_err(|e| e.to_string())?,
        hub: Arc::new(Hub::default()),
        limits: Arc::new(Limits::new(config.trust_proxy)),
        timezone: config.common.timezone,
        update_dir: config.update_dir,
    };
    let hub = Arc::clone(&state.hub);
    let listener_task = tokio::spawn(ws::listen(state.db.clone(), Arc::clone(&hub)));
    let app = router(state, cors(&config.cors_origins)?)
        .into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind(config.bind_addr).await?;
    tracing::info!(addr = %listener.local_addr()?, "API berjalan");
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            match shutdown::signal().await {
                Ok(()) => tracing::info!("menutup API"),
                Err(error) => tracing::error!(%error, "gagal memasang sinyal; API ditutup"),
            }
            // Koneksi WebSocket tidak pernah selesai sendiri.
            hub.close();
        })
        .await?;
    listener_task.abort();
    Ok(())
}

async fn create_admin(username: &str, email: &str) -> AnyResult<()> {
    // Password tidak diterima sebagai argumen karena akan tersimpan di riwayat shell.
    let password = if std::io::stdin().is_terminal() {
        let first = rpassword::prompt_password("Password (minimal 12 karakter): ")?;
        if rpassword::prompt_password("Ulangi password: ")? != first {
            return Err("password tidak sama".into());
        }
        first
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_owned()
    };
    let input = NewUser {
        username: username.into(),
        email: email.into(),
        password: NewPassword(password.into()),
        role: Role::Admin,
    };
    input.validate()?;
    let passwords = Passwords::new().map_err(|e| e.to_string())?;
    let user = users::insert(&db::pool(DatabaseConfig::load()?), &passwords, input)
        .await
        .map_err(|e| match e {
            ApiError::Conflict(message) => message.to_owned(),
            other => format!("{other:?}"),
        })?;
    println!("Admin {} dibuat.", user.username);
    Ok(())
}
