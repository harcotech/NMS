//! Pembacaan SFP (DOM/DDM), beserta suhu perangkat yang ada di tabel sensor yang sama. Tiap vendor punya tabel
//! sendiri, jadi dipilih lewat `sysObjectID`.
//!
//! Nilai yang tidak dilaporkan perangkat selalu `None`, tidak pernah nol.

use std::collections::BTreeMap;

use async_snmp::{Oid, Value, oid};

use super::health::{Heat, is_module};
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

/// Isi tabel sensor.
#[derive(Debug, Default, PartialEq)]
pub struct Sensors {
    pub optics: Vec<Optics>,
    /// Sensor terpanas yang bukan milik port. `None` juga untuk MikroTik, yang dibaca di `health`.
    pub heat: Option<Heat>,
}

/// Satu kolom tabel: indeks baris ke nilainya.
type Column = BTreeMap<Vec<u32>, Value>;

trait OpticsAdapter: Send + Sync {
    /// Kolom yang harus dibaca; hasilnya diberikan ke `read` dengan urutan yang sama.
    fn columns(&self) -> Vec<Oid>;
    fn read(&self, columns: &[Column], ports: &[InterfaceSample]) -> Sensors;
}

/// Nomor perusahaan di IANA: 14988 MikroTik, 9 Cisco, 890 Zyxel.
pub(super) fn vendor(sys_object_id: Option<&str>) -> Option<&str> {
    let rest = sys_object_id?.strip_prefix("1.3.6.1.4.1.")?;
    rest.split('.').next()
}

fn adapter(sys_object_id: Option<&str>) -> Box<dyn OpticsAdapter> {
    match vendor(sys_object_id) {
        Some("14988") => Box::new(MikroTik),
        Some("9") => Box::new(EntitySensor { cisco: true }),
        _ => Box::new(EntitySensor { cisco: false }),
    }
}

impl Session {
    /// Kosong bila perangkat tidak punya sensor atau tidak melaporkannya.
    pub async fn sensors(
        &self,
        sys_object_id: Option<&str>,
        ports: &[InterfaceSample],
    ) -> Result<Sensors, SnmpError> {
        // Tabel ini hanya ada di sebagian seri Zyxel.
        if vendor(sys_object_id) == Some("890")
            && let Some(cells) = self.zyxel(ports).await?
        {
            let optics = zyxel(&cells, ports);
            return Ok(Sensors { optics, heat: None });
        }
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
                return Ok(Sensors::default());
            }
            columns.push(column);
        }
        Ok(adapter.read(&columns, ports))
    }

    /// Switch ini mengambil tiap nilai langsung dari modulnya, sehingga membaca seluruh tabel melebihi waktu polling.
    /// Karena itu tiap port ditanya sekali dulu, dan rinciannya hanya untuk port yang berisi modul. `None` bila
    /// switch tidak punya tabelnya.
    async fn zyxel(&self, ports: &[InterfaceSample]) -> Result<Option<Cells>, SnmpError> {
        let every = ports.iter().map(|port| (VOLTAGE, port.index)).collect();
        let mut cells = self.zyxel_cells(every).await?;
        if cells.is_empty() {
            return Ok(None);
        }
        let details = cells
            .iter()
            .flat_map(|((_, port), voltage)| {
                let columns: &[u32] = match label(Some(voltage)).as_deref() {
                    None | Some("SFPNotExist") => &[],
                    Some("SFPNotSupportedDDM") => &[VENDOR, SERIAL],
                    Some(_) => &[WAVELENGTH, VENDOR, SERIAL, TEMPERATURE, BIAS, RX, TX],
                };
                columns.iter().map(|column| (*column, *port))
            })
            .collect();
        cells.extend(self.zyxel_cells(details).await?);
        Ok(Some(cells))
    }

    async fn zyxel_cells(&self, wanted: Vec<(u32, i32)>) -> Result<Cells, SnmpError> {
        /// Cukup sedikit supaya satu jawaban tidak melewati batas waktu permintaan SNMP.
        const PER_REQUEST: usize = 8;
        let table = oid!(1, 3, 6, 1, 4, 1, 890, 1, 2, 2, 1, 17, 1, 1);
        let mut cells = Cells::new();
        for chunk in wanted.chunks(PER_REQUEST) {
            let oids: Vec<Oid> = chunk
                .iter()
                .map(|(column, port)| table.child(*column).child(port.unsigned_abs()))
                .collect();
            let response = self.client.get_many(&oids).await?;
            for (cell, oid) in chunk.iter().zip(&oids) {
                let found = response.varbinds.iter().find(|vb| vb.oid == *oid);
                if let Some(vb) = found.filter(|vb| {
                    !matches!(
                        vb.value,
                        Value::NoSuchObject | Value::NoSuchInstance | Value::EndOfMibView
                    )
                }) {
                    cells.insert(*cell, vb.value.clone());
                }
            }
        }
        Ok(cells)
    }
}

