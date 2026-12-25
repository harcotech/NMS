//! Pembacaan SFP (DOM/DDM). Tiap vendor punya tabel sendiri, jadi dipilih lewat `sysObjectID`.
//!
//! Nilai yang tidak dilaporkan perangkat selalu `None`, tidak pernah nol.

use std::collections::BTreeMap;

use async_snmp::{Oid, Value, oid};

use super::{InterfaceSample, Session, SnmpError, clean_text};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Optics {
    pub if_index: i32,
    pub vendor: Option<String>,
    pub part_number: Option<String>,
    pub serial: Option<String>,
    pub wavelength_nm: Option<f32>,
    pub temperature_c: Option<f32>,
    pub voltage_v: Option<f32>,
    pub tx_bias_ma: Option<f32>,
    pub tx_power_dbm: Option<f32>,
    pub rx_power_dbm: Option<f32>,
}

impl Optics {
    /// SFP melaporkan diagnostik.
    pub fn is_supported(&self) -> bool {
        [
            self.temperature_c,
            self.voltage_v,
            self.tx_power_dbm,
            self.rx_power_dbm,
        ]
        .iter()
        .any(Option::is_some)
    }
}

/// Satu kolom tabel: indeks baris ke nilainya.
type Column = BTreeMap<Vec<u32>, Value>;

trait OpticsAdapter: Send + Sync {
    /// Kolom yang harus dibaca; hasilnya diberikan ke `read` dengan urutan yang sama.
    fn columns(&self) -> Vec<Oid>;
    fn read(&self, columns: &[Column], ports: &[InterfaceSample]) -> Vec<Optics>;
}

fn adapter(sys_object_id: Option<&str>) -> Box<dyn OpticsAdapter> {
    let vendor = sys_object_id
        .and_then(|id| id.strip_prefix("1.3.6.1.4.1."))
        .and_then(|rest| rest.split('.').next());
    match vendor {
        Some("14988") => Box::new(MikroTik),
        Some("9") => Box::new(EntitySensor { cisco: true }),
        _ => Box::new(EntitySensor { cisco: false }),
    }
}

impl Session {
    /// Kosong bila perangkat tidak punya SFP atau tidak melaporkannya.
    pub async fn optics(
        &self,
        sys_object_id: Option<&str>,
        ports: &[InterfaceSample],
    ) -> Result<Vec<Optics>, SnmpError> {
        let adapter = adapter(sys_object_id);
        let mut columns = Vec::new();
        for root in adapter.columns() {
            let rows = self
                .client
                .bulk_walk_default(root.clone())?
                .collect()
                .await?;
            let column: Column = rows
                .into_iter()
                .filter_map(|vb| {
                    let index = vb.oid.as_ref().strip_prefix(root.as_ref())?;
                    Some((index.to_vec(), vb.value))
                })
                .collect();
            // Kolom pertama menentukan ada tidaknya sensor; sisanya bisa sangat besar.
            if columns.is_empty() && column.is_empty() {
                return Ok(Vec::new());
            }
            columns.push(column);
        }
        Ok(adapter.read(&columns, ports))
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Integer(v) => Some((*v).into()),
        Value::Gauge32(v) | Value::Counter32(v) => Some((*v).into()),
        _ => None,
    }
}

