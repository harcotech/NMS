//! Enkripsi kredensial SNMP dan token kanal notifikasi dengan AES-256-GCM.
//!
//! Format tersimpan: `versi (1 byte) || nonce (12 byte) || ciphertext + tag`.
//! Nonce acak disimpan bersama tiap nilai, jadi tidak butuh kolom terpisah.

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroizing;

const VERSION: u8 = 1;
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    #[error("SNMP_CRYPTO_KEY harus base64 dari tepat 32 byte")]
    InvalidKey,
    #[error("enkripsi gagal")]
    Encrypt,
    #[error("data terenkripsi rusak, bukan milik konteks ini, atau kuncinya berbeda")]
    Decrypt,
}

#[derive(Clone)]
pub struct SecretCipher(Aes256Gcm);

impl SecretCipher {
    pub fn from_base64(key: &SecretString) -> Result<Self, CryptoError> {
        let bytes = Zeroizing::new(
            STANDARD
                .decode(key.expose_secret().trim())
                .map_err(|_| CryptoError::InvalidKey)?,
        );
        if bytes.len() != KEY_LEN {
            return Err(CryptoError::InvalidKey);
        }
        Aes256Gcm::new_from_slice(&bytes)
            .map(Self)
            .map_err(|_| CryptoError::InvalidKey)
    }

    /// `context` mengikat hasil ke pemiliknya, mis. `"{device_id}:community"`,
    /// sehingga ciphertext tidak bisa dipindah ke baris atau kolom lain.
    pub fn encrypt(&self, plaintext: &SecretString, context: &str) -> Result<Vec<u8>, CryptoError> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let payload = Payload {
            msg: plaintext.expose_secret().as_bytes(),
            aad: context.as_bytes(),
        };
        let sealed = self
            .0
            .encrypt(&nonce, payload)
            .map_err(|_| CryptoError::Encrypt)?;
        let mut out = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
        out.push(VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    pub fn decrypt(&self, stored: &[u8], context: &str) -> Result<SecretString, CryptoError> {
        let (version, rest) = stored.split_first().ok_or(CryptoError::Decrypt)?;
        if *version != VERSION || rest.len() < NONCE_LEN {
            return Err(CryptoError::Decrypt);
        }
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        let payload = Payload {
            msg: sealed,
            aad: context.as_bytes(),
        };
        let plain = Zeroizing::new(
            self.0
                .decrypt(Nonce::from_slice(nonce), payload)
                .map_err(|_| CryptoError::Decrypt)?,
        );
        std::str::from_utf8(&plain)
            .map(SecretString::from)
            .map_err(|_| CryptoError::Decrypt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher(fill: u8) -> Result<SecretCipher, CryptoError> {
        SecretCipher::from_base64(&STANDARD.encode([fill; KEY_LEN]).into())
    }

    #[test]
    fn round_trip() -> Result<(), CryptoError> {
        let cipher = cipher(1)?;
        for text in ["", "public", "sandi-ünïcode-🔑"] {
            let stored = cipher.encrypt(&text.into(), "dev:community")?;
            assert_eq!(
                cipher.decrypt(&stored, "dev:community")?.expose_secret(),
                text
            );
        }
        Ok(())
    }

    #[test]
    fn nonce_is_unique_and_plaintext_is_hidden() -> Result<(), CryptoError> {
        let cipher = cipher(1)?;
        let mut nonces = std::collections::HashSet::new();
        for _ in 0..1000 {
            let stored = cipher.encrypt(&"public".into(), "c")?;
            assert!(!stored.windows(6).any(|w| w == b"public"));
            assert!(nonces.insert(stored[1..=NONCE_LEN].to_vec()));
        }
        Ok(())
    }

    #[test]
    fn wrong_key_or_context_fails() -> Result<(), CryptoError> {
        let stored = cipher(1)?.encrypt(&"public".into(), "dev-a:community")?;
        for (key, context) in [(2, "dev-a:community"), (1, "dev-b:community")] {
            let result = cipher(key)?.decrypt(&stored, context);
            assert_eq!(result.err(), Some(CryptoError::Decrypt));
        }
        Ok(())
    }

    #[test]
    fn damaged_input_fails_without_panic() -> Result<(), CryptoError> {
        let cipher = cipher(1)?;
        let stored = cipher.encrypt(&"public".into(), "c")?;
        for len in 0..stored.len() {
            assert!(cipher.decrypt(&stored[..len], "c").is_err());
        }
        for i in 0..stored.len() {
            let mut broken = stored.clone();
            broken[i] ^= 1;
            assert!(cipher.decrypt(&broken, "c").is_err());
        }
        Ok(())
    }

    #[test]
    fn invalid_keys_are_rejected() {
        for key in ["", "bukan base64!", "cGVuZGVr"] {
            let result = SecretCipher::from_base64(&key.into());
            assert_eq!(result.err(), Some(CryptoError::InvalidKey));
        }
    }
}
