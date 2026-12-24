//! Pembungkus tipis agar kedua library bisa diuji dengan skenario yang sama.

use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use async_snmp::{Auth, Client as AsyncSnmpClient, Retry, UdpHandle, UsmConfig};
use snmp2::{AsyncSession, Value, v3};
use tokio::time::timeout;

use crate::agent::normalize;
use crate::{Row, Val};

const MAX_REPETITIONS: u32 = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lib {
    Snmp2,
    AsyncSnmp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V3Cred {
    Sha1Aes128,
    Sha256Aes128,
    Sha256Aes256,
    /// Butuh perpanjangan kunci (Blumenthal) yang tidak baku antarvendor.
    Sha1Aes256,
}

impl V3Cred {
    pub const ALL: [Self; 4] = [
        Self::Sha1Aes128,
        Self::Sha256Aes128,
        Self::Sha256Aes256,
        Self::Sha1Aes256,
    ];
    // Nilai uji untuk agen lokal, bukan kredensial perangkat nyata.
    pub const AUTH_PASS: &str = "spike-auth-pass";
    pub const PRIV_PASS: &str = "spike-priv-pass";

    pub fn user(self) -> &'static str {
        match self {
            Self::Sha1Aes128 => "sha1-aes128",
            Self::Sha256Aes128 => "sha256-aes128",
            Self::Sha256Aes256 => "sha256-aes256",
            Self::Sha1Aes256 => "sha1-aes256",
        }
    }

    pub fn async_snmp(self) -> (async_snmp::AuthProtocol, async_snmp::PrivProtocol) {
        use async_snmp::{AuthProtocol as A, PrivProtocol as P};
        match self {
            Self::Sha1Aes128 => (A::Sha1, P::Aes128),
            Self::Sha256Aes128 => (A::Sha256, P::Aes128),
            Self::Sha256Aes256 => (A::Sha256, P::Aes256Blumenthal),
            Self::Sha1Aes256 => (A::Sha1, P::Aes256Blumenthal),
        }
    }

    fn snmp2(self) -> (v3::AuthProtocol, v3::Cipher) {
        use v3::{AuthProtocol as A, Cipher as C};
        match self {
            Self::Sha1Aes128 => (A::Sha1, C::Aes128),
            Self::Sha256Aes128 => (A::Sha256, C::Aes128),
            Self::Sha256Aes256 => (A::Sha256, C::Aes256),
            Self::Sha1Aes256 => (A::Sha1, C::Aes256),
        }
    }
}

#[derive(Clone)]
pub enum Login {
    V2c(String),
    V3 {
        cred: V3Cred,
        user: String,
        auth_pass: String,
        priv_pass: String,
    },
}

