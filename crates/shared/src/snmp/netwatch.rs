//! `MIKROTIK-MIB::mtxrNetwatchTable`: hasil Netwatch di router MikroTik. Ada sejak RouterOS 7.25.

use std::collections::BTreeMap;
use std::slice;

use async_snmp::{Oid, Value, VarBind, oid};

use super::{MAX_REPETITIONS, MAX_ROWS, Session, SnmpError, clean_text, unsigned};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Satu ping per pemeriksaan, tanpa latensi.
    Simple,
    Icmp,
    Tcp,
    Http,
    Https,
    Dns,
    Other,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Icmp => "icmp",
            Self::Tcp => "tcp",
            Self::Http => "http",
            Self::Https => "https",
            Self::Dns => "dns",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Dimatikan, atau belum menyelesaikan satu pemeriksaan pun; mis. 5 menit pertama setelah router menyala.
    Unknown,
    Down,
    Up,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Down => "down",
            Self::Up => "up",
        }
    }
}

/// Satu baris Netwatch dan hasil pemeriksaan terakhirnya.
#[derive(Debug, Clone, PartialEq)]
pub struct Netwatch {
    pub name: Option<String>,
    pub host: String,
    pub kind: Kind,
    pub status: Status,
    /// Jumlah pemeriksaan; mulai dari nol lagi setelah router mulai ulang.
    pub tests: u32,
    /// Hanya untuk `icmp`.
    pub loss_percent: Option<f64>,
    /// Kosong bila tidak dijawab, atau jenisnya tidak melaporkan waktu.
    pub latency_ms: Option<f64>,
    pub http_status: Option<i32>,
}

impl Netwatch {
    /// Pengenal di dalam satu router. Nomor barisnya berganti bila Netwatch dihapus lalu dibuat lagi.
    pub fn key(&self) -> String {
        match &self.name {
            Some(name) => name.clone(),
            None => format!("{} {}", self.kind.as_str(), self.host),
        }
    }

    /// Sebab pemeriksaan terakhir gagal, untuk ditampilkan ke pengguna.
    pub fn failure(&self) -> String {
        const LIMIT: &str = "melewati batas di Netwatch";
        match (self.kind, self.latency_ms) {
            (Kind::Icmp, Some(ms)) => {
                let loss = self.loss_percent.unwrap_or_default();
                format!("{LIMIT}: loss {loss:.0}%, latensi {ms:.0} ms")
            }
            (Kind::Simple | Kind::Icmp, _) => "tidak menjawab ping".into(),
            (Kind::Tcp, None) => "port tidak tersambung".into(),
            (Kind::Http | Kind::Https, _) => match self.http_status {
                Some(code) => format!("HTTP {code}"),
                None => "tidak ada jawaban HTTP".into(),
            },
            (Kind::Dns, _) => "nama tidak bisa dicari di DNS".into(),
            (_, Some(ms)) => format!("{LIMIT}: {ms:.0} ms"),
            (Kind::Other, None) => "gagal menurut Netwatch".into(),
        }
    }
}

type Row = BTreeMap<u32, Value>;

impl Session {
    /// Semua Netwatch di router. Kosong bila belum ada, atau RouterOS-nya di bawah 7.25.
    pub async fn netwatch(&self) -> Result<Vec<Netwatch>, SnmpError> {
        // Dibaca sekaligus, bukan per kolom: isinya sedikit, dan status dengan angkanya jadi dari saat yang sama.
        // `bulk_walk` tidak bisa dipakai: tabel ini ada di ujung MIB, dan OID pada endOfMibView dari RouterOS
        // 7.25.3 ditolak pustakanya.
        let mut table = Table::default();
        let mut cursor = Some(entry());
        while let Some(oid) = cursor {
            let response = self
                .client
                .get_bulk(slice::from_ref(&oid), 0, MAX_REPETITIONS)
                .await?;
            cursor = table.take(oid, response.varbinds)?;
        }
        Ok(table.rows.values().filter_map(read).collect())
    }
}

