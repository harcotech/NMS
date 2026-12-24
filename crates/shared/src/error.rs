use crate::crypto::CryptoError;

/// Error startup dan infrastruktur. Pesannya tidak pernah memuat nilai rahasia.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("konfigurasi: {name} {reason}")]
    Config { name: &'static str, reason: String },
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    #[error("migrasi database: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("kripto: {0}")]
    Crypto(#[from] CryptoError),
    #[error("data tidak konsisten: {0}")]
    Inconsistent(&'static str),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
}