impl Login {
    pub fn test_v3(cred: V3Cred) -> Self {
        Self::V3 {
            cred,
            user: cred.user().into(),
            auth_pass: V3Cred::AUTH_PASS.into(),
            priv_pass: V3Cred::PRIV_PASS.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnmpError {
    Timeout,
    Auth(String),
    Other(String),
}

impl fmt::Display for SnmpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => write!(f, "timeout"),
            Self::Auth(e) => write!(f, "autentikasi: {e}"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SnmpError {}

impl From<snmp2::Error> for SnmpError {
    fn from(e: snmp2::Error) -> Self {
        match e {
            snmp2::Error::AuthFailure(kind) => Self::Auth(kind.to_string()),
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<Box<async_snmp::Error>> for SnmpError {
    fn from(e: Box<async_snmp::Error>) -> Self {
        // Error asli bisa terbungkus, jadi telusuri rantai source.
        let mut current: Option<&(dyn std::error::Error + 'static)> = Some(e.as_ref());
        while let Some(err) = current {
            match err.downcast_ref::<async_snmp::Error>() {
                Some(async_snmp::Error::Timeout(_)) => return Self::Timeout,
                Some(async_snmp::Error::Auth { .. }) => return Self::Auth(e.to_string()),
                _ => current = err.source(),
            }
        }
        Self::Other(e.to_string())
    }
}

/// `snmp2` tidak punya timeout maupun retry; pembungkus ini menambahkannya.
/// Setelah timeout, sesi dibuka ulang: balasan yang telat akan membuat sesi lama
/// terus selisih satu balasan (lihat `scenarios::snmp2_raw_desync`).
pub struct Snmp2Client {
    addr: SocketAddr,
    login: Login,
    stale: bool,
    session: AsyncSession,
    timeout: Duration,
    retries: u32,
}

fn to_u64(oid: &[u32]) -> Vec<u64> {
    oid.iter().map(|n| u64::from(*n)).collect()
}

fn from_oid(oid: &snmp2::Oid<'_>) -> Result<Vec<u32>, SnmpError> {
    oid.iter()
        .ok_or_else(|| SnmpError::Other("OID melebihi 64-bit".into()))?
        .map(|n| u32::try_from(n).map_err(|e| SnmpError::Other(e.to_string())))
        .collect()
}

fn from_value(value: &Value<'_>) -> Result<Val, SnmpError> {
    Ok(match value {
        Value::Integer(v) => Val::Int(*v),
        Value::OctetString(v) => Val::Bytes(v.to_vec()),
        Value::ObjectIdentifier(v) => Val::Oid(from_oid(v)?),
        Value::Counter32(v) => Val::Counter32(*v),
        Value::Unsigned32(v) => Val::Gauge32(*v),
        Value::Timeticks(v) => Val::Ticks(*v),
        Value::Counter64(v) => Val::Counter64(*v),
        Value::NoSuchObject | Value::NoSuchInstance => Val::Missing,
        Value::EndOfMibView => Val::EndOfMib,
        other => Val::Other(format!("{other:?}")),
    })
}

impl Snmp2Client {
    async fn connect(
        addr: SocketAddr,
        login: &Login,
        wait: Duration,
        retries: u32,
    ) -> Result<Self, SnmpError> {
        let mut attempt = 0;
        let session = loop {
            match Self::open(addr, login, wait).await {
                Err(SnmpError::Timeout) if attempt < retries => attempt += 1,
                result => break result?,
            }
        };
        Ok(Self {
            addr,
            login: login.clone(),
            stale: false,
            session,
            timeout: wait,
            retries,
        })
    }

    async fn open(
        addr: SocketAddr,
        login: &Login,
        wait: Duration,
    ) -> Result<AsyncSession, SnmpError> {
        let io = |e: std::io::Error| SnmpError::Other(e.to_string());
        let mut session = match login {
            Login::V2c(community) => AsyncSession::new_v2c(addr, community.as_bytes(), 1)
                .await
                .map_err(io)?,
            Login::V3 {
                cred,
                user,
                auth_pass,
                priv_pass,
            } => {
                let (auth, cipher) = cred.snmp2();
                let security = v3::Security::new(user.as_bytes(), auth_pass.as_bytes())
                    .with_auth_protocol(auth)
                    .with_key_extension_method(v3::KeyExtension::Blumenthal)
                    .with_auth(v3::Auth::AuthPriv {
                        cipher,
                        privacy_password: priv_pass.as_bytes().to_vec(),
                    });
                AsyncSession::new_v3(addr, 1, security).await.map_err(io)?
            }
        };
        timeout(wait, session.init())
            .await
            .map_err(|_| SnmpError::Timeout)??;
        Ok(session)
    }

    async fn request(&mut self, oid: &[u32], bulk: Option<u32>) -> Result<Vec<Row>, SnmpError> {
        let oid = snmp2::Oid::from(&to_u64(oid))
            .map_err(|e| SnmpError::Other(format!("OID tidak valid: {e:?}")))?;
        let mut attempt = 0;
        let mut resyncs = 0;
        loop {
            if self.stale {
                match Self::open(self.addr, &self.login, self.timeout).await {
                    Ok(session) => {
                        self.session = session;
                        self.stale = false;
                    }
                    Err(SnmpError::Timeout) if attempt < self.retries => {
                        attempt += 1;
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            let call = async {
                match bulk {
                    Some(max) => self.session.getbulk(&[&oid], 0, max).await,
                    None => self.session.get(&oid).await,
                }
            };
            match timeout(self.timeout, call).await {
                Ok(Ok(pdu)) => {
                    if pdu.error_status != 0 {
                        return Err(SnmpError::Other(format!(
                            "error-status {}",
                            pdu.error_status
                        )));
                    }
                    return pdu
                        .varbinds
                        .map(|(o, v)| Ok((from_oid(&o)?, from_value(&v)?)))
                        .collect();
                }
                // Engine agen berubah, mis. setelah reboot: ulangi, dengan batas.
                Ok(Err(snmp2::Error::AuthUpdated)) if resyncs < 3 => resyncs += 1,
                Ok(Err(e)) => return Err(e.into()),
                Err(_) => {
                    self.stale = true;
                    if attempt >= self.retries {
                        return Err(SnmpError::Timeout);
                    }
                    attempt += 1;
                }
            }
        }
    }

    async fn walk(&mut self, root: &[u32]) -> Result<Vec<Row>, SnmpError> {
        let mut rows: Vec<Row> = Vec::new();
        let mut cursor = root.to_vec();
        loop {
            let batch = self.request(&cursor, Some(MAX_REPETITIONS)).await?;
            if batch.is_empty() {
                return Err(SnmpError::Other("respons GETBULK tanpa varbind".into()));
            }
            for (oid, value) in batch {
                if value == Val::EndOfMib || !oid.starts_with(root) {
                    return Ok(rows);
                }
                if oid <= cursor {
                    return Err(SnmpError::Other("OID tidak menaik".into()));
                }
                cursor.clone_from(&oid);
                rows.push((oid, value));
            }
        }
    }
}

pub enum Client {
    Snmp2(Box<Snmp2Client>),
    AsyncSnmp(Box<AsyncSnmpClient<UdpHandle>>),
}

impl Client {
    pub async fn connect(
        lib: Lib,
        addr: SocketAddr,
        login: &Login,
        wait: Duration,
        retries: u32,
    ) -> Result<Self, SnmpError> {
        if lib == Lib::Snmp2 {
            let client = Snmp2Client::connect(addr, login, wait, retries).await?;
            return Ok(Self::Snmp2(Box::new(client)));
        }
        let other = |e: &dyn fmt::Display| SnmpError::Other(e.to_string());
        let auth: Auth = match login {
            Login::V2c(community) => Auth::v2c(community.as_str()),
            Login::V3 {
                cred,
                user,
                auth_pass,
                priv_pass,
            } => {
                let (auth, privacy) = cred.async_snmp();
                UsmConfig::new(user.clone())
                    .auth_priv(auth, auth_pass, privacy, priv_pass)
                    .map_err(|e| other(&e))?
                    .into()
            }
        };
        let retry = Retry::fixed(retries, Duration::ZERO).map_err(|e| other(&e))?;
        let client = AsyncSnmpClient::builder(addr, auth)
            .request_timeout(wait)
            .retry(retry)
            .connect()
            .await?;
        Ok(Self::AsyncSnmp(Box::new(client)))
    }

    pub async fn get(&mut self, oid: &[u32]) -> Result<Val, SnmpError> {
        let value = match self {
            Self::Snmp2(c) => c.request(oid, None).await?.into_iter().next().map(|r| r.1),
            Self::AsyncSnmp(c) => c
                .get(&async_snmp::Oid::from(oid))
                .await?
                .single()
                .map(|vb| normalize(&vb.value)),
        };
        value.ok_or_else(|| SnmpError::Other("respons GET tanpa varbind".into()))
    }

    pub async fn get_bulk(&mut self, oid: &[u32], max: u32) -> Result<Vec<Row>, SnmpError> {
        match self {
            Self::Snmp2(c) => c.request(oid, Some(max)).await,
            Self::AsyncSnmp(c) => Ok(c
                .get_bulk(&[async_snmp::Oid::from(oid)], 0, max)
                .await?
                .varbinds
                .iter()
                .map(|vb| (vb.oid.as_ref().to_vec(), normalize(&vb.value)))
                .collect()),
        }
    }

    pub async fn walk(&mut self, root: &[u32]) -> Result<Vec<Row>, SnmpError> {
        match self {
            Self::Snmp2(c) => c.walk(root).await,
            Self::AsyncSnmp(c) => Ok(c
                .bulk_walk(async_snmp::Oid::from(root), MAX_REPETITIONS)?
                .collect()
                .await?
                .iter()
                .map(|vb| (vb.oid.as_ref().to_vec(), normalize(&vb.value)))
                .collect()),
        }
    }
}
