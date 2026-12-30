//! ONU pelanggan di OLT: online atau tidak, per port PON.

use async_snmp::{Value, oid};

use super::optics::vendor;
use super::{InterfaceSample, Session, SnmpError, port_label};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Onu {
    /// Nama port PON seperti di perangkat, mis. `EPON0/1`, atau `PON 1` bila perangkat hanya memberi nomornya.
    pub pon: String,
    pub number: i32,
    pub online: bool,
    /// ifIndex port PON-nya, bila dikenali.
    pub port: Option<i32>,
}

/// `EPON0/1:3` adalah ONU nomor 3 di PON `EPON0/1`. Polanya sama dengan migrasi 0026.
pub(super) fn split(name: &str) -> Option<(&str, i32)> {
    let (pon, number) = name.rsplit_once(':')?;
    let is_pon = pon.ends_with(|c: char| c.is_ascii_digit())
        && pon.to_ascii_lowercase().contains("pon")
        && number.bytes().all(|b| b.is_ascii_digit());
    if !is_pon {
        return None;
    }
    Some((pon, number.parse().ok()?))
}

/// Nama port dalam huruf kecil, bila namanya menyebut PON.
fn pon_name(port: &InterfaceSample) -> Option<String> {
    port_label(port)
        .map(str::to_ascii_lowercase)
        .filter(|name| name.contains("pon"))
}

/// Port PON bernomor `pon`. Kosong bila tidak ada, atau lebih dari satu yang cocok.
fn port(pon: u32, ports: &[InterfaceSample]) -> Option<i32> {
    let mut found = ports.iter().filter(|port| {
        pon_name(port).is_some_and(|name| {
            let digits = name.rsplit(|c: char| !c.is_ascii_digit()).next();
            // `Pon-Nni` adalah sambungan di dalam OLT Hioso, bukan port PON.
            !name.contains("nni") && digits.and_then(|d| d.parse().ok()) == Some(pon)
        })
    });
    let first = found.next()?.index;
    found.next().is_none().then_some(first)
}

impl Session {
    /// ONU yang hanya ada di tabel milik pembuat OLT. Kosong bila perangkat tidak punya tabelnya.
    pub async fn vendor_onus(
        &self,
        sys_object_id: Option<&str>,
        ports: &[InterfaceSample],
    ) -> Result<Vec<Onu>, SnmpError> {
        // Hioso HA7302 mengaku sebagai net-snmp biasa, sama seperti server Linux. Bedanya, ia punya port PON.
        let is_hioso = match sys_object_id {
            Some("1.3.6.1.4.1.8072.3.2.10") => ports.iter().any(|port| pon_name(port).is_some()),
            id => vendor(id) == Some("25355"),
        };
        if !is_hioso {
            return Ok(Vec::new());
        }
        // Status ONU menurut PON lalu nomornya; 1 online, 2 offline. Hanya kolom ini yang dibaca: tabel lain di
        // bawah 25355 memuat pengaturan dan daftar MAC yang besar.
        let status = oid!(1, 3, 6, 1, 4, 1, 25355, 3, 2, 6, 3, 2, 1, 39, 1);
        let mut onus = Vec::new();
        for (number, pons) in self.rows(status).await? {
            let Ok(number) = i32::try_from(number) else {
                continue;
            };
            for (pon, value) in pons {
                let online = match value {
                    Value::Integer(1) => true,
                    Value::Integer(2) => false,
                    _ => continue,
                };
                onus.push(Onu {
                    pon: format!("PON {pon}"),
                    number,
                    online,
                    port: port(pon, ports),
                });
            }
        }
        Ok(onus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numbered_children_of_a_pon_are_onus() {
        for (name, onu) in [
            ("EPON0/1:3", Some(("EPON0/1", 3))),
            ("GPON0/16:128", Some(("GPON0/16", 128))),
            ("gpon-onu_1/2/1:5", Some(("gpon-onu_1/2/1", 5))),
            ("EPON0/1", None),
            ("GE0/1", None),
            ("eth0:1", None),
            ("eth0.1", None),
            ("Pon-Nni1", None),
            ("pon:3", None),
            ("EPON0/1:", None),
            ("EPON0/1:+3", None),
            ("EPON0/1:3a", None),
        ] {
            assert_eq!(split(name), onu, "{name}");
        }
    }

    #[test]
    fn a_pon_number_matches_one_port_or_none() {
        let named = |index, name: &str| InterfaceSample {
            index,
            name: Some(name.into()),
            ..InterfaceSample::default()
        };
        let ports = [
            named(1, "G1"),
            named(5, "Pon-Nni1"),
            named(6, "PON1"),
            named(7, "PON12"),
            named(8, "EPON0/2"),
            named(9, "PON2"),
        ];
        assert_eq!(port(1, &ports), Some(6));
        assert_eq!(port(12, &ports), Some(7));
        assert_eq!(port(2, &ports), None);
        assert_eq!(port(3, &ports), None);
    }
}
