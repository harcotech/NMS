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

/// Siapkan partisi `device_logs` untuk hari-hari berikutnya dan buang yang melewati retensi.
/// Panggil saat start dan minimal sekali sehari. Mengembalikan jumlah partisi yang dibuang.
pub async fn maintain_device_logs(pool: &PgPool, retention_days: u16) -> Result<i32, AppError> {
    sqlx::query_scalar("SELECT maintain_device_logs($1)")
        .bind(i32::from(retention_days))
        .fetch_one(pool)
        .await
        .map_err(Into::into)
}

/// Buang log tertua sampai ukurannya tidak melebihi batas. Mengembalikan jumlah hari yang dibuang dan ukuran
/// sekarang, yang masih bisa di atas batas bila log hari ini saja sudah melebihinya.
pub async fn limit_device_logs(pool: &PgPool, max_bytes: i64) -> Result<(i32, i64), AppError> {
    sqlx::query_as("SELECT dropped, used FROM limit_device_logs($1)")
        .bind(max_bytes)
        .fetch_one(pool)
        .await
        .map_err(Into::into)
}

/// Cek DB bisa menjawab query dalam batas waktu.
pub async fn ping(pool: &PgPool, limit: Duration) -> Result<(), AppError> {
    tokio::time::timeout(limit, sqlx::query("SELECT 1").execute(pool))
        .await
        .map_err(|_| sqlx::Error::PoolTimedOut)??;
    Ok(())
}
