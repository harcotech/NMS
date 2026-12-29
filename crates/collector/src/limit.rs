//! Pembatas laju per perangkat, supaya satu switch yang membanjiri log tidak menjatuhkan database.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use uuid::Uuid;

const WINDOW: Duration = Duration::from_secs(1);
/// Badai dianggap selesai setelah selama ini tidak melewati batas.
const CALM: Duration = Duration::from_secs(10);
const DEBUG: i16 = 7;
pub const ERROR: i16 = 3;

#[derive(Default)]
struct Bucket {
    start: Option<Instant>,
    count: u32,
    /// Jatah tambahan yang terpakai: error, dan event port.
    extra: [u32; 2],
    storm_until: Option<Instant>,
}

/// Pengirim yang belum terdaftar berbagi satu jatah, jadi ukuran peta tidak bisa dipompa dari luar.
pub struct Limiter {
    limit: u32,
    buckets: HashMap<Option<Uuid>, Bucket>,
}

impl Limiter {
    pub fn new(limit: u32) -> Self {
        Self {
            limit,
            buckets: HashMap::new(),
        }
    }

    /// Selama badai, `debug` dibuang lebih dulu. Error dan event port masing-masing punya jatah tambahan
    /// sebesar batas, jadi tidak tersisih oleh banjir log biasa.
    pub fn admit(
        &mut self,
        device: Option<Uuid>,
        severity: Option<i16>,
        link: bool,
        now: Instant,
    ) -> bool {
        let bucket = self.buckets.entry(device).or_default();
        if bucket.start.is_none_or(|start| now - start >= WINDOW) {
            bucket.start = Some(now);
            bucket.count = 0;
            bucket.extra = [0; 2];
        }
        let storm = bucket.storm_until.is_some_and(|until| until > now);
        bucket.count = bucket.count.saturating_add(1);
        let within = bucket.count <= self.limit;
        if !within {
            bucket.storm_until = Some(now + CALM);
        }
        if within && !(storm && severity == Some(DEBUG) && !link) {
            return true;
        }
        if !link && severity.is_none_or(|s| s > ERROR) {
            return false;
        }
        bucket.extra.get_mut(usize::from(link)).is_some_and(|used| {
            *used += 1;
            *used <= self.limit
        })
    }

    /// Perangkat yang sedang membanjiri log.
    pub fn storms(&self, now: Instant) -> Vec<Uuid> {
        self.buckets
            .iter()
            .filter(|(_, b)| b.storm_until.is_some_and(|until| until > now))
            .filter_map(|(device, _)| *device)
            .collect()
    }

    /// Lupakan perangkat yang sudah tidak ada.
    pub fn retain(&mut self, known: impl Fn(&Uuid) -> bool) {
        self.buckets
            .retain(|device, _| device.as_ref().is_none_or(&known));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_noisy_device_is_limited_alone() {
        let mut limiter = Limiter::new(10);
        let (noisy, quiet) = (Some(Uuid::from_u128(1)), Some(Uuid::from_u128(2)));
        let now = Instant::now();
        let mut admitted = |device, severity, link, times: usize, at| {
            (0..times)
                .filter(|_| limiter.admit(device, severity, link, at))
                .count()
        };
        assert_eq!(admitted(noisy, Some(6), false, 1000, now), 10);
        // Error dan event port tetap masuk, tetapi juga terbatas.
        assert_eq!(admitted(noisy, Some(3), false, 1000, now), 10);
        assert_eq!(admitted(noisy, Some(6), true, 1000, now), 10);
        assert_eq!(admitted(quiet, Some(6), false, 5, now), 5);

        // Detik berikutnya jatahnya baru, tetapi debug ditahan sampai tenang.
        let next = now + WINDOW;
        assert_eq!(admitted(noisy, Some(7), false, 5, next), 0);
        assert_eq!(admitted(noisy, Some(6), false, 5, next), 5);
        let calm = now + CALM + WINDOW;
        assert_eq!(admitted(noisy, Some(7), false, 5, calm), 5);
    }

    #[test]
    fn storms_name_only_known_devices_and_end() {
        let mut limiter = Limiter::new(1);
        let device = Uuid::from_u128(1);
        let now = Instant::now();
        for _ in 0..2 {
            limiter.admit(Some(device), None, false, now);
            limiter.admit(None, None, false, now);
        }
        assert_eq!(limiter.storms(now), [device]);
        assert!(limiter.storms(now + CALM).is_empty());
        limiter.retain(|_| false);
        assert!(limiter.storms(now).is_empty());
    }
}
