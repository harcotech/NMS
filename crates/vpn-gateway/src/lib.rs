//! Memasang isi tabel `vpn_server` dan `vpn_peers` ke antarmuka WireGuard, dan melaporkan keadaannya.
//!
//! Berjalan sebagai root di container dengan satu kemampuan saja, `NET_ADMIN`. Worker dan collector memakai
//! jaringan container ini, tetapi tidak bisa mengubahnya.

pub mod kernel;
pub mod store;
