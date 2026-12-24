//! Kredensial SNMP perangkat di database, selalu terenkripsi.

use secrecy::SecretString;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::AppError;
use crate::crypto::{CryptoError, SecretCipher};
use crate::snmp::{AuthProtocol, Credentials, Key, PrivProtocol, SecurityLevel, V3Security};

#[derive(Default, sqlx::FromRow)]
struct Row {
    community_enc: Option<Vec<u8>>,
    v3_username: Option<String>,
    v3_security_level: Option<SecurityLevel>,
    v3_auth_protocol: Option<AuthProtocol>,
    v3_auth_key_enc: Option<Vec<u8>>,
    v3_priv_protocol: Option<PrivProtocol>,
    v3_priv_key_enc: Option<Vec<u8>>,
}

/// Konteks enkripsi mengikat ciphertext ke perangkat dan kolomnya.
fn context(device: Uuid, column: &str) -> String {
    format!("{device}:{column}")
}

fn seal(cipher: &SecretCipher, device: Uuid, value: &Credentials) -> Result<Row, CryptoError> {
    let encrypt =
        |secret: &SecretString, column| cipher.encrypt(secret, &context(device, column)).map(Some);
    let mut row = Row::default();
    match value {
        Credentials::V2c { community } => row.community_enc = encrypt(community, "community")?,
        Credentials::V3 { username, security } => {
            row.v3_username = Some(username.clone());
            let (level, auth, privacy) = match security {
                V3Security::NoAuthNoPriv => (SecurityLevel::NoAuthNoPriv, None, None),
                V3Security::AuthNoPriv(auth) => (SecurityLevel::AuthNoPriv, Some(auth), None),
                V3Security::AuthPriv(auth, privacy) => {
                    (SecurityLevel::AuthPriv, Some(auth), Some(privacy))
                }
            };
            row.v3_security_level = Some(level);
            if let Some(key) = auth {
                row.v3_auth_protocol = Some(key.protocol);
                row.v3_auth_key_enc = encrypt(&key.password, "auth")?;
            }
            if let Some(key) = privacy {
                row.v3_priv_protocol = Some(key.protocol);
                row.v3_priv_key_enc = encrypt(&key.password, "priv")?;
            }
        }
    }
    Ok(row)
}

fn open(cipher: &SecretCipher, device: Uuid, row: Row) -> Result<Credentials, AppError> {
    let decrypt = |stored: &[u8], column| {
        cipher
            .decrypt(stored, &context(device, column))
            .map_err(AppError::from)
    };
    if let Some(stored) = row.community_enc {
        let community = decrypt(&stored, "community")?;
        return Ok(Credentials::V2c { community });
    }
    let auth = match (row.v3_auth_protocol, row.v3_auth_key_enc) {
        (Some(protocol), Some(stored)) => Some(Key {
            protocol,
            password: decrypt(&stored, "auth")?,
        }),
        _ => None,
    };
    let privacy = match (row.v3_priv_protocol, row.v3_priv_key_enc) {
        (Some(protocol), Some(stored)) => Some(Key {
            protocol,
            password: decrypt(&stored, "priv")?,
        }),
        _ => None,
    };
    let security = match (row.v3_security_level, auth, privacy) {
        (Some(SecurityLevel::NoAuthNoPriv), None, None) => V3Security::NoAuthNoPriv,
        (Some(SecurityLevel::AuthNoPriv), Some(auth), None) => V3Security::AuthNoPriv(auth),
        (Some(SecurityLevel::AuthPriv), Some(auth), Some(privacy)) => {
            V3Security::AuthPriv(auth, privacy)
        }
        _ => {
            return Err(AppError::Inconsistent(
                "baris kredensial SNMP tidak konsisten",
            ));
        }
    };
    let username = row
        .v3_username
        .ok_or_else(|| AppError::Inconsistent("baris kredensial SNMP tanpa username"))?;
    Ok(Credentials::V3 { username, security })
}

/// Ganti seluruh kredensial perangkat.
pub async fn store(
    tx: &mut PgConnection,
    cipher: &SecretCipher,
    device: Uuid,
    credentials: &Credentials,
) -> Result<(), AppError> {
    let row = seal(cipher, device, credentials)?;
    sqlx::query(
        "INSERT INTO device_snmp_credentials
             (device_id, community_enc, v3_username, v3_security_level,
              v3_auth_protocol, v3_auth_key_enc, v3_priv_protocol, v3_priv_key_enc)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (device_id) DO UPDATE SET
             community_enc = excluded.community_enc,
             v3_username = excluded.v3_username,
             v3_security_level = excluded.v3_security_level,
             v3_auth_protocol = excluded.v3_auth_protocol,
             v3_auth_key_enc = excluded.v3_auth_key_enc,
             v3_priv_protocol = excluded.v3_priv_protocol,
             v3_priv_key_enc = excluded.v3_priv_key_enc",
    )
    .bind(device)
    .bind(row.community_enc)
    .bind(row.v3_username)
    .bind(row.v3_security_level)
    .bind(row.v3_auth_protocol)
    .bind(row.v3_auth_key_enc)
    .bind(row.v3_priv_protocol)
    .bind(row.v3_priv_key_enc)
    .execute(tx)
    .await?;
    Ok(())
}

pub async fn load(
    db: &sqlx::PgPool,
    cipher: &SecretCipher,
    device: Uuid,
) -> Result<Credentials, AppError> {
    let row: Row = sqlx::query_as(
        "SELECT community_enc, v3_username, v3_security_level,
                v3_auth_protocol, v3_auth_key_enc, v3_priv_protocol, v3_priv_key_enc
         FROM device_snmp_credentials WHERE device_id = $1",
    )
    .bind(device)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::Inconsistent("perangkat tanpa kredensial SNMP"))?;
    open(cipher, device, row)
}
