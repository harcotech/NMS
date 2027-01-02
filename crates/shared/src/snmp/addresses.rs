//! Alamat IPv4 perangkat itu sendiri, dan perangkat lain yang dikenal tabel ARP-nya.

use std::net::Ipv4Addr;
use std::slice;

use async_snmp::{Oid, Value, oid};
use ipnet::Ipv4Net;

use super::{MAX_REPETITIONS, MAX_ROWS, Session, SnmpError};

pub type Mac = [u8; 6];

/// Hanya yang berada di jaringan yang ditanyakan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Addresses {
    pub own: Vec<Ipv4Addr>,
    pub neighbours: Vec<(Ipv4Addr, Mac)>,
}

impl Session {
    /// Tabel ARP hanya dibaca di interface yang alamatnya ada di `networks`, dan hanya selebar jaringan itu: router
    /// bisa menyimpan ribuan pelanggan di tabel yang sama.
    pub async fn addresses(&self, networks: &[Ipv4Net]) -> Result<Addresses, SnmpError> {
        // `ipAdEntIfIndex`, berindeks alamat.
        let table = oid!(1, 3, 6, 1, 2, 1, 4, 20, 1, 2);
        let mut found = Addresses::default();
        for (index, value) in self.range(&table, &[], |_| true).await? {
            let (Some(address), Value::Integer(port)) = (address(&index), value) else {
                continue;
            };
            let Some(network) = networks.iter().find(|net| net.contains(&address)) else {
                continue;
            };
            found.own.push(address);
            if let Ok(port) = u32::try_from(port) {
                found.neighbours.extend(self.arp(port, network).await?);
            }
        }
        Ok(found)
    }

    /// `ipNetToMediaPhysAddress`, berindeks ifIndex lalu alamat.
    async fn arp(&self, port: u32, network: &Ipv4Net) -> Result<Vec<(Ipv4Addr, Mac)>, SnmpError> {
        let table = oid!(1, 3, 6, 1, 2, 1, 4, 22, 1, 2).child(port);
        let start = network.network().octets().map(u32::from);
        let inside = |index: &[u32]| address(index).is_some_and(|ip| network.contains(&ip));
        let rows = self.range(&table, &start, inside).await?;
        Ok(rows
            .into_iter()
            .filter_map(|(index, value)| Some((address(&index)?, mac(&value)?)))
            .collect())
    }

    /// Baris di bawah `root` sesudah `start`, selama `keep` masih menerima indeksnya.
    async fn range(
        &self,
        root: &Oid,
        start: &[u32],
        keep: impl Fn(&[u32]) -> bool,
    ) -> Result<Vec<(Vec<u32>, Value)>, SnmpError> {
        let wrong = |what| SnmpError::Protocol(format!("tabel {root}: {what}"));
        let mut last = start
            .iter()
            .fold(root.clone(), |oid, number| oid.child(*number));
        let mut rows = Vec::new();
        loop {
            let response = self
                .client
                .get_bulk(slice::from_ref(&last), 0, MAX_REPETITIONS)
                .await?;
            if response.varbinds.is_empty() {
                return Err(wrong("jawabannya kosong"));
            }
            for cell in response.varbinds {
                let Some(index) = cell.oid.as_ref().strip_prefix(root.as_ref()) else {
                    return Ok(rows);
                };
                if matches!(cell.value, Value::EndOfMibView) || !keep(index) {
                    return Ok(rows);
                }
                // Tanpa ini, perangkat yang mengulang jawabannya membuat pembacaan tidak pernah selesai.
                if cell.oid <= last || rows.len() == MAX_ROWS {
                    return Err(wrong("urutan jawabannya salah"));
                }
                rows.push((index.to_vec(), cell.value));
                last = cell.oid;
            }
        }
    }
}

fn address(index: &[u32]) -> Option<Ipv4Addr> {
    let octets: Vec<u8> = index
        .iter()
        .map(|part| u8::try_from(*part).ok())
        .collect::<Option<_>>()?;
    <[u8; 4]>::try_from(octets).ok().map(Ipv4Addr::from)
}

/// Kosong bila perangkatnya ditanya tetapi tidak menjawab: barisnya tetap ada, tanpa MAC.
fn mac(value: &Value) -> Option<Mac> {
    let mac = Mac::try_from(value.as_bytes()?).ok()?;
    (mac != [0; 6] && mac != [0xff; 6]).then_some(mac)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_entries_count() {
        assert_eq!(address(&[192, 0, 2, 7]), Some(Ipv4Addr::new(192, 0, 2, 7)));
        assert_eq!(address(&[192, 0, 2]), None);
        assert_eq!(address(&[192, 0, 2, 256]), None);
        let text = |bytes: Vec<u8>| Value::OctetString(bytes.into());
        assert_eq!(mac(&text(vec![2, 0, 0, 0, 0, 1])), Some([2, 0, 0, 0, 0, 1]));
        for empty in [vec![], vec![0; 6], vec![0xff; 6]] {
            assert_eq!(mac(&text(empty)), None);
        }
        assert_eq!(mac(&Value::Integer(1)), None);
    }
}
