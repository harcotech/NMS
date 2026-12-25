//! VPN WireGuard ke jaringan site: kunci, validasi jaringan, dan pembuatan config.
//!
//! Hanya `nms-vpn-gateway` yang memasang konfigurasinya ke kernel.

use std::fmt::Write;
use std::net::{IpAddr, Ipv4Addr};

use aes_gcm::aead::OsRng;
use aes_gcm::aead::rand_core::RngCore;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use curve25519_dalek::montgomery::MontgomeryPoint;
use ipnet::{IpNet, Ipv4Net};
use secrecy::{ExposeSecret, SecretString};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::AppError;
use crate::crypto::{CryptoError, SecretCipher};

/// Site mengirim tanda hidup tiap 25 detik dan bertukar kunci tiap dua menit.
pub const CONNECTED_WITHIN_SECS: i64 = 180;
const MIN_PREFIX: u8 = 8;

/// Kolom rahasia; ciphertext terikat ke baris dan kolomnya.
#[derive(Clone, Copy)]
pub enum Field {
    ServerKey,
    ClientKey(Uuid),
    Preshared(Uuid),
}

impl Field {
    fn context(self) -> String {
        match self {
            Self::ServerKey => "vpn_server:private_key".into(),
            Self::ClientKey(id) => format!("{id}:client_private_key"),
            Self::Preshared(id) => format!("{id}:preshared_key"),
        }
    }

    pub fn seal(self, cipher: &SecretCipher, key: &SecretString) -> Result<Vec<u8>, CryptoError> {
        cipher.encrypt(key, &self.context())
    }

    pub fn open(self, cipher: &SecretCipher, stored: &[u8]) -> Result<SecretString, CryptoError> {
        cipher.decrypt(stored, &self.context())
    }
}

pub struct KeyPair {
    pub public: String,
    pub private: SecretString,
}

fn random() -> Zeroizing<[u8; 32]> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(bytes.as_mut());
    bytes
}

pub fn generate_keys() -> KeyPair {
    let mut private = random();
    // Bentuk baku kunci X25519, sama dengan `wg genkey`.
    private[0] &= 248;
    private[31] = (private[31] & 127) | 64;
    let public = MontgomeryPoint::mul_base_clamped(*private);
    KeyPair {
        public: STANDARD.encode(public.as_bytes()),
        private: STANDARD.encode(private.as_ref()).into(),
    }
}

pub fn generate_preshared() -> SecretString {
    STANDARD.encode(random().as_ref()).into()
}

/// Kunci publik ikut masuk ke config, jadi bentuknya harus persis.
pub fn is_public_key(raw: &str) -> bool {
    raw.len() == 44
        && STANDARD
            .decode(raw)
            .is_ok_and(|key| key.len() == 32 && key.iter().any(|b| *b != 0))
}

/// Nama ikut tertulis di config RouterOS; karakter lain bisa menjadi perintah di sana.
pub fn is_site_name(raw: &str) -> bool {
    (1..=64).contains(&raw.chars().count())
        && raw.trim() == raw
        && raw
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
}