fn label(value: Option<&Value>) -> Option<String> {
    let text = clean_text(value?.as_bytes()?).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// `MIKROTIK-MIB::mtxrOpticalTable`.
struct MikroTik;

impl OpticsAdapter for MikroTik {
    fn columns(&self) -> Vec<Oid> {
        let table = oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 19, 1, 1);
        [2, 5, 6, 7, 8, 9, 10, 11, 12]
            .iter()
            .map(|c| table.child(*c))
            .collect()
    }

    fn read(&self, columns: &[Column], ports: &[InterfaceSample]) -> Vec<Optics> {
        let [
            names,
            wave,
            temperature,
            voltage,
            bias,
            tx,
            rx,
            vendor,
            serial,
        ] = columns
        else {
            return Vec::new();
        };
        names
            .iter()
            .filter_map(|(row, name)| {
                // Tabel ini punya indeks sendiri, jadi port dicocokkan lewat nama.
                let name = label(Some(name))?;
                let port = ports
                    .iter()
                    .find(|p| p.name.as_ref() == Some(&name) || p.descr.as_ref() == Some(&name))?;
                // SFP yang menyala tidak mungkin 0 volt: modul kosong atau tanpa DDM.
                let powered = number(voltage.get(row)).is_some_and(|v| v > 0.0);
                let scaled = |column: &Column, divisor: f64| {
                    number(column.get(row)).map(|v| (v / divisor) as f32)
                };
                let live = |column, divisor| scaled(column, divisor).filter(|_| powered);
                Some(Optics {
                    if_index: port.index,
                    vendor: label(vendor.get(row)),
                    part_number: None,
                    serial: label(serial.get(row)),
                    wavelength_nm: scaled(wave, 100.0).filter(|w| *w > 0.0),
                    temperature_c: live(temperature, 1.0),
                    voltage_v: live(voltage, 1000.0),
                    tx_bias_ma: live(bias, 1.0),
                    tx_power_dbm: live(tx, 1000.0),
                    rx_power_dbm: live(rx, 1000.0),
                })
            })
            // Baris tanpa modul sama sekali.
            .filter(|o| o.is_supported() || o.vendor.is_some() || o.serial.is_some())
            .collect()
    }
}

/// `ENTITY-SENSOR-MIB`, dan versi Cisco yang menambah satuan dBm.
struct EntitySensor {
    cisco: bool,
}

const VOLTS: i32 = 4;
const AMPERES: i32 = 5;
const WATTS: i32 = 6;
const CELSIUS: i32 = 8;
const CISCO_DBM: i32 = 14;
const MODULE: f64 = 9.0;
/// Batas penelusuran induk, supaya tabel yang melingkar tidak menggantung.
const MAX_DEPTH: usize = 10;

impl OpticsAdapter for EntitySensor {
    fn columns(&self) -> Vec<Oid> {
        let sensor = if self.cisco {
            oid!(1, 3, 6, 1, 4, 1, 9, 9, 91, 1, 1, 1, 1)
        } else {
            oid!(1, 3, 6, 1, 2, 1, 99, 1, 1, 1)
        };
        let entity = oid!(1, 3, 6, 1, 2, 1, 47, 1, 1, 1, 1);
        let mut columns: Vec<Oid> = (1..=5).map(|c| sensor.child(c)).collect();
        // Deskripsi, induk, kelas, nama, serial, pembuat, model.
        columns.extend([2, 4, 5, 7, 11, 12, 13].map(|c| entity.child(c)));
        // entAliasMappingIdentifier: entitas ke ifIndex.
        columns.push(oid!(1, 3, 6, 1, 2, 1, 47, 1, 3, 2, 1, 2));
        columns
    }