pub(super) fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Integer(v) => Some((*v).into()),
        Value::Gauge32(v) | Value::Counter32(v) => Some((*v).into()),
        _ => None,
    }
}

pub(super) fn label(value: Option<&Value>) -> Option<String> {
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

    fn read(&self, columns: &[Column], ports: &[InterfaceSample]) -> Sensors {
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
            return Sensors::default();
        };
        let optics = names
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
            .collect();
        Sensors { optics, heat: None }
    }
}

/// Nilai tabel SFP Zyxel MGS3520 menurut kolom dan `ifIndex`.
type Cells = BTreeMap<(u32, i32), Value>;

const WAVELENGTH: u32 = 5;
const VENDOR: u32 = 8;
const SERIAL: u32 = 9;
const TEMPERATURE: u32 = 11;
const VOLTAGE: u32 = 12;
const BIAS: u32 = 13;
const RX: u32 = 16;
const TX: u32 = 19;

/// Nilai diagnostiknya berupa teks dalam satuan jadi: volt, mA, dan dBm.
fn zyxel(cells: &Cells, ports: &[InterfaceSample]) -> Vec<Optics> {
    ports
        .iter()
        .filter_map(|port| {
            let cell = |column| cells.get(&(column, port.index));
            // Port kosong berisi "SFPNotExist", dan modul tanpa diagnostik "SFPNotSupportedDDM".
            let text = |column| label(cell(column)).filter(|text| !text.starts_with("SFPNot"));
            let reading = |column| {
                text(column)?
                    .parse::<f32>()
                    .ok()
                    .filter(|value| value.is_finite())
            };
            let voltage_v = reading(VOLTAGE).filter(|v| *v > 0.0);
            let live = |value: Option<f32>| value.filter(|_| voltage_v.is_some());
            let found = Optics {
                if_index: port.index,
                vendor: text(VENDOR),
                part_number: None,
                serial: text(SERIAL),
                wavelength_nm: number(cell(WAVELENGTH))
                    .map(|w| w as f32)
                    .filter(|w| *w > 0.0),
                temperature_c: live(number(cell(TEMPERATURE)).map(|t| t as f32)),
                voltage_v,
                tx_bias_ma: live(reading(BIAS)),
                tx_power_dbm: live(reading(TX)),
                rx_power_dbm: live(reading(RX)),
            };
            (found.is_supported() || found.vendor.is_some() || found.serial.is_some())
                .then_some(found)
        })
        .collect()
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

    fn read(&self, columns: &[Column], ports: &[InterfaceSample]) -> Sensors {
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
            return Sensors::default();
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
        let mut chassis = Vec::new();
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
            let Some(value) = number(values.get(row)) else {
                continue;
            };
            // Skala 9 berarti satuan, 8 mili, 7 mikro.
            let scale = (number(scales.get(row)).unwrap_or(9.0) - 9.0) * 3.0;
            let value = value * 10f64.powf(scale - number(precisions.get(row)).unwrap_or(0.0));
            let Some(index) = port_in(&title, ports)
                .or_else(|| ancestors(*entity).find_map(|e| aliases.get(&e).copied()))
            else {
                if kind as i32 == CELSIUS && !is_module(&title) {
                    chassis.extend(Heat::new(value, Some(title)));
                }
                continue;
            };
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
        Sensors {
            optics: found.into_values().collect(),
            heat: Heat::hottest(chassis.into_iter()),
        }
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
        let found = MikroTik.read(&columns, &ports).optics;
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

    #[test]
    fn zyxel_reads_text_and_skips_empty_cages() {
        let ports = [port(5, "e0/0/5"), port(10, "e0/0/10"), port(25, "e0/0/25")];
        let texts = |five: &str, twenty_five: &str, copper: &str| {
            column(&[
                (1, text("SFPNotExist")),
                (5, text(five)),
                (10, text(copper)),
                (25, text(twenty_five)),
            ])
        };
        let no_ddm = "SFPNotSupportedDDM";
        let mut columns = BTreeMap::from([
            (WAVELENGTH, ints(&[(1, 0), (5, 1310), (10, 0), (25, 1310)])),
            (VENDOR, texts("PABRIK", "OEM", "OEM")),
            (SERIAL, texts("SN5", "SN25", "SN10")),
            (TEMPERATURE, ints(&[(1, 0), (5, 32), (10, 0), (25, 17)])),
            (VOLTAGE, texts("3.3273", "3.2612", no_ddm)),
            (BIAS, texts("15.478", "31.116", no_ddm)),
            (RX, texts("-32.00", "-6.80", no_ddm)),
            (TX, texts("-3.20", "-2.00", no_ddm)),
        ]);
        let cells = |columns: &BTreeMap<u32, Column>| -> Cells {
            let rows = columns.iter().flat_map(|(column, rows)| {
                rows.iter()
                    .map(|(row, value)| ((*column, row[0] as i32), value.clone()))
            });
            rows.collect()
        };
        let found = zyxel(&cells(&columns), &ports);
        assert_eq!(
            found.iter().map(|o| o.if_index).collect::<Vec<_>>(),
            [5, 10, 25]
        );
        near(found[0].rx_power_dbm, -32.0);
        near(found[0].tx_power_dbm, -3.2);
        near(found[2].rx_power_dbm, -6.8);
        near(found[2].tx_power_dbm, -2.0);
        near(found[2].voltage_v, 3.2612);
        near(found[2].tx_bias_ma, 31.116);
        near(found[2].temperature_c, 17.0);
        near(found[2].wavelength_nm, 1310.0);
        assert_eq!(found[2].serial.as_deref(), Some("SN25"));
        // SFP tembaga: modulnya dikenal, tetapi tanpa angka apa pun.
        assert!(!found[1].is_supported());
        assert_eq!(found[1].temperature_c, None);

        columns.insert(RX, texts("nan", "--", no_ddm));
        let found = zyxel(&cells(&columns), &ports);
        assert_eq!((found[0].rx_power_dbm, found[2].rx_power_dbm), (None, None));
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
        let found = adapter.read(&columns, &ports).optics;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].if_index, 2);
        near(found[0].rx_power_dbm, -15.7);
        near(found[0].temperature_c, 38.5);
        assert_eq!(found[0].part_number.as_deref(), Some("SFP-10G-LR"));
        assert_eq!(found[0].serial.as_deref(), Some("SN9"));

        // Sensor RX rusak: kosong, sedangkan TX tetap ada.
        columns[4] = ints(&[(1, 2), (2, 1), (3, 1)]);
        let found = adapter.read(&columns, &ports).optics;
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
        let found = adapter.read(&columns, &[port(4, "xe-0/0/1")]).optics;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].if_index, 4);
        near(found[0].rx_power_dbm, -10.0);

        // Induk yang melingkar tidak menggantung, dan tanpa port tidak ada hasil.
        columns[6] = ints(&[(1, 2), (2, 1), (3, 3)]);
        assert!(adapter.read(&columns, &[]).optics.is_empty());
    }

    #[test]
    fn chassis_sensors_are_the_ones_without_a_port() {
        let mut columns = sensors(CELSIUS, 9, 0, 47);
        columns[8] = column(&[
            (1, text("CPU Temperature")),
            (2, text("Transceiver Temperature")),
            (3, text("Te1/1 Module Temperature Sensor")),
        ]);
        columns[3] = ints(&[(1, 47), (2, 70), (3, 655)]);
        let read = |columns: &[Column]| {
            let sensors = EntitySensor { cisco: false }.read(columns, &[port(2, "Te1/1")]);
            assert!(sensors.optics.is_empty());
            sensors.heat.map(|h| (h.celsius, h.sensor))
        };
        // Yang dua lagi milik modul SFP.
        let cpu = Some("CPU Temperature".to_owned());
        assert_eq!(read(&columns), Some((47.0, cpu)));
        columns[4] = ints(&[(1, 3), (2, 1), (3, 1)]);
        assert_eq!(read(&columns), None);
    }
}
