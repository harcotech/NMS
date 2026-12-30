//! Status ketersediaan perangkat dan aturan alert.

use std::collections::HashMap;
use std::time::Duration;

use sqlx::PgPool;
use uuid::Uuid;

pub const DEVICE_DOWN: &str = "device_down";
pub const INTERFACE_DOWN: &str = "interface_down";
pub const HIGH_UTILIZATION: &str = "high_utilization";
pub const INTERFACE_ERRORS: &str = "interface_errors";
pub const HIGH_CPU: &str = "high_cpu";
pub const HIGH_MEMORY: &str = "high_memory";
pub const HIGH_TEMPERATURE: &str = "high_temperature";
pub const ONU_DROP: &str = "onu_drop";

/// Alert baru selesai setelah nilainya turun di bawah 90% ambang, supaya tidak bolak-balik.
const CLEAR_RATIO: f64 = 0.9;
const DEFAULT_FAILURES: i32 = 3;
/// CPU dinilai dari rata-ratanya, supaya lonjakan sesaat, mis. saat backup atau speedtest, tidak dikabarkan.
const CPU_WINDOW: Duration = Duration::from_secs(300);
/// OLT tidak selalu mencatat semua ONU putus pada saat yang sama.
const ONU_WINDOW: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Rule {
    device_id: Option<Uuid>,
    rule_type: String,
    pub severity: String,
    pub threshold: Option<f64>,
    enabled: bool,
}

#[derive(Debug, Default)]
pub struct Rules(HashMap<(Option<Uuid>, String), Rule>);

impl Rules {
    pub async fn load(db: &PgPool) -> Result<Self, sqlx::Error> {
        let rules: Vec<Rule> = sqlx::query_as(
            "SELECT device_id, rule_type, severity, threshold, enabled FROM alert_rules",
        )
        .fetch_all(db)
        .await?;
        Ok(Self(
            rules
                .into_iter()
                .map(|r| ((r.device_id, r.rule_type.clone()), r))
                .collect(),
        ))
    }

    fn find(&self, device: Uuid, rule: &str) -> Option<&Rule> {
        self.0
            .get(&(Some(device), rule.to_owned()))
            .or_else(|| self.0.get(&(None, rule.to_owned())))
    }

    /// Aturan aktif untuk perangkat; aturan khusus perangkat menimpa aturan global.
    pub fn get(&self, device: Uuid, rule: &str) -> Option<&Rule> {
        self.find(device, rule).filter(|r| r.enabled)
    }

    /// Ambang gagal tetap berlaku untuk status meski alert-nya dimatikan.
    pub fn failures_before_down(&self, device: Uuid) -> i32 {
        self.find(device, DEVICE_DOWN)
            .and_then(|r| r.threshold)
            .map_or(DEFAULT_FAILURES, |t| (t as i32).max(1))
    }
}

/// Status dan jumlah kegagalan berikutnya. Satu keberhasilan cukup untuk kembali `up`.
pub fn availability(status: &str, failures: i32, reachable: bool, limit: i32) -> (&str, i32) {
    if reachable {
        return ("up", 0);
    }
    let failures = failures.saturating_add(1);
    (if failures >= limit { "down" } else { status }, failures)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Raise,
    /// Biarkan apa adanya: alert yang sudah ada tetap aktif, tetapi tidak dibuat baru.
    Keep,
    Clear,
}

pub fn level(value: Option<f64>, threshold: Option<f64>) -> Verdict {
    match (value, threshold) {
        (_, None) => Verdict::Clear,
        (None, _) => Verdict::Keep,
        (Some(v), Some(t)) if v >= t => Verdict::Raise,
        (Some(v), Some(t)) if v >= t * CLEAR_RATIO => Verdict::Keep,
        _ => Verdict::Clear,
    }
}

