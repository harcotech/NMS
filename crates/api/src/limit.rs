//! Pembatas percobaan per jendela waktu, disimpan di memori proses API.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;

const MINUTE: Duration = Duration::from_secs(60);
const MAX_KEYS: usize = 50_000;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Ip(IpAddr),
    User(Uuid),
}

pub struct Limiter {
    max: u32,
    windows: Mutex<HashMap<Key, (Instant, u32)>>,
}

impl Limiter {
    /// Paling banyak `max` permintaan per menit untuk tiap kunci.
    pub fn per_minute(max: u32) -> Self {
        Self {
            max,
            windows: Mutex::default(),
        }
    }

    pub fn check(&self, key: Key) -> Result<(), ApiError> {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: Key, now: Instant) -> Result<(), ApiError> {
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if windows.len() >= MAX_KEYS && !windows.contains_key(&key) {
            windows.retain(|_, (start, _)| now.duration_since(*start) < MINUTE);
            if windows.len() >= MAX_KEYS {
                return Err(ApiError::RateLimited(MINUTE.as_secs()));
            }
        }
        let (start, count) = windows.entry(key).or_insert((now, 0));
        let elapsed = now.duration_since(*start);
        if elapsed >= MINUTE {
            (*start, *count) = (now, 0);
        } else if *count >= self.max {
            return Err(ApiError::RateLimited(
                (MINUTE - elapsed).as_secs().saturating_add(1),
            ));
        }
        *count += 1;
        Ok(())
    }
}

pub struct Limits {
    pub login: Limiter,
    pub refresh: Limiter,
    pub test_snmp: Limiter,
    /// Alamat klien diambil dari `X-Real-IP` yang diisi proxy.
    trust_proxy: bool,
}

impl Limits {
    pub fn new(trust_proxy: bool) -> Self {
        Self {
            login: Limiter::per_minute(10),
            // Satu kantor bisa berbagi satu alamat, dan tiap tab menukar token sendiri.
            refresh: Limiter::per_minute(120),
            test_snmp: Limiter::per_minute(20),
            trust_proxy,
        }
    }
}

/// Alamat klien sebagai kunci pembatas.
pub struct Client(pub Key);

impl FromRequestParts<AppState> for Client {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let ip = if state.limits.trust_proxy {
            parts
                .headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| ApiError::internal("proxy tidak mengirim X-Real-IP yang valid"))?
        } else {
            let ConnectInfo(peer) = ConnectInfo::<SocketAddr>::from_request_parts(parts, state)
                .await
                .map_err(ApiError::internal)?;
            peer.ip()
        };
        Ok(Self(Key::Ip(network(ip))))
    }
}

/// Satu pelanggan IPv6 menguasai minimal satu /64, jadi itulah yang dihitung.
fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => Ipv6Addr::from_bits(v6.to_bits() & (u128::MAX << 64)).into(),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_limits_and_resets() {
        let limiter = Limiter::per_minute(2);
        let (a, b) = (Key::User(Uuid::nil()), Key::User(Uuid::max()));
        let start = Instant::now();
        assert!(limiter.check_at(a, start).is_ok());
        assert!(limiter.check_at(a, start).is_ok());
        let later = start + Duration::from_secs(20);
        assert!(matches!(
            limiter.check_at(a, later),
            Err(ApiError::RateLimited(41))
        ));
        assert!(limiter.check_at(b, later).is_ok());
        assert!(limiter.check_at(a, start + MINUTE).is_ok());
    }

    #[test]
    fn ipv6_is_grouped_and_mapped_ipv4_is_not() -> Result<(), std::net::AddrParseError> {
        assert_eq!(
            network("2001:db8::1:2".parse()?),
            network("2001:db8::9".parse()?)
        );
        assert_ne!(
            network("2001:db8:0:1::1".parse()?),
            network("2001:db8::1".parse()?)
        );
        assert_eq!(
            network("::ffff:10.0.0.1".parse()?),
            "10.0.0.1".parse::<IpAddr>()?
        );
        Ok(())
    }
}
