//! Setiap skenario dijalankan sebagai test terpisah untuk kedua library.
//! Runtime `#[tokio::test]` satu thread, jadi pemblokiran akan terlihat.

use snmp_spike::client::Lib;
use snmp_spike::scenarios as s;

macro_rules! scenarios {
    ($($name:ident),+ $(,)?) => {
        mod snmp2 {
            $(#[tokio::test]
            async fn $name() -> Result<(), snmp_spike::BoxError> {
                super::s::$name(super::Lib::Snmp2).await.map(drop)
            })+
        }
        mod async_snmp {
            $(#[tokio::test]
            async fn $name() -> Result<(), snmp_spike::BoxError> {
                super::s::$name(super::Lib::AsyncSnmp).await.map(drop)
            })+
        }
    };
}

scenarios!(
    v2c_get,
    v2c_getbulk,
    v2c_walk,
    v2c_wrong_community,
    v3_auth_priv,
    v3_wrong_password,
    v3_device_reboot,
    timeout_unreachable,
    late_reply,
    waiting_does_not_block,
    dead_device_is_isolated,
    v3_key_derivation_cost,
);

#[tokio::test]
async fn async_snmp_keeps_unknown_types() -> Result<(), snmp_spike::BoxError> {
    s::unknown_type_in_walk(Lib::AsyncSnmp).await.map(drop)
}

/// Batasan `snmp2` 0.5.3 yang diketahui. Jika test ini gagal setelah upgrade,
/// batasannya sudah diperbaiki dan laporan Phase 0 perlu ditinjau ulang.
#[tokio::test]
async fn snmp2_known_limitations() -> Result<(), snmp_spike::BoxError> {
    s::snmp2_raw_desync().await?;
    let walk = s::unknown_type_in_walk(Lib::Snmp2).await;
    assert!(walk.is_err(), "UInteger32 kini terbaca: {walk:?}");
    Ok(())
}
