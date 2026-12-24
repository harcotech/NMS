//! Hash password Argon2id. Pekerjaannya berat, jadi dijalankan di thread terpisah
//! dan jumlahnya dibatasi agar banjir login tidak menghabiskan memori.

use std::sync::Arc;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, Serializer};
use tokio::sync::Semaphore;
use validator::ValidationError;

use crate::error::{ApiError, ApiResult};

/// Password baru dari input. `validator` menyalin nilai yang gagal ke objek error lewat
/// `Serialize`, jadi bentuk serialisasinya selalu disamarkan.
#[derive(Deserialize)]
pub struct NewPassword(pub SecretString);

impl Serialize for NewPassword {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("[disamarkan]")
    }
}

const MAX_PARALLEL: usize = 4;

#[derive(Clone)]
pub struct Passwords {
    slots: Arc<Semaphore>,
    /// Diverifikasi saat user tidak ada, supaya waktu respons tidak membocorkan username.
    decoy: Arc<str>,
}

fn hash_now(password: &SecretString) -> Result<String, argon2::password_hash::Error> {
    Argon2::default()
        .hash_password(password.expose_secret().as_bytes())
        .map(|hash| hash.to_string())
}

impl Passwords {
    pub fn new() -> Result<Self, argon2::password_hash::Error> {
        Ok(Self {
            slots: Arc::new(Semaphore::new(MAX_PARALLEL)),
            decoy: hash_now(&"bukan password siapa pun".into())?.into(),
        })
    }

    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> ApiResult<T> {
        let permit = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .map_err(ApiError::internal)?;
        tokio::task::spawn_blocking(move || {
            // Slot ditahan sampai pekerjaan selesai, meski kliennya sudah pergi.
            let _permit = permit;
            work()
        })
        .await
        .map_err(ApiError::internal)
    }

    pub async fn hash(&self, password: SecretString) -> ApiResult<String> {
        self.run(move || hash_now(&password))
            .await?
            .map_err(ApiError::internal)
    }

    pub async fn verify(&self, password: SecretString, stored: Option<String>) -> ApiResult<bool> {
        let decoy = Arc::clone(&self.decoy);
        self.run(move || {
            let hash = PasswordHash::new(stored.as_deref().unwrap_or(&decoy))?;
            let matches = Argon2::default()
                .verify_password(password.expose_secret().as_bytes(), &hash)
                .is_ok();
            Ok::<_, argon2::password_hash::phc::Error>(matches && stored.is_some())
        })
        .await?
        .map_err(ApiError::internal)
    }
}

pub fn check_strength(password: &NewPassword) -> Result<(), ValidationError> {
    let length = password.0.expose_secret().chars().count();
    if (12..=128).contains(&length) {
        Ok(())
    } else {
        Err(ValidationError::new("password").with_message("harus 12 sampai 128 karakter".into()))
    }
}