    fn read(&self, columns: &[Column], ports: &[InterfaceSample]) -> Vec<Optics> {
        let [
            kinds,
            scales,
            precisions,
            values,
            statuses,
            descrs,
            parents,
            classes,
            names,
            serials,
            makers,
            models,
            aliases,
        ] = columns
        else {
            return Vec::new();
        };
        let aliases: BTreeMap<u32, i32> = aliases
            .iter()
            .filter_map(|(row, value)| match value {
                Value::ObjectIdentifier(target) => {
                    let index = target
                        .as_ref()
                        .strip_prefix(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 1])?;
                    Some((*row.first()?, i32::try_from(*index.first()?).ok()?))
                }
                _ => None,
            })
            .collect();
        let ancestors = |start: u32| {
            std::iter::successors(Some(start), |entity| {
                match number(parents.get([*entity].as_slice()))? {
                    parent if parent > 0.0 => Some(parent as u32),
                    _ => None,
                }
            })
            .take(MAX_DEPTH)
        };
        let mut found: BTreeMap<i32, Optics> = BTreeMap::new();
        for (row, kind) in kinds {
            let ([entity], Some(kind)) = (row.as_slice(), number(Some(kind))) else {
                continue;
            };
            // Status 1 = ok; selain itu nilainya tidak berlaku.
            if number(statuses.get(row)) != Some(1.0) {
                continue;
            }
            let title = [names, descrs]
                .iter()
                .find_map(|c| label(c.get(row)))
                .unwrap_or_default();
            let Some(index) = port_in(&title, ports)
                .or_else(|| ancestors(*entity).find_map(|e| aliases.get(&e).copied()))
            else {
                continue;
            };
            let Some(value) = number(values.get(row)) else {
                continue;
            };
            // Skala 9 berarti satuan, 8 mili, 7 mikro.
            let scale = (number(scales.get(row)).unwrap_or(9.0) - 9.0) * 3.0;
            let value = value * 10f64.powf(scale - number(precisions.get(row)).unwrap_or(0.0));
            let title = title.to_lowercase();
            let receive = title.contains("receive") || words(&title).any(|w| w == "rx");
            let transmit = title.contains("transmit") || words(&title).any(|w| w == "tx");
            let optics = found.entry(index).or_insert_with(|| {
                let module = ancestors(*entity)
                    .find(|e| number(classes.get([*e].as_slice())) == Some(MODULE));
                let detail =
                    |column: &Column| module.and_then(|e| label(column.get([e].as_slice())));
                Optics {
                    if_index: index,
                    vendor: detail(makers),
                    part_number: detail(models),
                    serial: detail(serials),
                    ..Optics::default()
                }
            });
            let power = match kind as i32 {
                CISCO_DBM if self.cisco => Some(value),
                WATTS if value > 0.0 => Some(10.0 * (value * 1000.0).log10()),
                CELSIUS => {
                    optics.temperature_c = Some(value as f32);
                    None
                }
                VOLTS => {
                    optics.voltage_v = Some(value as f32);
                    None
                }
                AMPERES => {
                    optics.tx_bias_ma = Some((value * 1000.0) as f32);
                    None
                }
                _ => None,
            }
            .map(|dbm| dbm as f32);
            match power {
                Some(_) if receive && !transmit => optics.rx_power_dbm = power,
                Some(_) if transmit && !receive => optics.tx_power_dbm = power,
                _ => {}
            }
        }
        // Sensor suhu atau tegangan saja bisa milik port tembaga, bukan SFP.
        found.retain(|_, o| o.rx_power_dbm.is_some() || o.tx_power_dbm.is_some());
        found.into_values().collect()
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
}

