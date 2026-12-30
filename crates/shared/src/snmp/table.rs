//! Tabel kecil, dibaca sekaligus dan bukan per kolom, supaya semua nilainya dari saat yang sama.
//!
//! `bulk_walk` tidak dipakai di sini: OID pada endOfMibView dari RouterOS 7.25.3 ditolak pustakanya, dan tabel
//! yang dekat ujung MIB selalu mengenainya.

use std::collections::BTreeMap;
use std::slice;

use async_snmp::{Oid, Value, VarBind};

use super::{MAX_REPETITIONS, MAX_ROWS, Session, SnmpError};

/// Nomor kolom ke nilainya.
pub(super) type Row = BTreeMap<u32, Value>;

impl Session {
    /// Isi tabel di bawah `entry`, dari nomor baris ke barisnya. Hanya untuk tabel yang nomor barisnya satu angka.
    /// Kosong bila perangkat tidak punya tabel itu.
    pub(super) async fn rows(&self, entry: Oid) -> Result<BTreeMap<u32, Row>, SnmpError> {
        let mut table = Table::new(entry.clone());
        let mut cursor = Some(entry);
        while let Some(oid) = cursor {
            let response = self
                .client
                .get_bulk(slice::from_ref(&oid), 0, MAX_REPETITIONS)
                .await?;
            cursor = table.take(oid, response.varbinds)?;
        }
        Ok(table.rows)
    }
}

struct Table {
    entry: Oid,
    rows: BTreeMap<u32, Row>,
    cells: usize,
}

impl Table {
    fn new(entry: Oid) -> Self {
        Self {
            entry,
            rows: BTreeMap::new(),
            cells: 0,
        }
    }

    /// Simpan satu jawaban. Hasilnya OID untuk permintaan berikutnya, atau `None` bila tabelnya sudah habis.
    fn take(&mut self, mut last: Oid, cells: Vec<VarBind>) -> Result<Option<Oid>, SnmpError> {
        let wrong = |what| SnmpError::Protocol(format!("tabel {}: {what}", self.entry));
        if cells.is_empty() {
            return Err(wrong("jawabannya kosong"));
        }
        for cell in cells {
            let Some([column, index]) = cell.oid.as_ref().strip_prefix(self.entry.as_ref()) else {
                return Ok(None);
            };
            if matches!(cell.value, Value::EndOfMibView) {
                return Ok(None);
            }
            // Tanpa ini, perangkat yang mengulang jawabannya membuat pembacaan tidak pernah selesai.
            if cell.oid <= last || self.cells == MAX_ROWS {
                return Err(wrong("urutan jawabannya salah"));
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

#[cfg(test)]
mod tests {
    use async_snmp::oid;

    use super::*;

    #[test]
    fn a_table_ends_where_the_device_says_so() -> Result<(), SnmpError> {
        let entry = || oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 26, 1, 1);
        let new = || Table::new(entry());
        let cell = |column, index, value| VarBind::new(entry().child(column).child(index), value);
        let status = |index| cell(5, index, Value::Integer(2));
        let mut table = new();
        let next = table.take(entry(), vec![status(1), status(4)])?;
        assert_eq!(next, Some(entry().child(5).child(4)));
        // Ujung MIB: OID-nya bukan OID terakhir, seperti jawaban RouterOS.
        let end = cell(5, 1, Value::EndOfMibView);
        let more = vec![status(7), end.clone(), end];
        assert_eq!(table.take(entry().child(5).child(4), more)?, None);
        assert_eq!(table.rows.keys().copied().collect::<Vec<_>>(), [1, 4, 7]);

        // Tabel sesudahnya, dan perangkat yang tidak punya tabel ini.
        let other = VarBind::new(oid!(1, 3, 6, 1, 6, 3), Value::Integer(1));
        assert_eq!(new().take(entry(), vec![other])?, None);
        let end = VarBind::new(entry(), Value::EndOfMibView);
        assert_eq!(new().take(entry(), vec![end])?, None);

        let again = new().take(entry().child(5).child(4), vec![status(4)]);
        assert!(again.is_err());
        assert!(new().take(entry(), Vec::new()).is_err());
        Ok(())
    }
}
