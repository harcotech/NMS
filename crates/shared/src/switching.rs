//! Mematikan dan menyalakan port switch lewat SSH. API menyimpan login dan pilihan port; worker yang masuk ke
//! perangkatnya, karena hanya worker yang ada di jaringan VPN.

use std::fmt::Write;
use std::net::Ipv4Addr;

use ipnet::IpNet;
use uuid::Uuid;

/// `NOTIFY` berisi id `port_cuts` yang punya perintah.
pub const COMMANDS: &str = "nms_port_commands";
/// `NOTIFY` berisi id perangkat yang login SSH-nya diminta diuji.
pub const TESTS: &str = "nms_ssh_tests";
/// Port menyala lagi sendiri setelah selama ini.
pub const MINUTES: i32 = 60;
pub const SSH_PORT: u16 = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Command {
    Off,
    On,
}

/// Mengikat password terenkripsi ke perangkatnya.
pub fn context(device: Uuid) -> String {
    format!("{device}:ssh")
}

/// Ditempel sekali di MikroTik site: izinkan SSH dari NMS ke router itu dan ke perangkat di belakangnya. Aturannya
/// harus di atas penolakan dari `vpn::SiteConfig::mikrotik`. Tidak berisi rahasia.
pub fn site_commands(nms: Ipv4Addr, subnets: &[IpNet]) -> Result<String, std::fmt::Error> {
    let mut out = String::from("/ip firewall filter remove [find where comment=\"NMS SSH\"]\n");
    let mut allow = |chain: &str, to: &str| {
        writeln!(
            out,
            "/ip firewall filter add chain={chain} action=accept in-interface=wg-nms src-address={nms}{to} \
             protocol=tcp dst-port={SSH_PORT} comment=\"NMS SSH\" \
             place-before=[find where chain={chain} and action=drop and in-interface=wg-nms]"
        )
    };
    allow("input", "")?;
    for net in subnets {
        allow("forward", &format!(" dst-address={net}"))?;
    }
    Ok(out)
}

/// Ditempel sekali di MikroTik yang portnya akan dikendalikan. Password sengaja tidak ditulis: RouterOS memintanya.
pub fn routeros_user_commands(nms: Ipv4Addr) -> String {
    format!(
        "/user group add name=nms policy=ssh,read,write comment=\"NMS\"\n\
         /ip service enable ssh\n\
         /user add name=nms group=nms address={nms}/32 comment=\"NMS\"\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_site_only_opens_ssh_for_the_nms() -> Result<(), Box<dyn std::error::Error>> {
        let nets = ["192.168.10.0/24".parse()?, "192.168.11.0/24".parse()?];
        let text = site_commands([10, 99, 10, 1].into(), &nets)?;
        let rules: Vec<_> = text.lines().filter(|l| l.contains(" add ")).collect();
        assert_eq!(rules.len(), 3);
        for rule in rules {
            assert!(rule.contains("src-address=10.99.10.1 ") && rule.contains("dst-port=22 "));
            assert!(rule.contains("place-before=[find where chain="), "{rule}");
        }
        assert!(text.contains("chain=forward action=accept in-interface=wg-nms src-address=10.99.10.1 dst-address=192.168.11.0/24 protocol=tcp"));
        Ok(())
    }
}