fn entry() -> Oid {
    oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 26, 1, 1)
}

#[derive(Default)]
struct Table {
    rows: BTreeMap<u32, Row>,
    cells: usize,
}

impl Table {
    /// Simpan satu jawaban. Hasilnya OID untuk permintaan berikutnya, atau `None` bila tabelnya sudah habis.
    fn take(&mut self, mut last: Oid, cells: Vec<VarBind>) -> Result<Option<Oid>, SnmpError> {
        let entry = entry();
        if cells.is_empty() {
            return Err(SnmpError::Protocol("jawaban Netwatch kosong".into()));
        }
        for cell in cells {
            let Some([column, index]) = cell.oid.as_ref().strip_prefix(entry.as_ref()) else {
                return Ok(None);
            };
            if matches!(cell.value, Value::EndOfMibView) {
                return Ok(None);
            }
            // Tanpa ini, router yang mengulang jawabannya membuat pembacaan tidak pernah selesai.
            if cell.oid <= last || self.cells == MAX_ROWS {
                return Err(SnmpError::Protocol("urutan jawaban Netwatch salah".into()));
            }
            self.cells += 1;
            self.rows
                .entry(*index)
                .or_default()
                .insert(*column, cell.value);
            last = cell.oid;
        }
        Ok(Some(last))
    }
}

