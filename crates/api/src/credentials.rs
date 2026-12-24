//! Input kredensial SNMP dari klien beserta validasinya.

use nms_shared::snmp::{AuthProtocol, Credentials, Key, PrivProtocol, V3Security};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use crate::error::{ApiError, Fields};

/// `{"version": "v2c", "community": ...}` atau
/// `{"version": "v3", "username": ..., "auth": {...}, "privacy": {...}}`.
/// Tingkat keamanan v3 mengikuti bagian yang diisi.
#[derive(Deserialize)]
#[serde(tag = "version", rename_all = "lowercase", deny_unknown_fields)]
pub enum CredentialsInput {
    V2c {
        community: SecretString,
    },
    V3 {
        username: String,
        auth: Option<KeyInput<AuthProtocol>>,
        privacy: Option<KeyInput<PrivProtocol>>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyInput<P> {
    protocol: P,
    password: SecretString,
}

impl<P> From<KeyInput<P>> for Key<P> {
    fn from(input: KeyInput<P>) -> Self {
        Self {
            protocol: input.protocol,
            password: input.password,
        }
    }
}

impl TryFrom<CredentialsInput> for Credentials {
    type Error = ApiError;

    fn try_from(input: CredentialsInput) -> Result<Self, ApiError> {
        let mut errors = Fields::new();
        let mut check = |name: &str, length: usize, min: usize, max: usize| {
            if !(min..=max).contains(&length) {
                let message = format!("harus {min} sampai {max} karakter");
                errors.insert(format!("snmp.{name}"), message);
            }
        };
        let credentials = match input {
            CredentialsInput::V2c { community } => {
                check("community", community.expose_secret().len(), 1, 255);
                Self::V2c { community }
            }
            CredentialsInput::V3 {
                username,
                auth,
                privacy,
            } => {
                check("username", username.len(), 1, 32);
                if let Some(key) = &auth {
                    // RFC 3414 mewajibkan minimal 8.
                    check("auth.password", key.password.expose_secret().len(), 8, 255);
                }
                if let Some(key) = &privacy {
                    check(
                        "privacy.password",
                        key.password.expose_secret().len(),
                        8,
                        255,
                    );
                }
                let security = match (auth, privacy) {
                    (None, None) => V3Security::NoAuthNoPriv,
                    (Some(auth), None) => V3Security::AuthNoPriv(auth.into()),
                    (Some(auth), Some(privacy)) => {
                        V3Security::AuthPriv(auth.into(), privacy.into())
                    }
                    (None, Some(_)) => {
                        return Err(ApiError::field("snmp.auth", "wajib bila privacy diisi"));
                    }
                };
                Self::V3 { username, security }
            }
        };
        if errors.is_empty() {
            Ok(credentials)
        } else {
            Err(ApiError::Validation(errors))
        }
    }
}
