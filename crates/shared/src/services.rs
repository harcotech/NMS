//! Tujuan pemeriksaan layanan yang diizinkan. API memeriksanya saat disimpan, worker memeriksanya lagi
//! terhadap alamat hasil DNS dan pengalihan.

use std::net::IpAddr;

use url::{Host, Url};

use crate::snmp;

/// Loopback adalah container NMS sendiri. Alamat link-local memuat layanan metadata penyedia cloud.
pub fn is_allowed_address(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    let link_local = match ip {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    };
    snmp::is_allowed_address(ip) && !ip.is_loopback() && !link_local
}

const LOOPBACK: &str = "localhost adalah container NMS sendiri; pakai domain atau IP server";
const FORBIDDEN: &str = "alamat ini tidak boleh diperiksa";

fn check_address(ip: IpAddr) -> Result<(), &'static str> {
    if ip.to_canonical().is_loopback() {
        return Err(LOOPBACK);
    }
    is_allowed_address(ip).then_some(()).ok_or(FORBIDDEN)
}

fn check_name(name: &str) -> Result<(), &'static str> {
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    // Hanya angka dan titik berarti IPv4 yang salah tulis, bukan nama host.
    let digits = name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if name.len() > 253 || digits || !name.split('.').all(label) {
        return Err("bukan alamat IP atau nama host yang valid");
    }
    if name.eq_ignore_ascii_case("localhost") {
        return Err(LOOPBACK);
    }
    Ok(())
}

/// Nama host atau alamat IP, tanpa port.
pub fn check_host(host: &str) -> Result<(), &'static str> {
    match host.parse() {
        Ok(ip) => check_address(ip),
        Err(_) => check_name(host),
    }
}

/// URL http atau https. Username dan password ditolak, karena URL tampil di web.
pub fn check_url(raw: &str) -> Result<(), &'static str> {
    const INVALID: &str = "harus berupa alamat http:// atau https://";
    if raw.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\') {
        return Err(INVALID);
    }
    let url = Url::parse(raw).map_err(|_| INVALID)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(INVALID);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("tidak boleh memuat username atau password");
    }
    // Pengurai ini juga mengenali bentuk lain dari alamat yang sama, mis. desimal dan heksadesimal.
    match url.host() {
        Some(Host::Ipv4(ip)) => check_address(ip.into()),
        Some(Host::Ipv6(ip)) => check_address(ip.into()),
        Some(Host::Domain(name)) => check_name(name.trim_end_matches('.')),
        None => Err(INVALID),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_targets_are_accepted() {
        for good in [
            "https://contoh.id",
            "http://10.0.0.1:8080/status?x=1",
            "https://[2001:db8::1]/",
            "https://situs_lama.contoh.id/a",
        ] {
            assert_eq!(check_url(good), Ok(()), "{good}");
        }
        for bad in [
            "contoh.id",
            "ftp://contoh.id",
            "javascript:alert(1)",
            "https://user:rahasia@contoh.id",
            "https://user@contoh.id",
            "http://localhost:8080",
            "http://127.0.0.1",
            "http://2130706433",
            "http://169.254.169.254/latest",
            "http://0xa9fea9fe/",
            "http://[::ffff:169.254.169.254]/",
            "http://[fe80::1]/",
            "http://0.0.0.0/",
            "https://a b.id",
            "https://",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
        for good in ["10.0.0.1", "contoh.id", "router-1", "2001:db8::1"] {
            assert_eq!(check_host(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "10.0.0",
            "10.0.0.1:80",
            "https://contoh.id",
            "localhost",
            "::1",
            "169.254.1.1",
            "224.0.0.1",
            "-a.id",
        ] {
            assert!(check_host(bad).is_err(), "{bad}");
        }
    }
}
