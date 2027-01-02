//! CPU, RAM, dan suhu perangkat. MikroTik, Cisco, dan Zyxel seri MGS punya tabel sendiri; selain itu dipakai
//! HOST-RESOURCES-MIB.
//! Suhu perangkat lain ikut terbaca bersama sensor SFP, di `optics`.
//!
//! Nilai yang tidak dilaporkan perangkat selalu `None`, tidak pernah nol.

use std::collections::BTreeMap;

use async_snmp::{Oid, Value, oid};

use super::optics::{label, number, vendor};
use super::table::Row;
use super::{Session, SnmpError};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Health {
    /// Rata-rata semua inti.
    pub cpu_percent: Option<f32>,
    pub memory_percent: Option<f32>,
    pub temperature: Option<Heat>,
}

/// Sensor terpanas di perangkat, di luar modul SFP.
#[derive(Debug, Clone, PartialEq)]
pub struct Heat {
    pub celsius: f32,
    /// Nama sensornya menurut perangkat. Ikut terkirim ke grup WhatsApp, jadi tanpa baris baru.
    pub sensor: Option<String>,
}

impl Heat {
    /// Kosong bila nilainya tidak masuk akal: sensor yang tidak terpasang atau rusak melapor 0, 128, atau 255.
    pub(super) fn new(celsius: f64, sensor: Option<String>) -> Option<Self> {
        (1.0..=125.0).contains(&celsius).then(|| Self {
            celsius: celsius as f32,
            sensor: sensor
                .map(|name| name.replace(char::is_control, " ").trim().to_owned())
                .filter(|name| !name.is_empty()),
        })
    }

    pub(super) fn hottest(sensors: impl Iterator<Item = Self>) -> Option<Self> {
        sensors.max_by(|a, b| a.celsius.total_cmp(&b.celsius))
    }
}

type Rows = BTreeMap<u32, Row>;

impl Session {
    pub async fn health(&self, sys_object_id: Option<&str>) -> Result<Health, SnmpError> {
        let vendor = vendor(sys_object_id);
        if vendor == Some("9") {
            let cpu = self
                .rows(oid!(1, 3, 6, 1, 4, 1, 9, 9, 109, 1, 1, 1, 1))
                .await?;
            let pools = self.rows(oid!(1, 3, 6, 1, 4, 1, 9, 9, 48, 1, 1, 1)).await?;
            let sensors = self.rows(oid!(1, 3, 6, 1, 4, 1, 9, 9, 13, 1, 3, 1)).await?;
            return Ok(cisco(&cpu, &pools, &sensors));
        }
        if vendor == Some("890") {
            let system = oid!(1, 3, 6, 1, 4, 1, 890, 1, 2, 1, 1, 2);
            let wanted = [11, 12, 13].map(|column| system.child(column).child(0));
            let response = self.client.get_many(&wanted).await?;
            let [idle, total, free] = wanted.map(|oid| {
                let found = response.varbinds.iter().find(|vb| vb.oid == oid);
                number(found.map(|vb| &vb.value))
            });
            let health = zyxel(idle, total, free);
            // Seri Zyxel lain tidak punya nilai ini.
            if health != Health::default() {
                return Ok(health);
            }
        }
        let processors = self.rows(oid!(1, 3, 6, 1, 2, 1, 25, 3, 3, 1)).await?;
        let storage = self.rows(oid!(1, 3, 6, 1, 2, 1, 25, 2, 3, 1)).await?;
        let temperature = if vendor == Some("14988") {
            self.mikrotik_heat().await?
        } else {
            None
        };
        Ok(Health {
            cpu_percent: average(&processors, 2),
            memory_percent: host_memory(&storage),
            temperature,
        })
    }

    async fn mikrotik_heat(&self) -> Result<Option<Heat>, SnmpError> {
        let health = oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 3);
        let gauges = self.rows(health.child(100).child(1)).await?;
        let heat = gauge_heat(&gauges);
        if heat.is_some() {
            return Ok(heat);
        }
        // RouterOS lama tidak punya tabel itu: mtxrHlTemperature dan mtxrHlProcessorTemperature.
        let old: [(Oid, &str); 2] = [
            (health.child(10).child(0), "temperature"),
            (health.child(11).child(0), "cpu-temperature"),
        ];
        let response = self
            .client
            .get_many(&old.clone().map(|(oid, _)| oid))
            .await?;
        Ok(Heat::hottest(response.varbinds.iter().filter_map(|vb| {
            let (_, name) = old.iter().find(|(oid, _)| *oid == vb.oid)?;
            Heat::new(number(Some(&vb.value))? / 10.0, Some((*name).to_owned()))
        })))
    }
}