/// ONU yang putus di satu PON.
#[derive(Debug, Clone, Copy)]
pub struct Drops {
    /// Baru putus di pembacaan ini.
    pub fresh: i64,
    /// Putus dalam `onu_window` terakhir, termasuk yang baru.
    pub recent: i64,
    /// Putus di sekitar waktu alert yang masih terbuka, dan belum kembali.
    pub affected: i64,
    pub online: i64,
}

/// PON kecil yang kehilangan semua ONU-nya juga dikabarkan, walau jumlahnya di bawah batas.
/// Selesai setelah sebagian besar kembali; sisanya biasanya modem yang memang dimatikan.
pub fn onu_drop(drops: &Drops, limit: Option<f64>) -> Verdict {
    let Some(limit) = limit else {
        return Verdict::Clear;
    };
    let all_gone = drops.online == 0;
    if drops.fresh > 0 && (drops.recent as f64 >= limit || all_gone && drops.recent > 1) {
        Verdict::Raise
    } else if drops.affected > 0 && (all_gone || drops.affected as f64 * 2.0 >= limit) {
        Verdict::Keep
    } else {
        Verdict::Clear
    }
}

/// Rentang yang dianggap bersamaan: sedikitnya dua pembacaan.
pub fn onu_window(interval: Duration) -> Duration {
    ONU_WINDOW.max(interval * 2)
}

/// Rentang rata-rata CPU untuk satu interval polling: sedikitnya dua sampel.
pub fn cpu_window(interval: Duration) -> Duration {
    CPU_WINDOW.max(interval * 2)
}

/// `oldest` adalah umur sampel tertua di dalam `window`. Rata-rata dari sampel yang baru mencakup sebagian kecil
/// rentangnya, mis. tepat setelah perangkat ditambahkan, belum boleh memicu alert.
pub fn covers(window: Duration, interval: Duration, oldest: Duration) -> bool {
    oldest + interval * 3 / 2 >= window
}

/// Hanya link yang tadinya `up` yang memicu alert, jadi port kosong tidak berisik.
pub fn link(previous: Option<i16>, admin: Option<i16>, oper: Option<i16>) -> Verdict {
    const UP: i16 = 1;
    match (admin, oper) {
        (_, Some(UP)) => Verdict::Clear,
        (Some(admin), _) if admin != UP => Verdict::Clear,
        (_, None) => Verdict::Keep,
        _ if previous == Some(UP) => Verdict::Raise,
        _ => Verdict::Keep,
    }
}

