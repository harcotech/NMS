//! Perintah `ip`, `wg`, dan `nft`. Kunci hanya lewat stdin, tidak pernah di argumen atau berkas.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::net::Ipv4Addr;
use std::process::Stdio;
use std::time::Duration;

use ipnet::{IpNet, Ipv4Net};
use secrecy::{ExposeSecret, SecretString};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

pub const INTERFACE: &str = "wg0";
const LIMIT: Duration = Duration::from_secs(10);

/// Site hanya boleh mengirim trap, syslog, dan ping ke NMS. Tidak ada yang diteruskan: site tidak bisa
/// mencapai database, internet, atau site lain. DNS bawaan Docker memakai `lo` dan tabelnya sendiri.
const FIREWALL: &str = "\
table inet nms
delete table inet nms
table inet nms {
  chain input {
    type filter hook input priority filter; policy drop;
    iifname \"lo\" accept
    ct state established,related accept
    meta l4proto { icmp, ipv6-icmp } accept
    iifname \"wg0\" udp dport { 162, 514 } accept
    iifname \"wg0\" tcp dport 514 accept
    iifname != \"wg0\" udp dport PORT accept
  }
  chain forward {
    type filter hook forward priority filter; policy drop;
  }
}
";

#[derive(Debug)]
pub struct CommandError(String);

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CommandError {}

pub struct Peer {
    pub name: String,
    pub public_key: String,
    pub preshared_key: SecretString,
    pub address: Ipv4Addr,
    pub subnets: Vec<IpNet>,
}

async fn run(program: &str, args: &[&str], input: Option<&str>) -> Result<String, CommandError> {
    let label = format!("{program} {}", args.first().unwrap_or(&""));
    let fail = |reason: String| CommandError(format!("{label}: {reason}"));
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| fail(e.to_string()))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin
            .write_all(input.as_bytes())
            .await
            .map_err(|e| fail(e.to_string()))?;
    }
    let output = timeout(LIMIT, child.wait_with_output())
        .await
        .map_err(|_| fail("tidak selesai".into()))?
        .map_err(|e| fail(e.to_string()))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    // `wg` mengutip baris yang salah, dan baris itu bisa berisi kunci.
    if input.is_some() && program == "wg" {
        return Err(fail("konfigurasi ditolak".into()));
    }
    Err(fail(
        String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    ))
}

/// Firewall dipasang sebelum antarmukanya ada, jadi tidak pernah ada celah.
pub async fn prepare(
    server: Ipv4Addr,
    tunnel: Ipv4Net,
    listen_port: u16,
) -> Result<(), CommandError> {
    let rules = FIREWALL.replace("PORT", &listen_port.to_string());
    run("nft", &["-f", "-"], Some(&rules)).await?;
    if run("ip", &["link", "show", INTERFACE], None).await.is_err() {
        run("ip", &["link", "add", INTERFACE, "type", "wireguard"], None).await?;
    }
    let address = format!("{server}/{}", tunnel.prefix_len());
    run("ip", &["addr", "replace", &address, "dev", INTERFACE], None).await?;
    Ok(())
}

pub fn render(listen_port: u16, private_key: &SecretString, peers: &[Peer]) -> SecretString {
    let mut out = format!(
        "[Interface]\nListenPort = {listen_port}\nPrivateKey = {}\n",
        private_key.expose_secret()
    );
    for peer in peers {
        let mut allowed = format!("{}/32", peer.address);
        for net in &peer.subnets {
            // Menulis ke String tidak bisa gagal.
            let _ = write!(allowed, ", {net}");
        }
        let _ = write!(
            out,
            "[Peer]\nPublicKey = {}\nPresharedKey = {}\nAllowedIPs = {allowed}\n",
            peer.public_key,
            peer.preshared_key.expose_secret()
        );
    }
    out.into()
}

/// Sambungan site yang tidak berubah tetap berjalan.
pub async fn apply(
    listen_port: u16,
    private_key: &SecretString,
    peers: &[Peer],
) -> Result<(), CommandError> {
    let config = render(listen_port, private_key, peers);
    run(
        "wg",
        &["syncconf", INTERFACE, "/dev/stdin"],
        Some(config.expose_secret()),
    )
    .await?;
    run("ip", &["link", "set", INTERFACE, "up"], None).await?;
    let wanted: BTreeSet<IpNet> = peers.iter().flat_map(|p| p.subnets.clone()).collect();
    let listed = run(
        "ip",
        &["-4", "route", "show", "dev", INTERFACE, "proto", "static"],
        None,
    )
    .await?;
    let current = parse_routes(&listed);
    for net in current.difference(&wanted) {
        run(
            "ip",
            &["route", "del", &net.to_string(), "dev", INTERFACE],
            None,
        )
        .await?;
    }
    for net in wanted.difference(&current) {
        let net = net.to_string();
        run(
            "ip",
            &[
                "route", "replace", &net, "dev", INTERFACE, "proto", "static",
            ],
            None,
        )
        .await?;
    }
    Ok(())
}