/// Jumlah baris satu tabel paling banyak `MAX_ROWS`, jadi muat di `f64`.
#[allow(clippy::cast_precision_loss)]
fn average(rows: &Rows, column: u32) -> Option<f32> {
    let values: Vec<f64> = rows
        .values()
        .filter_map(|row| number(row.get(&column)))
        .collect();
    let total: f64 = values.iter().sum();
    (!values.is_empty()).then(|| percent(total / values.len() as f64))
}

/// Database menolak nilai di luar 0 sampai 100.
fn percent(value: f64) -> f32 {
    value.clamp(0.0, 100.0) as f32
}

fn used(used: f64, total: f64) -> Option<f32> {
    (total > 0.0).then(|| percent(used * 100.0 / total))
}

/// `hrStorageTable`: baris jenis RAM. Perangkat berbasis Linux menghitung cache sebagai terpakai, padahal bisa
/// dipakai lagi kapan saja; cache itu dilaporkannya di baris tersendiri.
fn host_memory(rows: &Rows) -> Option<f32> {
    let ram = oid!(1, 3, 6, 1, 2, 1, 25, 2, 1, 2);
    let bytes = |row: &Row, column| Some(number(row.get(&column))? * number(row.get(&4))?);
    let (total, taken) = rows
        .values()
        .filter(|row| matches!(row.get(&2), Some(Value::ObjectIdentifier(kind)) if *kind == ram))
        .filter_map(|row| Some((bytes(row, 5)?, bytes(row, 6)?)))
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    let cache: f64 = rows
        .values()
        .filter(|row| {
            matches!(
                label(row.get(&3)).as_deref(),
                Some("Memory buffers" | "Cached memory")
            )
        })
        .filter_map(|row| bytes(row, 6))
        .sum();
    used(taken - cache, total)
}

/// `mtxrGaugeTable`: nama, nilai, dan satuan; 1 berarti Celsius.
fn gauge_heat(rows: &Rows) -> Option<Heat> {
    Heat::hottest(rows.values().filter_map(|row| {
        let name = label(row.get(&2));
        let module = name.as_deref().is_some_and(is_module);
        if number(row.get(&4)) != Some(1.0) || module {
            return None;
        }
        Heat::new(number(row.get(&3))?, name)
    }))
}

/// Suhu modul SFP bukan suhu perangkat, dan sudah tampil di bagian redaman.
pub(super) fn is_module(sensor: &str) -> bool {
    let name = sensor.to_lowercase();
    ["sfp", "xfp", "transceiver", "xcvr", "optic"]
        .iter()
        .any(|word| name.contains(word))
}

/// Zyxel MGS3520: CPU yang menganggur dalam persen, lalu RAM total dan RAM kosong dalam MB.
fn zyxel(idle: Option<f64>, total: Option<f64>, free: Option<f64>) -> Health {
    Health {
        cpu_percent: idle
            .filter(|idle| (0.0..=100.0).contains(idle))
            .map(|idle| percent(100.0 - idle)),
        memory_percent: total
            .zip(free)
            .filter(|(total, free)| (0.0..=*total).contains(free))
            .and_then(|(total, free)| used(total - free, total)),
        temperature: None,
    }
}

