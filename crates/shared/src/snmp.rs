//! Satu-satunya pintu ke library SNMP. Kode lain tidak boleh memakai `async_snmp` langsung.

pub mod addresses;
pub mod health;
pub mod netwatch;
pub mod onu;
pub mod optics;
pub mod probe;
mod table;
pub mod trap;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use async_snmp::{Auth, Client, Oid, RejectionReason, Retry, UsmConfig, Value, WalkOptions, oid};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

use onu::Onu;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum SnmpVersion {
    V2c,
    V3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "camelCase")]
#[sqlx(type_name = "text", rename_all = "camelCase")]
pub enum SecurityLevel {
    NoAuthNoPriv,
    AuthNoPriv,
    AuthPriv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum AuthProtocol {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

/// Akhiran `c`: perpanjangan kunci Reeder/Cisco. Tanpa `c`: Blumenthal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum PrivProtocol {
    Des,
    Aes128,
    Aes192,
    Aes256,
    Aes192c,
    Aes256c,
}

#[derive(Clone)]
pub struct Key<P> {
    pub protocol: P,
    pub password: SecretString,
}

#[derive(Clone)]
pub enum V3Security {
    NoAuthNoPriv,
    AuthNoPriv(Key<AuthProtocol>),
    AuthPriv(Key<AuthProtocol>, Key<PrivProtocol>),
}

/// Sengaja tanpa `Debug` agar tidak bisa tercetak ke log.
#[derive(Clone)]
pub enum Credentials {
    V2c {
        community: SecretString,
    },
    V3 {
        username: String,
        security: V3Security,
    },
}

impl Credentials {
    pub fn version(&self) -> SnmpVersion {
        match self {
            Self::V2c { .. } => SnmpVersion::V2c,
            Self::V3 { .. } => SnmpVersion::V3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SnmpError {
    #[error("nama host tidak bisa diterjemahkan ke alamat IP")]
    Resolve,
    #[error("alamat tujuan tidak diizinkan")]
    ForbiddenAddress,
    #[error("tidak ada balasan dari perangkat")]
    Timeout,
    #[error("perangkat menolak username SNMPv3")]
    UnknownUser,
    #[error("perangkat menolak password autentikasi SNMPv3")]
    WrongAuth,
    #[error("kredensial SNMP tidak valid: {0}")]
    InvalidCredentials(String),
    #[error("kesalahan SNMP: {0}")]
    Protocol(String),
}

impl From<Box<async_snmp::Error>> for SnmpError {
    fn from(error: Box<async_snmp::Error>) -> Self {
        // Pembungkus error library bersifat Box, jadi downcast pada rantai `source` meleset.
        let async_snmp::Error::Timeout(timeout) = error.exchange_source() else {
            return Self::Protocol(error.to_string());
        };
        match timeout.rejections().map(|r| r.representative().reason()) {
            Some(RejectionReason::UnverifiedUnknownUserName { .. }) => Self::UnknownUser,
            Some(RejectionReason::UnverifiedWrongDigest { .. }) => Self::WrongAuth,
            _ => Self::Timeout,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemInfo {
    pub descr: Option<String>,
    pub object_id: Option<String>,
    pub uptime_cs: Option<u32>,
    pub contact: Option<String>,
    pub name: Option<String>,
    pub location: Option<String>,
}

/// Alamat yang tidak mungkin milik satu perangkat.
pub fn is_allowed_address(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    let broadcast = matches!(ip, IpAddr::V4(v4) if v4.is_broadcast());
    !(ip.is_unspecified() || ip.is_multicast() || broadcast)
}

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub timeout: Duration,
    pub retries: u32,
}

/// Nilai counter beserta lebarnya, supaya Counter32 tidak dibandingkan dengan Counter64.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counter {
    pub value: u64,
    pub wide: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterfaceSample {
    pub index: i32,
    pub name: Option<String>,
    pub descr: Option<String>,
    pub alias: Option<String>,
    pub mac: Option<[u8; 6]>,
    pub speed_bps: Option<i64>,
    pub admin_status: Option<i16>,
    pub oper_status: Option<i16>,
    pub rx: Option<Counter>,
    pub tx: Option<Counter>,
    /// Paket unicast; pembanding untuk error dan discard.
    pub rx_packets: Option<Counter>,
    pub tx_packets: Option<Counter>,
    pub rx_errors: Option<u32>,
    pub tx_errors: Option<u32>,
    pub rx_discards: Option<u32>,
    pub tx_discards: Option<u32>,
}

/// Nama yang ditampilkan untuk satu interface.
pub fn port_label(sample: &InterfaceSample) -> Option<&str> {
    sample.name.as_deref().or(sample.descr.as_deref())
}

/// Isi IF-MIB, dengan ONU pelanggan dipisahkan dari port.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Interfaces {
    pub ports: Vec<InterfaceSample>,
    pub onus: Vec<Onu>,
}

/// Uji koneksi dan kredensial sekali jalan.
pub async fn probe(
    host: &str,
    port: u16,
    credentials: &Credentials,
    timeout: Duration,
    retries: u32,
) -> Result<SystemInfo, SnmpError> {
    Session::connect(host, port, credentials, Policy { timeout, retries })
        .await?
        .system()
        .await
}

/// Sesi ke satu perangkat. Pakai ulang antar-polling: derivasi kunci v3 mahal.
pub struct Session {
    client: Client,
}

/// `ifOperStatus` up.
pub const UP: i16 = 1;
/// `ifOperStatus` notPresent.
pub const NOT_PRESENT: i16 = 6;
const MAX_REPETITIONS: u32 = 25;
/// Batas baris per kolom agar perangkat yang rusak tidak menghabiskan memori.
const MAX_ROWS: usize = 10_000;

impl Session {
    pub async fn connect(
        host: &str,
        port: u16,
        credentials: &Credentials,
        policy: Policy,
    ) -> Result<Self, SnmpError> {
        let addr = tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| SnmpError::Resolve)?
            // Utamakan IPv4: agen SNMP di switch jarang mendengarkan IPv6.
            .min_by_key(|a| a.is_ipv6())
            .ok_or(SnmpError::Resolve)?;
        if !is_allowed_address(addr.ip()) {
            return Err(SnmpError::ForbiddenAddress);
        }
        let retry = Retry::exponential(policy.retries)
            .initial_delay(Duration::from_millis(100))
            .max_delay(Duration::from_secs(1))
            .jitter(0.25)
            .build()
            .map_err(|e| SnmpError::Protocol(e.to_string()))?;
        let client = Client::builder(addr, auth(credentials)?)
            .request_timeout(policy.timeout)
            .retry(retry)
            .walk_options(WalkOptions {
                max_repetitions: MAX_REPETITIONS,
                result_limit: Some(MAX_ROWS),
                ..WalkOptions::default()
            })
            .connect()
            .await?;
        Ok(Self { client })
    }

    /// Grup `system`.
    pub async fn system(&self) -> Result<SystemInfo, SnmpError> {
        let scalars: Vec<Oid> = (1..=6)
            .map(|n| oid!(1, 3, 6, 1, 2, 1, 1).child(n).child(0))
            .collect();
        let response = self.client.get_many(&scalars).await?;
        let get = |n: usize| {
            response
                .varbinds
                .iter()
                .find(|vb| vb.oid == scalars[n - 1])
                .map(|vb| &vb.value)
        };
        let text = |n| get(n).and_then(Value::as_bytes).map(clean_text);
        Ok(SystemInfo {
            descr: text(1),
            object_id: match get(2) {
                Some(Value::ObjectIdentifier(id)) => Some(id.to_string()),
                _ => None,
            },
            uptime_cs: match get(3) {
                Some(Value::TimeTicks(ticks)) => Some(*ticks),
                _ => None,
            },
            contact: text(4),
            name: text(5),
            location: text(6),
        })
    }

    /// Satu kolom tabel, dipetakan dari ifIndex. Kolom yang tidak didukung menjadi kosong.
    async fn column(&self, table: &Oid, column: u32) -> Result<BTreeMap<i32, Value>, SnmpError> {
        let root = table.child(column);
        let rows = self
            .client
            .bulk_walk_default(root.clone())?
            .collect()
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|vb| match vb.oid.as_ref().strip_prefix(root.as_ref())? {
                [index] => Some((i32::try_from(*index).ok().filter(|i| *i > 0)?, vb.value)),
                _ => None,
            })
            .collect())
    }

    /// Seperti `column`, tetapi hanya untuk ifIndex yang disebut. OLT bisa punya ribuan ONU di tabel yang sama,
    /// dan membaca semuanya melebihi waktu polling.
    async fn cells(
        &self,
        table: &Oid,
        column: u32,
        only: Option<&[i32]>,
    ) -> Result<BTreeMap<i32, Value>, SnmpError> {
        let Some(ports) = only else {
            return self.column(table, column).await;
        };
        let root = table.child(column);
        let wanted: Vec<Oid> = ports.iter().map(|p| root.child(p.unsigned_abs())).collect();
        let response = self.client.get_many(&wanted).await?;
        let found: BTreeMap<i32, Value> = ports
            .iter()
            .zip(&wanted)
            .filter_map(|(port, oid)| {
                let cell = response.varbinds.iter().find(|vb| vb.oid == *oid)?;
                let missing = matches!(
                    cell.value,
                    Value::NoSuchObject | Value::NoSuchInstance | Value::EndOfMibView
                );
                (!missing).then(|| (*port, cell.value.clone()))
            })
            .collect();
        // Sebagian OLT hanya menjawab tabel ini lewat GETBULK.
        if found.is_empty() {
            return self.column(table, column).await;
        }
        Ok(found)
    }

    /// `ifName` satu port.
    pub async fn port_name(&self, if_index: i32) -> Result<Option<String>, SnmpError> {
        let name = oid!(1, 3, 6, 1, 2, 1, 31, 1, 1, 1, 1).child(if_index.unsigned_abs());
        let response = self.client.get_many(&[name]).await?;
        Ok(response
            .varbinds
            .first()
            .and_then(|vb| vb.value.as_bytes())
            .map(clean_text))
    }

    /// Status port tertentu saja, sebagai (ifIndex, admin, oper). Jauh lebih cepat daripada membaca seluruh tabel.
    /// Port yang sudah tidak ada di perangkat dilaporkan `NOT_PRESENT`.
    pub async fn port_status(
        &self,
        ports: &[i32],
    ) -> Result<Vec<(i32, Option<i16>, Option<i16>)>, SnmpError> {
        let table = oid!(1, 3, 6, 1, 2, 1, 2, 2, 1);
        let at = |column: u32, port: i32| table.child(column).child(port.unsigned_abs());
        let wanted: Vec<Oid> = ports
            .iter()
            .flat_map(|port| [at(7, *port), at(8, *port)])
            .collect();
        let response = self.client.get_many(&wanted).await?;
        let get = |oid: &Oid| {
            response
                .varbinds
                .iter()
                .find(|vb| vb.oid == *oid)
                .map(|vb| &vb.value)
        };
        Ok(ports
            .iter()
            .map(|port| {
                let oper = match get(&at(8, *port)) {
                    Some(Value::NoSuchInstance | Value::NoSuchObject) => Some(NOT_PRESENT),
                    value => status(value),
                };
                (*port, status(get(&at(7, *port))), oper)
            })
            .collect())
    }

    /// IF-MIB. Counter 64-bit diutamakan, 32-bit hanya untuk interface yang tidak memilikinya.
    pub async fn interfaces(&self) -> Result<Interfaces, SnmpError> {
        let if_table = oid!(1, 3, 6, 1, 2, 1, 2, 2, 1);
        let if_x_table = oid!(1, 3, 6, 1, 2, 1, 31, 1, 1, 1);
        // Counter octet dibaca lebih dulu supaya jarak antar-sampel konsisten.
        let hc_in = self.column(&if_x_table, 6).await?;
        let hc_out = self.column(&if_x_table, 10).await?;
        let descr = self.column(&if_table, 2).await?;
        let name = self.column(&if_x_table, 1).await?;
        let label = |index| text(name.get(index)).or_else(|| text(descr.get(index)));
        let (onus, ports): (Vec<_>, Vec<_>) = descr
            .keys()
            .map(|index| (*index, label(index)))
            .partition(|(_, label)| label.as_deref().and_then(onu::split).is_some());
        let indexes: Vec<i32> = ports.iter().map(|(index, _)| *index).collect();
        let only = (!onus.is_empty()).then_some(indexes.as_slice());
        let complete = |hc: &BTreeMap<i32, Value>| indexes.iter().all(|i| hc.contains_key(i));
        let (low_in, low_out) = if complete(&hc_in) && complete(&hc_out) {
            (BTreeMap::new(), BTreeMap::new())
        } else {
            (
                self.cells(&if_table, 10, only).await?,
                self.cells(&if_table, 16, only).await?,
            )
        };
        let hc_in_packets = self.cells(&if_x_table, 7, only).await?;
        let hc_out_packets = self.cells(&if_x_table, 11, only).await?;
        let (low_in_packets, low_out_packets) =
            if complete(&hc_in_packets) && complete(&hc_out_packets) {
                (BTreeMap::new(), BTreeMap::new())
            } else {
                (
                    self.cells(&if_table, 11, only).await?,
                    self.cells(&if_table, 17, only).await?,
                )
            };
        let speed = self.cells(&if_table, 5, only).await?;
        let mac = self.cells(&if_table, 6, only).await?;
        let admin = self.cells(&if_table, 7, only).await?;
        let oper = self.column(&if_table, 8).await?;
        let rx_discards = self.cells(&if_table, 13, only).await?;
        let rx_errors = self.cells(&if_table, 14, only).await?;
        let tx_discards = self.cells(&if_table, 19, only).await?;
        let tx_errors = self.cells(&if_table, 20, only).await?;
        let high_speed = self.cells(&if_x_table, 15, only).await?;
        let alias = self.cells(&if_x_table, 18, only).await?;

        let onus = onus
            .iter()
            .filter_map(|(index, label)| {
                let (pon, number) = onu::split(label.as_deref()?)?;
                let port = ports
                    .iter()
                    .find(|(_, label)| label.as_deref() == Some(pon));
                Some(Onu {
                    pon: pon.to_owned(),
                    number,
                    online: status(oper.get(index)) == Some(UP),
                    port: port.map(|(index, _)| *index),
                })
            })
            .collect();
        let ports = indexes
            .iter()
            .map(|index| InterfaceSample {
                index: *index,
                name: text(name.get(index)),
                descr: text(descr.get(index)),
                alias: text(alias.get(index)),
                mac: mac
                    .get(index)
                    .and_then(Value::as_bytes)
                    .and_then(|b| b.try_into().ok()),
                speed_bps: speed_bps(high_speed.get(index), speed.get(index)),
                admin_status: status(admin.get(index)),
                oper_status: status(oper.get(index)),
                rx: counter(hc_in.get(index), low_in.get(index)),
                tx: counter(hc_out.get(index), low_out.get(index)),
                rx_packets: counter(hc_in_packets.get(index), low_in_packets.get(index)),
                tx_packets: counter(hc_out_packets.get(index), low_out_packets.get(index)),
                rx_errors: unsigned(rx_errors.get(index)),
                tx_errors: unsigned(tx_errors.get(index)),
                rx_discards: unsigned(rx_discards.get(index)),
                tx_discards: unsigned(tx_discards.get(index)),
            })
            .collect();
        Ok(Interfaces { ports, onus })
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_bytes)
        .map(clean_text)
        .filter(|t| !t.is_empty())
}

fn unsigned(value: Option<&Value>) -> Option<u32> {
    match value {
        Some(Value::Counter32(v) | Value::Gauge32(v)) => Some(*v),
        _ => None,
    }
}

fn status(value: Option<&Value>) -> Option<i16> {
    match value {
        Some(Value::Integer(v)) => i16::try_from(*v).ok(),
        _ => None,
    }
}

fn counter(high: Option<&Value>, low: Option<&Value>) -> Option<Counter> {
    match (high, low) {
        (Some(Value::Counter64(value)), _) => Some(Counter {
            value: *value,
            wide: true,
        }),
        (_, low) => unsigned(low).map(|value| Counter {
            value: value.into(),
            wide: false,
        }),
    }
}

/// `ifHighSpeed` dalam Mbps; `ifSpeed` mentok di u32::MAX untuk link di atas 4,29 Gbps.
fn speed_bps(high: Option<&Value>, low: Option<&Value>) -> Option<i64> {
    if let Some(mbps) = unsigned(high).filter(|mbps| *mbps > 0) {
        return Some(i64::from(mbps) * 1_000_000);
    }
    let bps = match low? {
        // Zyxel MGS3520 mengirim ifSpeed sebagai teks, sedangkan ifHighSpeed-nya selalu 0.
        Value::OctetString(_) => text(low)?.trim().parse().ok()?,
        _ => unsigned(low).filter(|bps| *bps < u32::MAX)?.into(),
    };
    (bps > 0).then_some(bps)
}

/// PostgreSQL menolak NUL dalam teks, dan beberapa perangkat mengirimnya sebagai penutup string.
fn clean_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\0', "")
}

fn auth(credentials: &Credentials) -> Result<Auth, SnmpError> {
    let (username, security) = match credentials {
        Credentials::V2c { community } => return Ok(Auth::v2c(community.expose_secret())),
        Credentials::V3 { username, security } => (username, security),
    };
    let config = UsmConfig::new(username.clone());
    match security {
        V3Security::NoAuthNoPriv => return Ok(Auth::usm(username)),
        V3Security::AuthNoPriv(auth) => {
            config.auth(auth.protocol.into(), auth.password.expose_secret())
        }
        V3Security::AuthPriv(auth, privacy) => config.auth_priv(
            auth.protocol.into(),
            auth.password.expose_secret(),
            privacy.protocol.into(),
            privacy.password.expose_secret(),
        ),
    }
    .map(Into::into)
    .map_err(|e| SnmpError::InvalidCredentials(e.to_string()))
}

impl From<AuthProtocol> for async_snmp::AuthProtocol {
    fn from(protocol: AuthProtocol) -> Self {
        match protocol {
            AuthProtocol::Md5 => Self::Md5,
            AuthProtocol::Sha1 => Self::Sha1,
            AuthProtocol::Sha224 => Self::Sha224,
            AuthProtocol::Sha256 => Self::Sha256,
            AuthProtocol::Sha384 => Self::Sha384,
            AuthProtocol::Sha512 => Self::Sha512,
        }
    }
}

impl From<PrivProtocol> for async_snmp::PrivProtocol {
    fn from(protocol: PrivProtocol) -> Self {
        match protocol {
            PrivProtocol::Des => Self::Des,
            PrivProtocol::Aes128 => Self::Aes128,
            PrivProtocol::Aes192 => Self::Aes192Blumenthal,
            PrivProtocol::Aes256 => Self::Aes256Blumenthal,
            PrivProtocol::Aes192c => Self::Aes192Reeder,
            PrivProtocol::Aes256c => Self::Aes256Reeder,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_addresses_that_are_not_a_single_device() -> Result<(), std::net::AddrParseError> {
        for bad in [
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::",
            "ff02::1",
            "::ffff:0.0.0.0",
        ] {
            assert!(!is_allowed_address(bad.parse()?), "{bad}");
        }
        for good in ["10.0.0.1", "192.168.1.2", "127.0.0.1", "2001:db8::1"] {
            assert!(is_allowed_address(good.parse()?), "{good}");
        }
        Ok(())
    }

    #[test]
    fn reads_port_speed_sent_as_a_number_or_as_text() {
        let text = |value: &str| Value::OctetString(value.to_owned().into());
        let zero = Value::Gauge32(0);
        let speed = |high: &Value, low: &Value| speed_bps(Some(high), Some(low));
        let gigabit = Some(1_000_000_000);
        assert_eq!(speed(&Value::Gauge32(1000), &zero), gigabit);
        assert_eq!(speed(&zero, &Value::Gauge32(1_000_000_000)), gigabit);
        // Jawaban Zyxel MGS3520-28FX. 10G tidak muat di Gauge32.
        assert_eq!(speed(&zero, &text("1000000000")), gigabit);
        assert_eq!(speed(&zero, &text("10000000000")), Some(10_000_000_000));
        assert_eq!(
            speed_bps(None, Some(&text("100000000\0"))),
            Some(100_000_000)
        );
        for unknown in [
            text("0"),
            text("-1"),
            text("auto"),
            text(""),
            Value::Gauge32(u32::MAX),
            zero.clone(),
        ] {
            assert_eq!(speed(&zero, &unknown), None, "{unknown:?}");
        }
        assert_eq!(speed_bps(None, None), None);
    }
}
