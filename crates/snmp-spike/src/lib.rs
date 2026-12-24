//! Phase 0: skenario yang sama dijalankan terhadap `snmp2` dan `async-snmp`.

pub mod agent;
pub mod client;
pub mod net;
pub mod scenarios;

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Nilai SNMP yang dinormalisasi agar hasil kedua library bisa dibandingkan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Val {
    Int(i64),
    Bytes(Vec<u8>),
    Oid(Vec<u32>),
    Counter32(u32),
    Gauge32(u32),
    Ticks(u32),
    Counter64(u64),
    Missing,
    EndOfMib,
    Other(String),
}

pub type Row = (Vec<u32>, Val);