/// Alamat publik server: IPv4 atau nama domain.
pub fn is_endpoint_host(raw: &str) -> bool {
    if let Ok(ip) = raw.parse::<Ipv4Addr>() {
        return !(ip.is_unspecified()
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_multicast()
            || ip.is_broadcast());
    }
    raw.len() <= 253
        && !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && raw.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

pub fn overlaps(a: &IpNet, b: &IpNet) -> bool {
    a.contains(&b.network()) || b.contains(&a.network())
}

/// Periksa jaringan satu site. `taken` berisi jaringan lain beserta pemiliknya.
pub fn parse_subnets(raw: &[String], taken: &[(IpNet, String)]) -> Result<Vec<IpNet>, String> {
    let mut subnets: Vec<IpNet> = Vec::new();
    for text in raw {
        let text = text.trim();
        let net: Ipv4Net = text
            .parse()
            .map_err(|_| format!("'{text}' harus seperti 192.168.10.0/24"))?;
        if net.trunc() != net {
            return Err(format!(
                "'{text}' bukan alamat jaringan; maksudnya {}?",
                net.trunc()
            ));
        }
        if net.prefix_len() < MIN_PREFIX {
            return Err(format!(
                "{net} terlalu luas; paling besar /{MIN_PREFIX}, dan 0.0.0.0/0 tidak diizinkan"
            ));
        }
        let ip = net.network();
        // Prefix minimal /8, jadi jaringan yang memuat rentang terlarang pasti dimulai di dalamnya,
        // kecuali link-local yang lebih sempit dari /8.
        let link_local = Ipv4Net::new(Ipv4Addr::new(169, 254, 0, 0), 16)
            .is_ok_and(|bad| bad.contains(&net) || net.contains(&bad));
        if ip.is_loopback() || link_local || ip.octets()[0] == 0 || ip.octets()[0] >= 224 {
            return Err(format!("{net} tidak bisa dipakai untuk jaringan site"));
        }
        let net = IpNet::V4(net);
        if let Some(other) = subnets.iter().find(|other| overlaps(other, &net)) {
            return Err(format!("{net} bertumpang tindih dengan {other}"));
        }
        if let Some((other, owner)) = taken.iter().find(|(other, _)| overlaps(other, &net)) {
            return Err(format!("{net} bertumpang tindih dengan {other} ({owner})"));
        }
        subnets.push(net);
    }
    Ok(subnets)
}

/// Alamat bebas pertama di dalam terowongan.
pub fn next_address(tunnel: Ipv4Net, server: Ipv4Addr, used: &[Ipv4Addr]) -> Option<Ipv4Addr> {
    tunnel
        .hosts()
        .find(|ip| *ip != server && !used.contains(ip))
}

/// Pastikan server punya kunci. Aman dipanggil bersamaan.
pub async fn ensure_server(db: &PgPool, cipher: &SecretCipher) -> Result<(), AppError> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT FROM vpn_server)")
        .fetch_one(db)
        .await?;
    if exists {
        return Ok(());
    }
    let keys = generate_keys();
    let created = sqlx::query(
        "INSERT INTO vpn_server (public_key, private_key_enc) VALUES ($1, $2)
         ON CONFLICT (singleton) DO NOTHING",
    )
    .bind(&keys.public)
    .bind(Field::ServerKey.seal(cipher, &keys.private)?)
    .execute(db)
    .await?;
    if created.rows_affected() > 0 {
        tracing::info!("kunci server VPN dibuat");
    }
    Ok(())
}

/// Alamat yang boleh mengirim lewat VPN: semua site aktif beserta routernya.
pub async fn networks(db: &PgPool) -> Result<Vec<IpNet>, AppError> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT text(n) FROM (
             SELECT unnest(allowed_subnets) FROM vpn_peers WHERE enabled
             UNION SELECT set_masklen(tunnel_ip, 32)::cidr FROM vpn_peers WHERE enabled
         ) s(n) ORDER BY n",
    )
    .fetch_all(db)
    .await?;
    rows.iter()
        .map(|net| {
            net.parse()
                .map_err(|_| AppError::Inconsistent("jaringan VPN tidak terbaca"))
        })
        .collect()
}

/// Apakah alamat ini hanya bisa dicapai lewat VPN.
pub async fn covers(db: &PgPool, ips: &[IpAddr]) -> Result<bool, AppError> {
    let networks = networks(db).await?;
    Ok(ips
        .iter()
        .any(|ip| networks.iter().any(|net| net.contains(&ip.to_canonical()))))
}

/// Kunci baris server selama transaksi, supaya dua admin tidak memesan jaringan yang sama bersamaan.
pub async fn lock(tx: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT FROM vpn_server FOR UPDATE")
        .execute(tx)
        .await
        .map(drop)
}

/// Yang dibutuhkan config sebuah site.
pub struct SiteConfig<'a> {
    pub name: &'a str,
    /// `None` bila NMS tidak menyimpannya; config memuat petunjuk pengisian.
    pub private_key: Option<&'a SecretString>,
    pub preshared_key: &'a SecretString,
    pub address: Ipv4Addr,
    pub tunnel: Ipv4Net,
    pub subnets: &'a [IpNet],
    pub server_public_key: &'a str,
    pub server_ip: Ipv4Addr,
    pub endpoint_host: &'a str,
    pub endpoint_port: u16,
}