/// Sensor `Te1/1 Receive Power Sensor` milik port `Te1/1`, bukan `Te1/10` atau `Te1/1/1`.
fn port_in(title: &str, ports: &[InterfaceSample]) -> Option<i32> {
    ports
        .iter()
        .flat_map(|p| [&p.name, &p.descr].map(|n| (n, p.index)))
        .filter_map(|(name, index)| {
            let name = name.as_deref().filter(|n| !n.is_empty())?;
            let rest = title.strip_prefix(name)?;
            let ends = rest
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || c == ':' || c == ',');
            ends.then_some((name.len(), index))
        })
        .max()
        .map(|(_, index)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(index: i32, name: &str) -> InterfaceSample {
        InterfaceSample {
            index,
            name: Some(name.into()),
            ..InterfaceSample::default()
        }
    }

    fn text(value: &str) -> Value {
        Value::OctetString(value.to_owned().into())
    }

    fn column(rows: &[(u32, Value)]) -> Column {
        rows.iter().map(|(i, v)| (vec![*i], v.clone())).collect()
    }

    fn ints(rows: &[(u32, i32)]) -> Column {
        rows.iter()
            .map(|(i, v)| (vec![*i], Value::Integer(*v)))
            .collect()
    }

    fn near(actual: Option<f32>, expected: f32) {
        assert!(
            actual.is_some_and(|a| (a - expected).abs() < 0.01),
            "{actual:?} seharusnya {expected}"
        );
    }

    #[test]
    fn mikrotik_ports_are_matched_by_name() {
        let ports = [port(7, "sfp-sfpplus1"), port(8, "sfp-sfpplus2")];
        let columns = [
            column(&[
                (1, text("sfp-sfpplus2")),
                (2, text("sfp-sfpplus1")),
                (3, text("sfp-lain")),
            ]),
            ints(&[(1, 131_000), (2, 0)]),
            ints(&[(1, 41), (2, 0)]),
            ints(&[(1, 3301), (2, 0)]),
            ints(&[(1, 24), (2, 0)]),
            ints(&[(1, -2100), (2, 0)]),
            ints(&[(1, -12_400), (2, 0)]),
            column(&[(1, text("OEM")), (2, text("OEM"))]),
            column(&[(1, text("SN1"))]),
        ];
        let found = MikroTik.read(&columns, &ports);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].if_index, 8);
        near(found[0].rx_power_dbm, -12.4);
        near(found[0].tx_power_dbm, -2.1);
        near(found[0].voltage_v, 3.301);
        near(found[0].wavelength_nm, 1310.0);
        // Modul tanpa DDM: tidak didukung, bukan 0 dBm.
        assert_eq!(found[1].if_index, 7);
        assert!(!found[1].is_supported());
        assert_eq!(found[1].rx_power_dbm, None);
    }

    /// Kolom sensor lalu entitas, untuk tiga sensor di modul 100.
    fn sensors(kind: i32, scale: i32, precision: i32, power: i32) -> Vec<Column> {
        let all = |v| ints(&[(1, v), (2, v), (3, v)]);
        vec![
            ints(&[(1, kind), (2, kind), (3, CELSIUS)]),
            ints(&[(1, scale), (2, scale), (3, 9)]),
            ints(&[(1, precision), (2, precision), (3, 1)]),
            ints(&[(1, power), (2, power), (3, 385)]),
            all(1),
            Column::new(),
            ints(&[(1, 100), (2, 100), (3, 100), (100, 5)]),
            ints(&[(100, 9), (5, 3)]),
            column(&[
                (1, text("Te1/1 Receive Power Sensor")),
                (2, text("Te1/1 Transmit Power Sensor")),
                (3, text("Te1/1 Module Temperature Sensor")),
            ]),
            column(&[(100, text("SN9")), (5, text("SASIS"))]),
            column(&[(100, text("CISCO"))]),
            column(&[(100, text("SFP-10G-LR"))]),
            Column::new(),
        ]
    }

    #[test]
    fn cisco_reports_dbm_and_module_identity() {
        let ports = [port(3, "Te1/10"), port(2, "Te1/1")];
        let adapter = EntitySensor { cisco: true };
        let mut columns = sensors(CISCO_DBM, 9, 1, -157);
        let found = adapter.read(&columns, &ports);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].if_index, 2);
        near(found[0].rx_power_dbm, -15.7);
        near(found[0].temperature_c, 38.5);
        assert_eq!(found[0].part_number.as_deref(), Some("SFP-10G-LR"));
        assert_eq!(found[0].serial.as_deref(), Some("SN9"));

        // Sensor RX rusak: kosong, sedangkan TX tetap ada.
        columns[4] = ints(&[(1, 2), (2, 1), (3, 1)]);
        let found = adapter.read(&columns, &ports);
        assert_eq!(found[0].rx_power_dbm, None);
        near(found[0].tx_power_dbm, -15.7);
    }

    #[test]
    fn generic_watts_become_dbm_through_the_alias_table() {
        let adapter = EntitySensor { cisco: false };
        // 0,1 mW = -10 dBm, dalam mikrowatt.
        let mut columns = sensors(WATTS, 7, 0, 100);
        columns[8] = column(&[(1, text("Rx Power")), (2, text("Tx Power"))]);
        columns[12] = [(
            vec![100, 0],
            Value::ObjectIdentifier(oid!(1, 3, 6, 1, 2, 1, 2, 2, 1, 1, 4)),
        )]
        .into();
        let found = adapter.read(&columns, &[port(4, "xe-0/0/1")]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].if_index, 4);
        near(found[0].rx_power_dbm, -10.0);

        // Induk yang melingkar tidak menggantung, dan tanpa port tidak ada hasil.
        columns[6] = ints(&[(1, 2), (2, 1), (3, 3)]);
        assert!(adapter.read(&columns, &[]).is_empty());
    }
}