/// CISCO-PROCESS-MIB, CISCO-MEMORY-POOL-MIB, dan CISCO-ENVMON-MIB.
fn cisco(cpu: &Rows, pools: &Rows, sensors: &Rows) -> Health {
    // Pool 1 adalah memori prosesor. IOS XE dan NX-OS melaporkannya di tabel CPU.
    let memory = [(pools.get(&1), 5, 6), (cpu.values().next(), 12, 13)]
        .into_iter()
        .find_map(|(row, taken, free)| {
            let taken = number(row?.get(&taken))?;
            used(taken, taken + number(row?.get(&free))?)
        });
    Health {
        cpu_percent: average(cpu, 7),
        memory_percent: memory,
        temperature: Heat::hottest(
            sensors
                .values()
                // 5 tidak terpasang, 6 tidak berfungsi.
                .filter(|row| !matches!(number(row.get(&6)), Some(state) if state >= 5.0))
                .filter_map(|row| Heat::new(number(row.get(&3))?, label(row.get(&2)))),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::OctetString(value.to_owned().into())
    }

    fn rows(cells: Vec<(u32, Vec<(u32, Value)>)>) -> Rows {
        cells
            .into_iter()
            .map(|(index, row)| (index, row.into_iter().collect()))
            .collect()
    }

    fn storage(kind: u32, name: &str, units: i32, size: i32, used: i32) -> Vec<(u32, Value)> {
        let kind = oid!(1, 3, 6, 1, 2, 1, 25, 2, 1).child(kind);
        vec![
            (2, Value::ObjectIdentifier(kind)),
            (3, text(name)),
            (4, Value::Integer(units)),
            (5, Value::Integer(size)),
            (6, Value::Integer(used)),
        ]
    }

    #[test]
    fn cpu_is_the_average_of_all_cores() {
        let load = |v| vec![(2, Value::Integer(v))];
        let cores = rows(vec![(1, load(90)), (2, load(10)), (3, load(20))]);
        assert_eq!(average(&cores, 2), Some(40.0));
        assert_eq!(average(&Rows::new(), 2), None);
        assert_eq!(average(&rows(vec![(1, load(130))]), 2), Some(100.0));
    }

    #[test]
    fn memory_leaves_out_disks_and_linux_cache() {
        let router = rows(vec![
            (65_536, storage(2, "main memory", 1024, 1_048_576, 262_144)),
            (131_073, storage(4, "system disk", 1024, 131_072, 131_072)),
        ]);
        assert_eq!(host_memory(&router), Some(25.0));
        let linux = rows(vec![
            (1, storage(2, "Physical memory", 1024, 1000, 950)),
            (3, storage(3, "Virtual memory", 1024, 2000, 950)),
            (6, storage(1, "Memory buffers", 1024, 1000, 50)),
            (7, storage(1, "Cached memory", 1024, 500, 500)),
        ]);
        assert_eq!(host_memory(&linux), Some(40.0));
        let empty = rows(vec![(1, storage(2, "main memory", 1024, 0, 0))]);
        assert_eq!(host_memory(&empty), None);
    }

    #[test]
    fn the_hottest_mikrotik_sensor_wins_except_sfp_modules() {
        let gauge = |name, value, unit| {
            vec![
                (2, text(name)),
                (3, Value::Integer(value)),
                (4, Value::Integer(unit)),
            ]
        };
        let gauges = rows(vec![
            (14, gauge("board-temperature1", 38, 1)),
            (17, gauge("cpu-temperature", 54, 1)),
            (50, gauge("sfp-temperature", 71, 1)),
            (52, gauge("switch-temperature", 0, 1)),
            (7001, gauge("fan1-speed", 4200, 2)),
        ]);
        assert_eq!(
            gauge_heat(&gauges),
            Some(Heat {
                celsius: 54.0,
                sensor: Some("cpu-temperature".into())
            })
        );
        assert_eq!(gauge_heat(&Rows::new()), None);
    }

    #[test]
    fn zyxel_reports_what_is_idle() {
        let health = zyxel(Some(94.0), Some(512.0), Some(317.0));
        assert_eq!(health.cpu_percent, Some(6.0));
        assert!(
            health
                .memory_percent
                .is_some_and(|m| (m - 38.09).abs() < 0.01)
        );
        assert_eq!(zyxel(None, None, None), Health::default());
        // Nilai yang tidak masuk akal tidak berubah menjadi 0%.
        assert_eq!(
            zyxel(Some(300.0), Some(100.0), Some(317.0)),
            Health::default()
        );
        assert_eq!(zyxel(None, Some(0.0), Some(0.0)), Health::default());
    }

    #[test]
    fn cisco_reads_its_own_tables() {
        let gauge = Value::Gauge32;
        let cpu = rows(vec![(
            1,
            vec![(7, gauge(12)), (12, gauge(300)), (13, gauge(700))],
        )]);
        let pools = rows(vec![
            (1, vec![(5, gauge(600)), (6, gauge(200))]),
            (2, vec![(5, gauge(10)), (6, gauge(990))]),
        ]);
        let sensor = |name, value, state| {
            vec![
                (2, text(name)),
                (3, gauge(value)),
                (6, Value::Integer(state)),
            ]
        };
        let sensors = rows(vec![
            (1006, sensor("SW#1, Sensor#1\n", 41, 1)),
            (1007, sensor("SW#2", 90, 5)),
        ]);
        let health = cisco(&cpu, &pools, &sensors);
        assert_eq!(health.cpu_percent, Some(12.0));
        assert_eq!(health.memory_percent, Some(75.0));
        assert_eq!(
            health.temperature,
            Some(Heat {
                celsius: 41.0,
                sensor: Some("SW#1, Sensor#1".into())
            })
        );
        // IOS XE: tanpa tabel pool.
        let newer = cisco(&cpu, &Rows::new(), &Rows::new());
        assert_eq!(newer.memory_percent, Some(30.0));
        assert_eq!(newer.temperature, None);
    }
}