/// `ip` menulis /32 tanpa prefix.
fn parse_routes(listed: &str) -> BTreeSet<IpNet> {
    listed
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter_map(|net| {
            net.parse()
                .ok()
                .or_else(|| net.parse::<std::net::IpAddr>().ok().map(IpNet::from))
        })
        .collect()
}

/// Jaringan container ini sendiri; site yang memakainya akan memutus NMS dari database.
pub async fn local_networks() -> Result<Vec<IpNet>, CommandError> {
    let listed = run("ip", &["-o", "-4", "addr", "show"], None).await?;
    Ok(parse_addresses(&listed))
}

fn parse_addresses(listed: &str) -> Vec<IpNet> {
    listed
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let interface = words.next()?;
            if interface == "lo" || interface == INTERFACE {
                return None;
            }
            words.nth(1)?.parse::<IpNet>().ok().map(|net| net.trunc())
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Detik Unix; nol bila belum pernah.
    pub handshake: i64,
    pub rx: i64,
    pub tx: i64,
}

/// Menurut kunci publik. `wg show dump` sengaja tidak dipakai karena memuat kunci privat.
pub async fn usage() -> Result<HashMap<String, Usage>, CommandError> {
    let handshakes = run("wg", &["show", INTERFACE, "latest-handshakes"], None).await?;
    let transfer = run("wg", &["show", INTERFACE, "transfer"], None).await?;
    Ok(parse_usage(&handshakes, &transfer))
}

fn parse_usage(handshakes: &str, transfer: &str) -> HashMap<String, Usage> {
    let mut found: HashMap<String, Usage> = HashMap::new();
    for line in handshakes.lines() {
        if let [key, at] = line.split_whitespace().collect::<Vec<_>>()[..] {
            found.entry(key.into()).or_default().handshake = at.parse().unwrap_or(0);
        }
    }
    for line in transfer.lines() {
        if let [key, rx, tx] = line.split_whitespace().collect::<Vec<_>>()[..] {
            let usage = found.entry(key.into()).or_default();
            usage.rx = rx.parse().unwrap_or(0);
            usage.tx = tx.parse().unwrap_or(0);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn config_lists_every_peer() -> TestResult {
        let peers = [Peer {
            name: "Pamah".into(),
            public_key: "PUB=".into(),
            preshared_key: "PSK=".into(),
            address: Ipv4Addr::new(10, 99, 10, 2),
            subnets: vec!["192.168.10.0/24".parse()?],
        }];
        assert_eq!(
            render(51820, &"PRIV=".into(), &peers).expose_secret(),
            "[Interface]\nListenPort = 51820\nPrivateKey = PRIV=\n[Peer]\nPublicKey = PUB=\n\
             PresharedKey = PSK=\nAllowedIPs = 10.99.10.2/32, 192.168.10.0/24\n"
        );
        Ok(())
    }

    #[test]
    fn command_output_is_understood() -> TestResult {
        let routes = parse_routes("192.168.10.0/24 scope link \n10.0.0.5 scope link \n");
        assert_eq!(routes.len(), 2);
        assert!(routes.contains(&"10.0.0.5/32".parse()?));
        let networks = parse_addresses(
            "1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever\n\
             2: eth0    inet 172.21.0.4/16 brd 172.21.255.255 scope global eth0\\ valid\n\
             5: wg0    inet 10.99.10.1/24 scope global wg0\\       valid_lft forever\n",
        );
        assert_eq!(networks, ["172.21.0.0/16".parse()?]);
        let usage = parse_usage("A=\t1766600000\nB=\t0\n", "A=\t148\t92\nB=\t0\t0\n");
        assert_eq!(
            usage.get("A="),
            Some(&Usage {
                handshake: 1_766_600_000,
                rx: 148,
                tx: 92
            })
        );
        assert_eq!(usage.get("B="), Some(&Usage::default()));
        Ok(())
    }
}
