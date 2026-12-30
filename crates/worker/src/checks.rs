//! Pemeriksaan satu layanan lewat jaringan. Tidak menyentuh database.

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use nms_shared::AppError;
use reqwest::dns::{Name, Resolve, Resolving};
use reqwest::redirect::Policy;
use reqwest::tls::TlsInfo;
use reqwest::{Client, Url};
use socket2::{Domain, Protocol, Socket, Type};
use time::OffsetDateTime;
use tokio::net::{TcpStream, UdpSocket, lookup_host};
use tokio::time::timeout;
use x509_cert::Certificate;
use x509_cert::der::Decode;

/// Alamat yang boleh dihubungi. Di produksi: `nms_shared::services::is_allowed_address`.
pub type Guard = fn(IpAddr) -> bool;

const MAX_REDIRECTS: usize = 5;
/// Halaman lebih besar dari ini tidak dibaca sampai habis saat mencari teks.
const MAX_BODY: usize = 1024 * 1024;
const PING_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    Http {
        url: String,
        keyword: Option<String>,
        expected: Option<u16>,
        ignore_tls: bool,
    },
    Tcp {
        host: String,
        port: u16,
    },
    Ping {
        host: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Up {
        latency_ms: f64,
        cert_expires_at: Option<OffsetDateTime>,
    },
    /// Sebabnya ditampilkan ke pengguna, jadi tidak memuat alamat atau isi jawaban.
    Down(String),
    /// NMS sendiri yang tidak bisa memeriksa. Bukan gangguan layanan.
    Broken(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    NotFound,
    Forbidden,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFound => "nama host tidak ditemukan",
            Self::Forbidden => "alamat tujuan tidak boleh diperiksa",
        })
    }
}

impl StdError for Refusal {}

async fn resolve(host: &str, port: u16, guard: Guard) -> Result<Vec<SocketAddr>, Refusal> {
    let found: Vec<SocketAddr> = lookup_host((host, port))
        .await
        .map_err(|_| Refusal::NotFound)?
        .collect();
    if found.is_empty() {
        return Err(Refusal::NotFound);
    }
    let allowed: Vec<_> = found.into_iter().filter(|a| guard(a.ip())).collect();
    if allowed.is_empty() {
        return Err(Refusal::Forbidden);
    }
    Ok(allowed)
}

pub(crate) struct GuardedDns(pub(crate) Guard);

