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

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Rates {
    pub rx_bps: Option<i64>,
    pub tx_bps: Option<i64>,
    /// Error dan discard, dua arah, per menit.
    pub errors_per_minute: Option<f64>,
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

pub fn rates(previous: &InterfaceSample, current: &InterfaceSample, seconds: f64) -> Rates {
    let bps = |p: Option<Counter>, c: Option<Counter>| bits_per_second(p?, c?, seconds);
    let errors = |s: &InterfaceSample| [s.rx_errors, s.tx_errors, s.rx_discards, s.tx_discards];
    let deltas: Vec<u32> = errors(previous)
        .into_iter()
        .zip(errors(current))
        .filter_map(|(p, c)| c?.checked_sub(p?))
        .collect();
    let total: f64 = deltas.iter().copied().map(f64::from).sum();
    Rates {
        rx_bps: bps(previous.rx, current.rx),
        tx_bps: bps(previous.tx, current.tx),
        errors_per_minute: (!deltas.is_empty() && seconds > 0.0).then_some(total * 60.0 / seconds),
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
        assert_eq!(rates(&before, &after, 30.0).errors_per_minute, Some(60.0));
        let empty = InterfaceSample::default();
        assert_eq!(rates(&empty, &after, 30.0).errors_per_minute, None);
    }
}