fn read(row: &Row) -> Option<Netwatch> {
    let integer = |column| match row.get(&column) {
        Some(Value::Integer(value)) => Some(*value),
        _ => None,
    };
    // Nama ikut terkirim ke grup WhatsApp, jadi tidak boleh membawa baris baru.
    let text = |column| {
        let raw = clean_text(row.get(&column)?.as_bytes()?);
        let text = raw.replace(char::is_control, " ").trim().to_owned();
        (!text.is_empty()).then_some(text)
    };
    // RouterOS menulis nol untuk waktu yang tidak ada.
    let millis = |column| {
        let micros = unsigned(row.get(&column)).filter(|v| *v > 0)?;
        Some(f64::from(micros) / 1000.0)
    };
    let kind = match integer(4)? {
        0 => Kind::Simple,
        1 => Kind::Icmp,
        2 => Kind::Tcp,
        3 => Kind::Http,
        4 => Kind::Https,
        5 => Kind::Dns,
        _ => Kind::Other,
    };
    let status = match integer(5)? {
        1 => Status::Down,
        2 => Status::Up,
        _ => Status::Unknown,
    };
    let tests = unsigned(row.get(&7))?;
    Some(Netwatch {
        name: text(2),
        host: text(3)?,
        kind,
        status,
        tests,
        loss_percent: unsigned(row.get(&12))
            .filter(|_| kind == Kind::Icmp && tests > 0)
            .map(|rate| f64::from(rate) / 10.0),
        latency_ms: match kind {
            Kind::Icmp => millis(13),
            Kind::Tcp => millis(18),
            Kind::Http | Kind::Https => millis(20),
            _ => None,
        },
        http_status: integer(19).filter(|code| *code > 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nilai yang sama dengan jawaban RouterOS 7.25.3.
    fn row(name: &str, host: &str, kind: i32, status: i32, extra: &[(u32, u32)]) -> Row {
        let mut row = Row::from([
            (2, Value::OctetString(name.to_owned().into())),
            (3, Value::OctetString(host.to_owned().into())),
            (4, Value::Integer(kind)),
            (5, Value::Integer(status)),
            (7, Value::Counter32(2)),
            (19, Value::Integer(0)),
        ]);
        for column in [12, 13, 18, 20] {
            row.insert(column, Value::Gauge32(0));
        }
        for (column, value) in extra {
            row.insert(*column, Value::Gauge32(*value));
        }
        row
    }

    #[test]
    fn the_table_ends_where_routeros_says_so() -> Result<(), SnmpError> {
        let cell = |column, index, value| VarBind::new(entry().child(column).child(index), value);
        let status = |index| cell(5, index, Value::Integer(2));
        let mut table = Table::default();
        let next = table.take(entry(), vec![status(1), status(4)])?;
        assert_eq!(next, Some(entry().child(5).child(4)));
        // Ujung MIB: OID-nya bukan OID terakhir, seperti jawaban RouterOS.
        let end = cell(5, 1, Value::EndOfMibView);
        let more = vec![status(7), end.clone(), end];
        assert_eq!(table.take(entry().child(5).child(4), more)?, None);
        assert_eq!(table.rows.keys().copied().collect::<Vec<_>>(), [1, 4, 7]);

        // Tabel sesudahnya, dan RouterOS lama yang tidak punya tabel ini.
        let other = VarBind::new(oid!(1, 3, 6, 1, 6, 3), Value::Integer(1));
        assert_eq!(Table::default().take(entry(), vec![other])?, None);
        let end = VarBind::new(entry(), Value::EndOfMibView);
        assert_eq!(Table::default().take(entry(), vec![end])?, None);

        let again = Table::default().take(entry().child(5).child(4), vec![status(4)]);
        assert!(again.is_err());
        assert!(Table::default().take(entry(), Vec::new()).is_err());
        Ok(())
    }

    #[test]
    fn rows_are_read_as_routeros_sends_them() {
        let ping = read(&row("Google DNS", "8.8.8.8", 1, 2, &[(13, 18_031)]));
        assert_eq!(
            ping,
            Some(Netwatch {
                name: Some("Google DNS".into()),
                host: "8.8.8.8".into(),
                kind: Kind::Icmp,
                status: Status::Up,
                tests: 2,
                loss_percent: Some(0.0),
                latency_ms: Some(18.031),
                http_status: None,
            })
        );
        let port = read(&row("WhatsApp", "57.144.145.32", 2, 2, &[(18, 17_468)]));
        assert_eq!(
            port.map(|p| (p.latency_ms, p.loss_percent)),
            Some((Some(17.468), None))
        );
        // Tanpa nama dan tanpa waktu.
        let simple = read(&row("", "8.8.4.4", 0, 2, &[]));
        assert_eq!(
            simple.map(|p| (p.key(), p.latency_ms, p.loss_percent)),
            Some(("simple 8.8.4.4".into(), None, None))
        );
        assert_eq!(
            read(&row("Dimatikan", "1.1.1.1", 1, 0, &[])).map(|p| p.status),
            Some(Status::Unknown)
        );
        let odd = read(&row(" Meta\n[UP] palsu ", "1.1.1.1", 9, 2, &[]));
        assert_eq!(
            odd.map(|p| (p.key(), p.kind)),
            Some(("Meta [UP] palsu".into(), Kind::Other))
        );
        // Kolom wajib tidak ada.
        assert_eq!(read(&Row::new()), None);
    }

    #[test]
    fn failures_say_what_was_wrong() {
        for (kind, extra, expected) in [
            (0, &[][..], "tidak menjawab ping"),
            (1, &[(12, 1000)], "tidak menjawab ping"),
            (
                1,
                &[(12, 400), (13, 180_400)],
                "melewati batas di Netwatch: loss 40%, latensi 180 ms",
            ),
            (2, &[], "port tidak tersambung"),
            (2, &[(18, 1_500_000)], "melewati batas di Netwatch: 1500 ms"),
            (4, &[], "tidak ada jawaban HTTP"),
            (5, &[], "nama tidak bisa dicari di DNS"),
        ] {
            let text = read(&row("X", "8.8.8.8", kind, 1, extra)).map(|p| p.failure());
            assert_eq!(text.as_deref(), Some(expected));
        }
        let mut web = row("X", "8.8.8.8", 3, 1, &[(20, 90_000)]);
        web.insert(19, Value::Integer(503));
        assert_eq!(read(&web).map(|p| p.failure()).as_deref(), Some("HTTP 503"));
    }
}
