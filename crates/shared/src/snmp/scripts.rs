//! Skrip RouterOS yang dijalankan lewat SNMP. Satu-satunya tempat NMS menulis ke perangkat.

use async_snmp::{Value, oid};

use super::{Session, SnmpError, clean_text};

impl Session {
    /// Nomor skrip bernama `name`. Nomornya tidak berubah selama skripnya tidak dibuat ulang.
    pub async fn find_script(&self, name: &str) -> Result<Option<i32>, SnmpError> {
        let table = oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 8, 1, 1);
        let names = self.column(&table, 2).await?;
        Ok(names
            .into_iter()
            .find_map(|(number, value)| (clean_text(value.as_bytes()?) == name).then_some(number)))
    }

    pub async fn run_script(&self, number: i32) -> Result<(), SnmpError> {
        let script = oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 8, 1, 1, 3).child(number.unsigned_abs());
        self.client.set(&script, Value::Integer(1)).await?;
        Ok(())
    }

    /// `ifName` satu port.
    pub async fn port_name(&self, if_index: i32) -> Result<Option<String>, SnmpError> {
        let name = oid!(1, 3, 6, 1, 2, 1, 31, 1, 1, 1, 1).child(if_index.unsigned_abs());
        let response = self.client.get_many(&[name]).await?;
        Ok(response
            .varbinds
            .first()
            .and_then(|vb| vb.value.as_bytes())
            .map(clean_text))
    }
}