/// RX dalam dBm; makin negatif makin lemah. Tingkatnya `critical` atau `warning`.
/// Alert selesai setelah membaik 1 dB di atas batas, supaya tidak bolak-balik.
pub fn optical(
    rx: Option<f32>,
    warn: Option<f32>,
    critical: Option<f32>,
) -> (Verdict, &'static str) {
    const MARGIN: f32 = 1.0;
    let below = |limit: Option<f32>, margin| rx.zip(limit).is_some_and(|(rx, l)| rx <= l + margin);
    let verdict = match (warn.or(critical), rx) {
        (None, _) => return (Verdict::Clear, "warning"),
        (_, None) => return (Verdict::Keep, "warning"),
        _ if below(critical, 0.0) => return (Verdict::Raise, "critical"),
        _ if below(warn, 0.0) => Verdict::Raise,
        _ if below(warn, MARGIN) || below(critical, MARGIN) => Verdict::Keep,
        _ => Verdict::Clear,
    };
    (verdict, "warning")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optical_limits_have_a_margin() {
        let at = |rx| optical(rx, Some(-20.0), Some(-25.0));
        assert_eq!(at(Some(-18.9)).0, Verdict::Clear);
        assert_eq!(at(Some(-19.5)).0, Verdict::Keep);
        assert_eq!(at(Some(-20.0)), (Verdict::Raise, "warning"));
        assert_eq!(at(Some(-25.0)), (Verdict::Raise, "critical"));
        assert_eq!(at(None).0, Verdict::Keep);
        assert_eq!(optical(Some(-40.0), None, None).0, Verdict::Clear);
        assert_eq!(optical(Some(-24.5), None, Some(-25.0)).0, Verdict::Keep);
    }

    #[test]
    fn device_goes_down_only_after_consecutive_failures() {
        let mut state = ("up".to_owned(), 0);
        let mut seen = Vec::new();
        for reachable in [false, false, true, false, false, false, false, true] {
            let (status, failures) = availability(&state.0, state.1, reachable, 3);
            state = (status.to_owned(), failures);
            seen.push(state.0.clone());
        }
        assert_eq!(seen, ["up", "up", "up", "up", "up", "down", "down", "up"]);
        assert_eq!(availability("unknown", 0, false, 3), ("unknown", 1));
    }

    #[test]
    fn level_has_hysteresis() {
        let at = |v| level(v, Some(80.0));
        assert_eq!(at(Some(80.0)), Verdict::Raise);
        assert_eq!(at(Some(75.0)), Verdict::Keep);
        assert_eq!(at(Some(71.0)), Verdict::Clear);
        assert_eq!(at(None), Verdict::Keep);
        assert_eq!(level(Some(99.0), None), Verdict::Clear);
    }

    #[test]
    fn cpu_needs_samples_over_the_whole_window() {
        let seconds = Duration::from_secs;
        assert_eq!(cpu_window(seconds(60)), seconds(300));
        assert_eq!(cpu_window(seconds(600)), seconds(1200));
        let enough = |interval, oldest| {
            covers(
                cpu_window(seconds(interval)),
                seconds(interval),
                seconds(oldest),
            )
        };
        assert!(!enough(60, 0));
        assert!(!enough(60, 180));
        assert!(enough(60, 238));
        assert!(!enough(10, 200));
        assert!(enough(10, 290));
        assert!(!enough(600, 0));
        assert!(enough(600, 595));
    }

    #[test]
    fn link_alerts_only_on_transition() {
        assert_eq!(link(Some(1), Some(1), Some(2)), Verdict::Raise);
        assert_eq!(link(Some(2), Some(1), Some(2)), Verdict::Keep);
        assert_eq!(link(None, Some(1), Some(2)), Verdict::Keep);
        assert_eq!(link(Some(2), Some(1), Some(1)), Verdict::Clear);
        assert_eq!(link(Some(1), Some(2), Some(2)), Verdict::Clear);
    }

    #[test]
    fn many_onus_must_drop_together() {
        let judge = |fresh, recent, affected, online| {
            let drops = Drops {
                fresh,
                recent,
                affected,
                online,
            };
            onu_drop(&drops, Some(5.0))
        };
        // Satu per satu, seperti modem yang dimatikan pelanggannya.
        assert_eq!(judge(1, 1, 0, 20), Verdict::Clear);
        assert_eq!(judge(1, 4, 0, 20), Verdict::Clear);
        assert_eq!(judge(4, 5, 0, 20), Verdict::Raise);
        // Tidak ada yang baru putus: alert yang ditutup pengguna tidak dibuka lagi.
        assert_eq!(judge(0, 5, 0, 20), Verdict::Clear);
        // PON kecil yang mati seluruhnya, tetapi bukan PON berisi satu ONU.
        assert_eq!(judge(2, 2, 0, 0), Verdict::Raise);
        assert_eq!(judge(1, 1, 0, 0), Verdict::Clear);
        // Menunggu sebagian besar kembali.
        assert_eq!(judge(0, 0, 3, 18), Verdict::Keep);
        assert_eq!(judge(0, 0, 2, 19), Verdict::Clear);
        assert_eq!(judge(0, 0, 2, 0), Verdict::Keep);
        let off = Drops {
            fresh: 9,
            recent: 9,
            affected: 9,
            online: 0,
        };
        assert_eq!(onu_drop(&off, None), Verdict::Clear);
        assert_eq!(onu_window(Duration::from_secs(60)), ONU_WINDOW);
        assert_eq!(onu_window(Duration::from_secs(300)).as_secs(), 600);
    }
}