impl SiteConfig<'_> {
    /// Untuk `wg-quick`.
    pub fn wireguard(&self) -> Result<SecretString, std::fmt::Error> {
        let mut out = String::new();
        writeln!(out, "# NMS - {}", self.name)?;
        writeln!(
            out,
            "# RAHASIA: berisi kunci. Simpan sebagai /etc/wireguard/wg-nms.conf dengan izin 600."
        )?;
        writeln!(out, "[Interface]")?;
        match self.private_key {
            Some(key) => writeln!(out, "PrivateKey = {}", key.expose_secret())?,
            None => writeln!(out, "PrivateKey = ISI_KUNCI_PRIVAT_SITE_INI")?,
        }
        writeln!(
            out,
            "Address = {}/{}",
            self.address,
            self.tunnel.prefix_len()
        )?;
        writeln!(out, "# Meneruskan paket ke jaringan switch, tanpa NAT.")?;
        writeln!(out, "PostUp = sysctl -w net.ipv4.ip_forward=1")?;
        writeln!(out, "\n[Peer]")?;
        writeln!(out, "PublicKey = {}", self.server_public_key)?;
        writeln!(out, "PresharedKey = {}", self.preshared_key.expose_secret())?;
        writeln!(
            out,
            "Endpoint = {}:{}",
            self.endpoint_host, self.endpoint_port
        )?;
        writeln!(out, "AllowedIPs = {}/32", self.server_ip)?;
        writeln!(out, "PersistentKeepalive = 25")?;
        Ok(out.into())
    }

    /// Untuk terminal RouterOS versi 7. Aturan firewall membatasi NMS ke SNMP dan ping saja.
    pub fn mikrotik(&self) -> Result<SecretString, std::fmt::Error> {
        let nms = self.server_ip;
        let mut out = String::new();
        writeln!(out, "# NMS - {} (RouterOS 7)", self.name)?;
        writeln!(out, "# RAHASIA: berisi kunci. Jangan dibagikan.")?;
        write!(
            out,
            "/interface wireguard add name=wg-nms mtu=1420 comment=\"NMS\""
        )?;
        match self.private_key {
            Some(key) => writeln!(out, " private-key=\"{}\"", key.expose_secret())?,
            // RouterOS membuat kuncinya sendiri.
            None => writeln!(out)?,
        }
        writeln!(
            out,
            "/interface wireguard peers add interface=wg-nms public-key=\"{}\" preshared-key=\"{}\" endpoint-address={} endpoint-port={} allowed-address={nms}/32 persistent-keepalive=25s comment=\"NMS\"",
            self.server_public_key,
            self.preshared_key.expose_secret(),
            self.endpoint_host,
            self.endpoint_port
        )?;
        writeln!(
            out,
            "/ip address add address={}/{} interface=wg-nms comment=\"NMS\"",
            self.address,
            self.tunnel.prefix_len()
        )?;
        writeln!(
            out,
            "# Alamat asli switch harus sampai ke NMS, jadi tanpa NAT."
        )?;
        writeln!(
            out,
            "/ip firewall nat add chain=srcnat action=accept out-interface=wg-nms comment=\"NMS tanpa NAT\""
        )?;
        writeln!(
            out,
            "# NMS hanya boleh SNMP dan ping; switch hanya boleh mengirim trap dan syslog."
        )?;
        let mut filter =
            |rule: String| writeln!(out, "/ip firewall filter add {rule} comment=\"NMS\"");
        filter(
            "chain=input action=accept connection-state=established,related in-interface=wg-nms"
                .into(),
        )?;
        filter(format!(
            "chain=input action=accept in-interface=wg-nms src-address={nms} protocol=udp dst-port=161"
        ))?;
        filter(format!(
            "chain=input action=accept in-interface=wg-nms src-address={nms} protocol=icmp"
        ))?;
        filter("chain=input action=drop in-interface=wg-nms".into())?;
        filter(
            "chain=forward action=accept connection-state=established,related in-interface=wg-nms"
                .into(),
        )?;
        filter(
            "chain=forward action=accept connection-state=established,related out-interface=wg-nms"
                .into(),
        )?;
        for net in self.subnets {
            filter(format!(
                "chain=forward action=accept in-interface=wg-nms src-address={nms} dst-address={net} protocol=udp dst-port=161"
            ))?;
            filter(format!(
                "chain=forward action=accept in-interface=wg-nms src-address={nms} dst-address={net} protocol=icmp"
            ))?;
            filter(format!(
                "chain=forward action=accept out-interface=wg-nms src-address={net} dst-address={nms} protocol=udp dst-port=162,514"
            ))?;
            filter(format!(
                "chain=forward action=accept out-interface=wg-nms src-address={net} dst-address={nms} protocol=tcp dst-port=514"
            ))?;
        }
        filter("chain=forward action=drop in-interface=wg-nms".into())?;
        filter("chain=forward action=drop out-interface=wg-nms".into())?;
        writeln!(
            out,
            "# Bila sudah ada aturan firewall atau NAT lain, geser semua aturan \"NMS\" ke paling atas dengan urutan yang sama."
        )?;
        if self.private_key.is_none() {
            writeln!(
                out,
                "# Salin public-key dari hasil perintah ini ke NMS bila berbeda dengan yang terdaftar:"
            )?;
            writeln!(out, "/interface wireguard print where name=wg-nms")?;
        }
        Ok(out.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn strings(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn keys_are_standard_x25519() -> TestResult {
        // RFC 7748 6.1: kunci Alice.
        let private: [u8; 32] = [
            0x77, 0x07, 0x6d, 0x0a, 0x73, 0x18, 0xa5, 0x7d, 0x3c, 0x16, 0xc1, 0x72, 0x51, 0xb2,
            0x66, 0x45, 0xdf, 0x4c, 0x2f, 0x87, 0xeb, 0xc0, 0x99, 0x2a, 0xb1, 0x77, 0xfb, 0xa5,
            0x1d, 0xb9, 0x2c, 0x2a,
        ];
        assert_eq!(
            STANDARD.encode(MontgomeryPoint::mul_base_clamped(private).as_bytes()),
            "hSDwCYkwp1R0i33ctD73Wg2/Og0mOBr066SpjqqbTmo="
        );
        let (a, b) = (generate_keys(), generate_keys());
        assert!(is_public_key(&a.public) && a.public != b.public);
        let raw = STANDARD.decode(a.private.expose_secret())?;
        assert_eq!((raw.len(), raw[0] & 7, raw[31] & 192), (32, 0, 64));
        for bad in ["", "abc", "x\"; /system reset", &"A".repeat(43)] {
            assert!(!is_public_key(bad), "{bad}");
        }
        assert!(!is_public_key(&STANDARD.encode([0u8; 32])));
        Ok(())
    }

    #[test]
    fn stored_keys_are_bound_to_their_row() -> TestResult {
        let cipher = SecretCipher::from_base64(&STANDARD.encode([7u8; 32]).into())?;
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let key = generate_preshared();
        let stored = Field::Preshared(a).seal(&cipher, &key)?;
        assert!(
            !stored
                .windows(8)
                .any(|w| key.expose_secret().as_bytes().starts_with(w))
        );
        let opened = Field::Preshared(a).open(&cipher, &stored)?;
        assert_eq!(opened.expose_secret(), key.expose_secret());
        for other in [Field::Preshared(b), Field::ClientKey(a), Field::ServerKey] {
            assert!(other.open(&cipher, &stored).is_err());
        }
        Ok(())
    }

    #[test]
    fn subnets_are_checked() -> TestResult {
        let taken = [
            ("10.99.10.0/24".parse()?, "terowongan VPN".to_owned()),
            ("192.168.20.0/24".parse()?, "Site B".to_owned()),
        ];
        let check = |raw: &[&str]| parse_subnets(&strings(raw), &taken);
        assert_eq!(
            check(&["192.168.10.0/24", " 10.1.0.0/16 ", "10.0.0.5/32"])?.len(),
            3
        );
        assert!(check(&[])?.is_empty());
        for bad in [
            "0.0.0.0/0",
            "0.0.0.0/8",
            "128.0.0.0/1",
            "127.0.0.0/8",
            "127.0.0.1/32",
            "169.254.0.0/16",
            "169.254.169.254/32",
            "169.0.0.0/8",
            "224.0.0.0/8",
            "255.255.255.255/32",
            "192.168.10.1/24",
            "192.168.10.0",
            "fd00::/64",
            "abc",
            "",
            "10.99.10.128/25",
            "10.0.0.0/8",
            "192.168.20.5/32",
            "192.168.0.0/16",
        ] {
            assert!(check(&[bad]).is_err(), "{bad}");
        }
        assert!(check(&["192.168.10.0/24", "192.168.10.0/25"]).is_err());
        let error = check(&["192.168.0.0/16"]).err().unwrap_or_default();
        assert!(error.contains("Site B"), "{error}");
        Ok(())
    }

    #[test]
    fn names_and_hosts_cannot_carry_commands() {
        assert!(is_site_name("POP Pamah 1") && is_site_name("Büro_2.a"));
        for bad in [
            "",
            " a",
            "a\"b",
            "a\nb",
            "a;b",
            "a[b]",
            "$x",
            &"a".repeat(65),
        ] {
            assert!(!is_site_name(bad), "{bad}");
        }
        assert!(is_endpoint_host("nms.example.com") && is_endpoint_host("203.0.113.5"));
        for bad in [
            "",
            "127.0.0.1",
            "0.0.0.0",
            "1.2.3",
            "a b",
            "a:1",
            "-a",
            "a/b",
            "http://a",
        ] {
            assert!(!is_endpoint_host(bad), "{bad}");
        }
    }

    #[test]
    fn addresses_are_handed_out_in_order() -> TestResult {
        let server = Ipv4Addr::new(10, 99, 10, 1);
        let used = [Ipv4Addr::new(10, 99, 10, 2)];
        let next = |net: &str, used: &[Ipv4Addr]| -> Result<_, ipnet::AddrParseError> {
            Ok(next_address(net.parse()?, server, used))
        };
        assert_eq!(
            next("10.99.10.0/24", &used)?,
            Some(Ipv4Addr::new(10, 99, 10, 3))
        );
        assert_eq!(next("10.99.10.0/30", &used)?, None);
        Ok(())
    }

    #[test]
    fn site_configs_are_complete() -> TestResult {
        let subnets = ["192.168.10.0/24".parse()?, "192.168.11.0/24".parse()?];
        let (private, shared) = (
            SecretString::from("PRIVAT="),
            SecretString::from("BERSAMA="),
        );
        let mut site = SiteConfig {
            name: "POP Pamah",
            private_key: Some(&private),
            preshared_key: &shared,
            address: Ipv4Addr::new(10, 99, 10, 2),
            tunnel: "10.99.10.0/24".parse()?,
            subnets: &subnets,
            server_public_key: "PUBLIK=",
            server_ip: Ipv4Addr::new(10, 99, 10, 1),
            endpoint_host: "nms.example.com",
            endpoint_port: 51820,
        };
        let wg = site.wireguard()?;
        let wg = wg.expose_secret();
        for line in [
            "PrivateKey = PRIVAT=",
            "Address = 10.99.10.2/24",
            "PublicKey = PUBLIK=",
            "PresharedKey = BERSAMA=",
            "Endpoint = nms.example.com:51820",
            "AllowedIPs = 10.99.10.1/32",
        ] {
            assert!(wg.lines().any(|l| l == line), "{line}");
        }
        let routeros = site.mikrotik()?;
        let routeros = routeros.expose_secret();
        assert!(routeros.contains("private-key=\"PRIVAT=\""));
        assert!(routeros.contains("endpoint-address=nms.example.com endpoint-port=51820"));
        for net in ["192.168.10.0/24", "192.168.11.0/24"] {
            assert_eq!(routeros.matches(net).count(), 4, "{net}");
        }
        assert!(!routeros.contains("masquerade"));
        // Penolakan harus setelah semua izin.
        let last = routeros.rfind("action=accept").ok_or("tanpa izin")?;
        assert!(
            routeros
                .rfind("chain=forward action=drop")
                .ok_or("tanpa tolak")?
                > last
        );
        assert!(routeros.lines().all(|l| l.starts_with(['#', '/'])));

        site.private_key = None;
        assert!(site.wireguard()?.expose_secret().contains("ISI_KUNCI"));
        assert!(!site.mikrotik()?.expose_secret().contains("private-key"));
        Ok(())
    }
}
