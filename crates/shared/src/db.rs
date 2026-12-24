use std::time::Duration;

use sqlx::PgPool;
use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;

use crate::AppError;
use crate::config::DatabaseConfig;

/// Migrasi ditanam ke binary saat kompilasi.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// Pool tanpa koneksi awal: proses tetap hidup dan melapor bila DB sedang mati.
pub fn pool(config: DatabaseConfig) -> PgPool {
    PgPoolOptions::new()
        .max_connections(config.max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect_lazy_with(config.options)
}

pub async fn migrate(pool: &PgPool) -> Result<(), AppError> {
    MIGRATOR.run(pool).await.map_err(Into::into)
}

/// Cek DB bisa menjawab query dalam batas waktu.
pub async fn ping(pool: &PgPool, limit: Duration) -> Result<(), AppError> {
    tokio::time::timeout(limit, sqlx::query("SELECT 1").execute(pool))
        .await
        .map_err(|_| sqlx::Error::PoolTimedOut)??;
    Ok(())
}
