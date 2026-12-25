//! Penerima SNMP trap dan syslog.
//!
//! Semua kiriman melewati `Intake`: pengirim disaring, laju dibatasi per perangkat, lalu log masuk antrean
//! terbatas menuju `writer`. Event port punya antrean sendiri supaya tidak menunggu log.

pub mod directory;
pub mod frame;
pub mod intake;
pub mod limit;
pub mod link;
pub mod service;
pub mod syslog;
pub mod writer;
