//! Mematikan port MikroTik sementara supaya jalurnya aman diukur dengan OTDR.
//!
//! RouterOS sendiri yang menyalakan port itu lagi setelah `MINUTES`, jadi port tetap kembali walau NMS mati
//! atau perangkatnya hanya terjangkau lewat port itu. Akun SNMP-nya hanya bisa menjalankan skrip di `commands`:
//! port tanpa skrip, reboot, dan nama router ditolak RouterOS lewat `denied-oids`.
//! Diuji di RouterOS 7.25.3.

use std::fmt::Write;
use std::net::Ipv4Addr;

use secrecy::{ExposeSecret, SecretString};
use sqlx::PgPool;
use uuid::Uuid;

use crate::AppError;
use crate::crypto::{CryptoError, SecretCipher};
use crate::snmp::{AuthProtocol, Credentials, Key, PrivProtocol, V3Security};
use crate::vpn;

/// `NOTIFY` berisi id `otdr_cuts` yang punya perintah.
pub const CHANNEL: &str = "nms_otdr";
pub const MINUTES: i32 = 60;
const USER: &str = "nms-otdr";

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Command {
    Off,
    On,
}

impl Command {
    /// Nama skripnya di RouterOS.
    pub fn script(self, if_index: i32) -> String {
        let action = match self {
            Self::Off => "off",
            Self::On => "on",
        };
        format!("nms-otdr-{action}-{if_index}")
    }
}

pub struct Keys {
    auth: SecretString,
    privacy: SecretString,
}

impl Keys {
    pub fn generate() -> Self {
        Self {
            auth: vpn::generate_preshared(),
            privacy: vpn::generate_preshared(),
        }
    }

    /// (`auth_key_enc`, `priv_key_enc`)
    pub fn seal(
        &self,
        cipher: &SecretCipher,
        device: Uuid,
    ) -> Result<(Vec<u8>, Vec<u8>), CryptoError> {
        Ok((
            cipher.encrypt(&self.auth, &context(device, "auth"))?,
            cipher.encrypt(&self.privacy, &context(device, "priv"))?,
        ))
    }

    /// `None` bila OTDR belum diatur untuk perangkat ini.
    pub async fn load(
        db: &PgPool,
        cipher: &SecretCipher,
        device: Uuid,
    ) -> Result<Option<Self>, AppError> {
        let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT auth_key_enc, priv_key_enc FROM otdr_devices WHERE device_id = $1",
        )
        .bind(device)
        .fetch_optional(db)
        .await?;
        let Some((auth, privacy)) = row else {
            return Ok(None);
        };
        Ok(Some(Self {
            auth: cipher.decrypt(&auth, &context(device, "auth"))?,
            privacy: cipher.decrypt(&privacy, &context(device, "priv"))?,
        }))
    }

    pub fn credentials(self) -> Credentials {
        Credentials::V3 {
            username: USER.into(),
            security: V3Security::AuthPriv(
                Key {
                    protocol: AuthProtocol::Sha1,
                    password: self.auth,
                },
                Key {
                    protocol: PrivProtocol::Aes128,
                    password: self.privacy,
                },
            ),
        }
    }
}

/// Mengikat ciphertext ke perangkat dan kolomnya.
fn context(device: Uuid, column: &str) -> String {
    format!("otdr:{device}:{column}")
}

/// Hapus pemasangan sebelumnya. Port yang sedang dimatikan dinyalakan dulu, karena penyala otomatisnya ikut terhapus.
pub const REMOVE: &str = r#":foreach s in=[/system scheduler find where name~"^nms-otdr-" disabled=no] do={/system script run [/system scheduler get $s name]}
/system scheduler remove [find where name~"^nms-otdr-"]
/system script remove [find where name~"^nms-otdr-"]
/snmp community remove [find where name=nms-otdr]
"#;

/// Perintah terminal RouterOS 7. `nms` alamat NMS yang dilihat router, `ports` ifIndex port yang boleh dimatikan.
pub fn commands(
    nms: Ipv4Addr,
    keys: &Keys,
    ports: &[i32],
) -> Result<SecretString, std::fmt::Error> {
    let mut out = String::new();
    writeln!(out, "# NMS - OTDR (RouterOS 7)")?;
    writeln!(out, "# RAHASIA: berisi kata sandi. Jangan dibagikan.")?;
    out.push_str(REMOVE);
    writeln!(
        out,
        "/snmp community add name={USER} addresses={nms}/32 security=private authentication-protocol=SHA1 authentication-password=\"{}\" encryption-protocol=AES encryption-password=\"{}\" read-access=yes write-access=no comment=\"NMS OTDR\"",
        keys.auth.expose_secret(),
        keys.privacy.expose_secret(),
    )?;
    writeln!(
        out,
        "# Izin tulis hanya untuk skrip di bawah. Bila baris ini ditolak, RouterOS-nya perlu diperbarui."
    )?;
    // Satu perintah: tanpa `denied-oids`, izin tulisnya tidak pernah menyala. Yang ditolak: reboot, nama router,
    // dan ifAdminStatus, yang di RouterOS bisa mematikan port mana pun tanpa penyala otomatis.
    writeln!(
        out,
        "/snmp community set [find where name={USER}] write-access=yes denied-oids=1.3.6.1.4.1.14988.1.1.7,1.3.6.1.2.1.1.5,1.3.6.1.2.1.2.2.1.7"
    )?;
    for port in ports {
        let (on, off) = (Command::On.script(*port), Command::Off.script(*port));
        // ifIndex di RouterOS sama dengan nomor internal interface, yang ditulis heksadesimal.
        let id = format!("*{port:X}");
        writeln!(
            out,
            "/system scheduler add name={on} disabled=yes interval={MINUTES}m policy=read,write on-event={on}"
        )?;
        writeln!(
            out,
            r#"/system script add name={on} policy=read,write source="/interface enable {id}; /system scheduler disable {on}; :log warning (\"NMS OTDR: \" . [/interface get {id} name] . \" dinyalakan\")""#
        )?;
        // Penyala otomatis dipasang dulu: bila gagal, skripnya berhenti dan port tidak jadi mati.
        writeln!(
            out,
            r#"/system script add name={off} policy=read,write source="/system scheduler set {on} start-date=[/system clock get date] start-time=[/system clock get time] interval={MINUTES}m disabled=no; /interface disable {id}; :log warning (\"NMS OTDR: \" . [/interface get {id} name] . \" dimatikan {MINUTES} menit\")""#
        )?;
    }
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_only_open_the_chosen_ports() -> Result<(), std::fmt::Error> {
        let keys = Keys {
            auth: "a-uji".into(),
            privacy: "p-uji".into(),
        };
        let text = commands(Ipv4Addr::new(10, 99, 10, 1), &keys, &[3, 26])?;
        let text = text.expose_secret();
        assert!(text.contains("addresses=10.99.10.1/32"));
        assert!(text.contains("write-access=no") && text.contains("write-access=yes denied-oids="));
        assert!(text.contains("name=nms-otdr-off-26") && text.contains("/interface disable *1A;"));
        assert!(text.contains("/interface enable *3;"));
        assert_eq!(text.matches("/system script add").count(), 4);
        // Penyala otomatis harus terpasang sebelum portnya mati.
        for line in text.lines().filter(|l| l.contains("nms-otdr-off-")) {
            assert!(line.find("scheduler set") < line.find("interface disable"));
        }
        Ok(())
    }
}