impl Resolve for GuardedDns {
    fn resolve(&self, name: Name) -> Resolving {
        let guard = self.0;
        Box::pin(async move {
            let found = resolve(name.as_str(), 0, guard).await?;
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Alamat IP yang tertulis langsung di URL tidak melewati `GuardedDns`.
pub(crate) fn is_allowed_url(url: &Url, guard: Guard) -> bool {
    let host = url.host_str().unwrap_or_default();
    host.trim_matches(['[', ']'])
        .parse()
        .map_or(!host.is_empty(), guard)
}

#[derive(Clone)]
pub struct Checker {
    guard: Guard,
    /// Indeks pertama: abaikan TLS. Indeks kedua: jangan ikuti pengalihan.
    clients: [[Client; 2]; 2],
}

impl Checker {
    pub fn new(guard: Guard) -> Result<Self, AppError> {
        let client = |ignore_tls: bool, still: bool| {
            let follow = Policy::custom(move |attempt| {
                if attempt.previous().len() > MAX_REDIRECTS {
                    attempt.error("terlalu banyak pengalihan")
                } else if is_allowed_url(attempt.url(), guard) {
                    attempt.follow()
                } else {
                    attempt.error(Refusal::Forbidden)
                }
            });
            Client::builder()
                .user_agent("NMS-Monitor")
                .redirect(if still { Policy::none() } else { follow })
                .tls_danger_accept_invalid_certs(ignore_tls)
                .tls_info(true)
                .dns_resolver(GuardedDns(guard))
                // Tiap pemeriksaan harus benar-benar menyambung lagi.
                .pool_max_idle_per_host(0)
                .no_proxy()
                .build()
                .map_err(|_| AppError::Inconsistent("klien HTTP gagal dibuat"))
        };
        Ok(Self {
            guard,
            clients: [
                [client(false, false)?, client(false, true)?],
                [client(true, false)?, client(true, true)?],
            ],
        })
    }

    /// Satu percobaan, paling lama `limit`.
    pub async fn check(&self, probe: &Probe, limit: Duration) -> Verdict {
        let attempt = async {
            match probe {
                Probe::Http {
                    url,
                    keyword,
                    expected,
                    ignore_tls,
                } => {
                    self.http(url, keyword.as_deref(), *expected, *ignore_tls)
                        .await
                }
                Probe::Tcp { host, port } => self.tcp(host, *port).await,
                Probe::Ping { host } => self.ping(host).await,
            }
        };
        timeout(limit, attempt).await.unwrap_or_else(|_| {
            Verdict::Down(format!("tidak ada jawaban dalam {} detik", limit.as_secs()))
        })
    }

    async fn http(
        &self,
        url: &str,
        keyword: Option<&str>,
        expected: Option<u16>,
        ignore_tls: bool,
    ) -> Verdict {
        let Ok(url) = Url::parse(url) else {
            return Verdict::Broken("alamat layanan tidak valid".into());
        };
        if !is_allowed_url(&url, self.guard) {
            return Verdict::Down(Refusal::Forbidden.to_string());
        }
        // Kode 3xx hanya bisa dilihat bila pengalihannya tidak diikuti.
        let still = expected.is_some_and(|code| (300..400).contains(&code));
        let client = &self.clients[usize::from(ignore_tls)][usize::from(still)];
        let started = Instant::now();
        let mut response = match client.get(url).send().await {
            Ok(response) => response,
            // URL bisa memuat kata yang dicari `explain`.
            Err(error) => return Verdict::Down(explain(&error.without_url())),
        };
        let latency_ms = millis(started);
        let status = response.status();
        match expected {
            Some(code) if status.as_u16() != code => {
                let status = status.as_u16();
                return Verdict::Down(format!("HTTP {status}, seharusnya {code}"));
            }
            None if !status.is_success() => {
                return Verdict::Down(format!("HTTP {}", status.as_u16()));
            }
            _ => {}
        }
        let cert_expires_at = response
            .extensions()
            .get::<TlsInfo>()
            .and_then(TlsInfo::peer_certificate)
            .and_then(expiry);
        if let Some(keyword) = keyword {
            let mut body = Vec::new();
            while body.len() < MAX_BODY {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        let room = chunk.len().min(MAX_BODY - body.len());
                        body.extend_from_slice(&chunk[..room]);
                    }
                    Ok(None) => break,
                    Err(_) => return Verdict::Down("halaman terputus saat dibaca".into()),
                }
            }
            if !String::from_utf8_lossy(&body).contains(keyword) {
                return Verdict::Down("teks yang dicari tidak ada di halaman".into());
            }
        }
        Verdict::Up {
            latency_ms,
            cert_expires_at,
        }
    }

    async fn tcp(&self, host: &str, port: u16) -> Verdict {
        let found = match resolve(host, port, self.guard).await {
            Ok(found) => found,
            Err(refusal) => return Verdict::Down(refusal.to_string()),
        };
        let started = Instant::now();
        match TcpStream::connect(&found[..]).await {
            Ok(_) => Verdict::Up {
                latency_ms: millis(started),
                cert_expires_at: None,
            },
            Err(error) => Verdict::Down(explain(&error)),
        }
    }

    /// Dikirim ulang tiap detik sampai ada jawaban atau waktunya habis.
    async fn ping(&self, host: &str) -> Verdict {
        let address = match resolve(host, 0, self.guard).await {
            Ok(found) => found[0],
            Err(refusal) => return Verdict::Down(refusal.to_string()),
        };
        let socket = match ping_socket(address) {
            Ok(socket) => socket,
            Err(error) => return Verdict::Broken(format!("NMS tidak bisa mengirim ping: {error}")),
        };
        let (request, reply) = if address.is_ipv4() {
            (8, 0)
        } else {
            (128, 129)
        };
        let mut sent: Vec<Instant> = Vec::new();
        let mut buffer = [0; 128];
        loop {
            let [high, low] = u16::try_from(sent.len()).unwrap_or(u16::MAX).to_be_bytes();
            // Checksum dan pengenalnya diisi kernel.
            let mut packet = [0; 40];
            (packet[0], packet[6], packet[7]) = (request, high, low);
            sent.push(Instant::now());
            if let Err(error) = socket.send(&packet).await {
                return Verdict::Down(explain(&error));
            }
            let answer = async {
                loop {
                    let length = socket.recv(&mut buffer).await?;
                    if length >= 8 && buffer[0] == reply {
                        let index = usize::from(u16::from_be_bytes([buffer[6], buffer[7]]));
                        if let Some(started) = sent.get(index) {
                            return Ok::<_, io::Error>(millis(*started));
                        }
                    }
                }
            };
            match timeout(PING_EVERY, answer).await {
                Ok(Ok(latency_ms)) => {
                    return Verdict::Up {
                        latency_ms,
                        cert_expires_at: None,
                    };
                }
                Ok(Err(error)) => return Verdict::Down(explain(&error)),
                Err(_) => {}
            }
        }
    }
}

/// Soket ICMP tanpa hak istimewa. Hanya ada di Linux, dan diizinkan lewat `net.ipv4.ping_group_range`.
fn ping_socket(address: SocketAddr) -> io::Result<UdpSocket> {
    let (domain, protocol) = if address.is_ipv4() {
        (Domain::IPV4, Protocol::ICMPV4)
    } else {
        (Domain::IPV6, Protocol::ICMPV6)
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(protocol))?;
    socket.set_nonblocking(true)?;
    // Tanpa rute, `connect` sudah gagal; itu gangguan tujuan, jadi biarkan `send` yang melaporkannya.
    match socket.connect(&address.into()) {
        Err(error) if !is_unreachable(&error) => return Err(error),
        _ => {}
    }
    UdpSocket::from_std(socket.into())
}

fn is_unreachable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable
    )
}

