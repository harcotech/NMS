//! Laju dari dua pembacaan counter. `None` lebih baik daripada lonjakan palsu.

use std::collections::HashMap;
use std::time::Instant;

use nms_shared::snmp::{Counter, InterfaceSample};

/// Pembacaan sebelumnya dari satu perangkat; hilang saat worker dimulai ulang.
pub struct Previous {
    pub at: Instant,
    pub uptime_cs: Option<u32>,
    pub interfaces: HashMap<i32, InterfaceSample>,
}

/// Paket yang rusak atau dibuang di satu arah.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loss {
    pub per_minute: f64,
    /// Bagian dari paket di arah itu. `None` bila perangkat tidak menghitung paketnya.
    pub percent: Option<f64>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Rates {
    pub rx_bps: Option<i64>,
    pub tx_bps: Option<i64>,
    pub rx_errors: Option<Loss>,
    pub tx_errors: Option<Loss>,
    pub rx_discards: Option<Loss>,
    pub tx_discards: Option<Loss>,
}

/// `sysUpTime` turun berarti perangkat reboot (atau penghitungnya berputar setelah 497 hari).
pub fn rebooted(previous: Option<u32>, current: Option<u32>) -> bool {
    matches!((previous, current), (Some(p), Some(c)) if c < p)
}

pub fn bits_per_second(previous: Counter, current: Counter, seconds: f64) -> Option<i64> {
    if previous.wide != current.wide || seconds <= 0.0 {
        return None;
    }
    let bytes = current.value.checked_sub(previous.value)?;
    let bps = bytes as f64 * 8.0 / seconds;
    // Batas i64 tidak mungkin dicapai link nyata; itu tanda counter melompat.
    (bps < i64::MAX as f64).then_some(bps.round() as i64)
}

/// `packets` adalah paket yang berhasil lewat, sebelum dan sesudah. Counter paket yang melompat membuat hasilnya
/// `None`, supaya port ramai tidak dinilai dari jumlahnya saja.
fn loss(
    lost: (Option<u32>, Option<u32>),
    packets: (Option<Counter>, Option<Counter>),
    seconds: f64,
) -> Option<Loss> {
    let lost = f64::from(lost.1?.checked_sub(lost.0?)?);
    if seconds <= 0.0 {
        return None;
    }
    let percent = match packets {
        (_, None) => None,
        (before, Some(after)) => {
            let before = before.filter(|b| b.wide == after.wide)?;
            let passed = after.value.checked_sub(before.value)? as f64;
            Some(if lost > 0.0 {
                lost * 100.0 / (lost + passed)
            } else {
                0.0
            })
        }
    };
    Some(Loss {
        per_minute: lost * 60.0 / seconds,
        percent,
    })
}

pub fn rates(previous: &InterfaceSample, current: &InterfaceSample, seconds: f64) -> Rates {
    let bps = |p: Option<Counter>, c: Option<Counter>| bits_per_second(p?, c?, seconds);
    let received = |p, c| loss((p, c), (previous.rx_packets, current.rx_packets), seconds);
    let sent = |p, c| loss((p, c), (previous.tx_packets, current.tx_packets), seconds);
    Rates {
        rx_bps: bps(previous.rx, current.rx),
        tx_bps: bps(previous.tx, current.tx),
        rx_errors: received(previous.rx_errors, current.rx_errors),
        tx_errors: sent(previous.tx_errors, current.tx_errors),
        rx_discards: received(previous.rx_discards, current.rx_discards),
        tx_discards: sent(previous.tx_discards, current.tx_discards),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(value: u64) -> Counter {
        Counter { value, wide: true }
    }

    fn narrow(value: u64) -> Counter {
        Counter { value, wide: false }
    }

    #[test]
    fn bandwidth() {
        assert_eq!(bits_per_second(wide(0), wide(7500), 60.0), Some(1000));
        assert_eq!(bits_per_second(narrow(100), narrow(100), 60.0), Some(0));
        // Melewati batas 32-bit.
        let start = u64::from(u32::MAX);
        assert_eq!(
            bits_per_second(wide(start), wide(start + 1000), 8.0),
            Some(1000)
        );
        // Reset atau berputar, ganti lebar, dan selisih waktu nol.
        assert_eq!(
            bits_per_second(narrow(4_294_967_000), narrow(500), 60.0),
            None
        );
        assert_eq!(bits_per_second(narrow(100), wide(1_000_000), 60.0), None);
        assert_eq!(bits_per_second(wide(0), wide(100), 0.0), None);
        assert_eq!(bits_per_second(wide(0), wide(u64::MAX), 0.001), None);
    }

    #[test]
    fn reboot() {
        assert!(rebooted(Some(500), Some(10)));
        assert!(!rebooted(Some(500), Some(600)));
        assert!(!rebooted(None, Some(600)));
    }

    #[test]
    fn errors_skip_reset_counters() {
        let before = InterfaceSample {
            rx_errors: Some(10),
            tx_errors: Some(500),
            ..InterfaceSample::default()
        };
        let after = InterfaceSample {
            rx_errors: Some(40),
            tx_errors: Some(3),
            ..InterfaceSample::default()
        };
        let found = rates(&before, &after, 30.0);
        let uncounted = Loss {
            per_minute: 60.0,
            percent: None,
        };
        assert_eq!((found.rx_errors, found.tx_errors), (Some(uncounted), None));
        let empty = InterfaceSample::default();
        assert_eq!(rates(&empty, &after, 30.0).rx_errors, None);
    }

    #[test]
    fn losses_are_a_share_of_their_own_direction() {
        let sample = |lost, rx, tx| InterfaceSample {
            rx_discards: Some(lost),
            tx_discards: Some(lost),
            rx_packets: rx,
            tx_packets: tx,
            ..InterfaceSample::default()
        };
        let before = sample(0, Some(wide(1000)), Some(narrow(4_294_967_000)));
        let after = sample(100, Some(wide(10_900)), Some(narrow(500)));
        let found = rates(&before, &after, 60.0);
        let one_percent = Loss {
            per_minute: 100.0,
            percent: Some(1.0),
        };
        // Counter paket 32-bit di arah keluar berputar.
        assert_eq!(
            (found.rx_discards, found.tx_discards),
            (Some(one_percent), None)
        );
        let idle = rates(&before, &before, 60.0).rx_discards;
        assert_eq!(idle.and_then(|l| l.percent), Some(0.0));
    }
}
