//! Penanda halaman untuk daftar yang terus bertambah. Berbeda dari `offset`, halaman dalam tetap murah dan
//! tidak bergeser saat baris baru masuk.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// Baris terakhir yang sudah dikirim, berbentuk `<mikrodetik>-<id>`. Klien cukup mengembalikannya apa adanya.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Cursor {
    pub at: OffsetDateTime,
    pub id: i64,
}

impl From<Cursor> for String {
    fn from(cursor: Cursor) -> Self {
        format!("{}-{}", cursor.at.unix_timestamp_nanos() / 1000, cursor.id)
    }
}

impl TryFrom<String> for Cursor {
    type Error = &'static str;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        let parse = || {
            let (micros, id) = raw.split_once('-')?;
            let nanos = i128::from(micros.parse::<u64>().ok()?) * 1000;
            Some(Self {
                at: OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?,
                id: id.parse().ok()?,
            })
        };
        parse().ok_or("cursor tidak valid")
    }
}

/// Baris diminta satu lebih banyak dari `limit`; kelebihannya berarti masih ada halaman berikutnya.
pub fn next<T>(items: &mut Vec<T>, limit: i64, cursor: impl Fn(&T) -> Cursor) -> Option<Cursor> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    if items.len() <= limit {
        return None;
    }
    items.truncate(limit);
    items.last().map(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_survive_a_round_trip() {
        let raw = "1766650000123456-42".to_owned();
        assert_eq!(Cursor::try_from(raw.clone()).map(String::from), Ok(raw));
        for bad in ["", "1", "-1-2", "x-1", "1-x", "18446744073709551615-1"] {
            assert!(Cursor::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }
}