fn millis(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn expiry(der: &[u8]) -> Option<OffsetDateTime> {
    let certificate = Certificate::from_der(der)
        .inspect_err(|error| tracing::debug!(%error, "sertifikat tidak bisa dibaca"))
        .ok()?;
    let not_after = certificate.tbs_certificate().validity().not_after;
    let seconds = not_after.to_unix_duration().as_secs();
    OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).ok()?).ok()
}

/// Sebab yang bisa dibaca pengguna, dicari di seluruh rantai galat.
fn explain(error: &(dyn StdError + 'static)) -> String {
    let mut next = Some(error);
    while let Some(error) = next {
        if let Some(refusal) = error.downcast_ref::<Refusal>() {
            return refusal.to_string();
        }
        if let Some(error) = error.downcast_ref::<io::Error>() {
            if error.kind() == io::ErrorKind::ConnectionRefused {
                return "koneksi ditolak".into();
            }
            if error.kind() == io::ErrorKind::ConnectionReset {
                return "koneksi diputus oleh server".into();
            }
            if is_unreachable(error) {
                return "tujuan tidak terjangkau".into();
            }
        }
        let text = error.to_string().to_lowercase();
        if text.contains("certificate") {
            return if text.contains("expired") {
                "sertifikat sudah kedaluwarsa".into()
            } else if text.contains("mismatch") {
                "sertifikat bukan untuk alamat ini".into()
            } else {
                "sertifikat tidak dipercaya".into()
            };
        }
        if text.contains("terlalu banyak pengalihan") {
            return "terlalu banyak pengalihan".into();
        }
        next = error.source();
    }
    tracing::debug!(error = %error.source().unwrap_or(error), "pemeriksaan gagal");
    "gagal terhubung".into()
}

#[cfg(test)]
mod tests {
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    use time::macros::datetime;

    use super::*;

    /// Sertifikat uji yang ditandatangani sendiri; kunci privatnya sudah dibuang.
    const CERTIFICATE: &str = "MIIBgDCCASegAwIBAgIUESnWkw7prJBaHuBm1DG2GBL4yE0wCgYIKoZIzj0EAwIwFjEUMBIGA1UE\
        AwwLdWppLmV4YW1wbGUwHhcNMjYxMjI2MTEzMzMxWhcNMzYxMjIzMTEzMzMxWjAWMRQwEgYDVQQD\
        DAt1amkuZXhhbXBsZTBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABOLVD87r43Lhuxa0De4Yinxz\
        CQfdgRNd/bTbtWap/x5svTgSV79TT3/ld7f95pkVgTwbL7jKWpZpbIkbVegNkpCjUzBRMB0GA1Ud\
        DgQWBBRKKrqK8S8jCY5qvvRdqBrBzFSt5TAfBgNVHSMEGDAWgBRKKrqK8S8jCY5qvvRdqBrBzFSt\
        5TAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0cAMEQCIDowRV9MS7oIcW6KCU4uSZ8zpUPp\
        fOZfe28gXj134XZQAiBDgnSctz0uDTs9n9Mo4rguZ1abNpszq0auyM8oILGC+A==";

    #[test]
    fn the_expiry_date_is_read_from_the_certificate() -> Result<(), Box<dyn StdError>> {
        let der = BASE64_STANDARD.decode(CERTIFICATE)?;
        assert_eq!(expiry(&der), Some(datetime!(2036-12-23 11:33:31 UTC)));
        assert_eq!(expiry(b"bukan sertifikat"), None);
        Ok(())
    }
}
