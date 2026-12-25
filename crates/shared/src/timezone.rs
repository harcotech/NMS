//! Tampilan waktu untuk pesan dan log operator. Database tetap menyimpan UTC.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use time::OffsetDateTime;

use crate::AppError;

#[derive(Clone, Debug)]
pub struct AppTimezone(TimeZone);

impl AppTimezone {
    /// Nama IANA, mis. `Asia/Jakarta`. Datanya tertanam, jadi tidak bergantung pada isi container.
    pub fn parse(name: &str) -> Result<Self, AppError> {
        TimeZone::get(name).map(Self).map_err(|_| AppError::Config {
            name: "APP_TIMEZONE",
            reason: format!("'{name}' bukan zona waktu IANA, mis. Asia/Jakarta"),
        })
    }

    /// Nama IANA, untuk klien yang memformat waktunya sendiri.
    pub fn name(&self) -> &str {
        self.0.iana_name().unwrap_or("UTC")
    }

    /// `2026-12-25 10:15:42 WIB`
    pub fn date_time(&self, at: OffsetDateTime) -> Result<String, AppError> {
        self.format(at, "%Y-%m-%d %H:%M:%S %Z")
    }

    /// `10:15:42 WIB`
    pub fn clock(&self, at: OffsetDateTime) -> Result<String, AppError> {
        self.format(at, "%H:%M:%S %Z")
    }

    /// Waktu lokal tanpa zona, seperti di syslog. Tanpa tahun, dipilih tahun yang paling dekat dengan `near`.
    pub fn resolve(
        &self,
        year: Option<i16>,
        (month, day): (i8, i8),
        (hour, minute, second): (i8, i8, i8),
        near: OffsetDateTime,
    ) -> Option<OffsetDateTime> {
        let base = i16::try_from(near.year()).ok()?;
        let years = year.map_or_else(|| vec![base - 1, base, base + 1], |y| vec![y]);
        years
            .into_iter()
            .filter_map(|year| {
                let local =
                    jiff::civil::DateTime::new(year, month, day, hour, minute, second, 0).ok()?;
                let at = self.0.to_timestamp(local).ok()?;
                OffsetDateTime::from_unix_timestamp(at.as_second()).ok()
            })
            .min_by_key(|at| (*at - near).abs())
    }

    fn format(&self, at: OffsetDateTime, pattern: &str) -> Result<String, AppError> {
        let at = Timestamp::from_second(at.unix_timestamp())
            .map_err(|_| AppError::Inconsistent("waktu di luar rentang"))?;
        Ok(at.to_zoned(self.0.clone()).strftime(pattern).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn shows_local_time_with_its_label() -> Result<(), AppError> {
        let at = datetime!(2026-12-25 03:15:42.900 UTC);
        let wib = AppTimezone::parse("Asia/Jakarta")?;
        assert_eq!(wib.date_time(at)?, "2026-12-25 10:15:42 WIB");
        assert_eq!(wib.clock(at)?, "10:15:42 WIB");
        // Tengah malam WIB sudah berganti hari, UTC belum.
        assert_eq!(
            wib.date_time(datetime!(2026-12-25 17:00 UTC))?,
            "2026-12-26 00:00:00 WIB"
        );
        let wit = AppTimezone::parse("Asia/Jayapura")?;
        assert_eq!(wit.clock(at)?, "12:15:42 WIT");
        Ok(())
    }

    #[test]
    fn local_time_without_a_year_uses_the_nearest_one() -> Result<(), AppError> {
        let wib = AppTimezone::parse("Asia/Jakarta")?;
        let near = datetime!(2027-01-01 00:10 UTC);
        assert_eq!(
            wib.resolve(None, (12, 31), (23, 59, 58), near),
            Some(datetime!(2026-12-31 16:59:58 UTC))
        );
        assert_eq!(
            wib.resolve(Some(2020), (1, 1), (7, 0, 0), near),
            Some(datetime!(2020-01-01 00:00 UTC))
        );
        assert_eq!(wib.resolve(None, (2, 31), (0, 0, 0), near), None);
        Ok(())
    }

    #[test]
    fn unknown_zones_are_rejected() {
        for name in ["", "WIB", "Asia/Medan-Kota"] {
            assert!(AppTimezone::parse(name).is_err(), "{name}");
        }
    }
}
