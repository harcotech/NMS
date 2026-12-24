//! Tanpa argumen: jalankan semua skenario terhadap agen uji lokal.
//! `--agent PORT`: jalankan agen uji saja, sampai dihentikan.
//! `--device`: baca perangkat nyata (hanya GET/WALK), lihat README.md.

use std::env::var;
use std::future::Future;
use std::time::Duration;

use snmp_spike::agent::TestAgent;
use snmp_spike::client::{Client, Lib, Login, V3Cred};
use snmp_spike::scenarios::{self as s, Outcome};
use snmp_spike::{BoxError, Val};

async fn report(name: &str, lib: Lib, run: impl Future<Output = Outcome>) -> bool {
    let result = run.await;
    let (mark, detail) = match &result {
        Ok(detail) => ("PASS", detail.clone()),
        Err(e) => ("FAIL", e.to_string()),
    };
    println!("{mark} | {lib:?} | {name} | {detail}");
    result.is_ok()
}

async fn device() -> Result<(), BoxError> {
    let target = var("SNMP_TARGET").map_err(|_| "SNMP_TARGET belum diisi (host:port)")?;
    let addr = tokio::net::lookup_host(&target)
        .await?
        .next()
        .ok_or("alamat tidak ditemukan")?;
    let login = if let Ok(user) = var("SNMP_V3_USER") {
        let profile = var("SNMP_V3_PROFILE").unwrap_or_else(|_| "sha1-aes128".into());
        let cred = V3Cred::ALL
            .into_iter()
            .find(|c| c.user() == profile)
            .ok_or("SNMP_V3_PROFILE tidak dikenal")?;
        Login::V3 {
            cred,
            user,
            auth_pass: var("SNMP_V3_AUTH_PASS")?,
            priv_pass: var("SNMP_V3_PRIV_PASS")?,
        }
    } else {
        Login::V2c(var("SNMP_COMMUNITY").map_err(|_| "SNMP_COMMUNITY belum diisi")?)
    };
    for lib in [Lib::Snmp2, Lib::AsyncSnmp] {
        let run = async {
            let mut client = Client::connect(lib, addr, &login, Duration::from_secs(3), 1).await?;
            let descr = match client.get(&[1, 3, 6, 1, 2, 1, 1, 1, 0]).await? {
                Val::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
                other => format!("{other:?}"),
            };
            let table = client.walk(&[1, 3, 6, 1, 2, 1, 2, 2]).await?.len();
            let x_table = client.walk(&[1, 3, 6, 1, 2, 1, 31, 1, 1]).await?.len();
            Ok(format!(
                "{descr:?}; ifTable {table} baris; ifXTable {x_table} baris"
            ))
        };
        report("perangkat nyata", lib, run).await;
    }
    Ok(())
}

// Satu thread dengan sengaja: pemblokiran runtime langsung terlihat.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), BoxError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {}
        ["--device"] => return device().await,
        ["--agent", port] => {
            let agent = TestAgent::start(port.parse()?, 1)?;
            println!("agen uji di {}", agent.addr);
            return std::future::pending().await;
        }
        _ => return Err("argumen: (kosong) | --device | --agent PORT".into()),
    }
    let mut failed = 0;
    for lib in [Lib::Snmp2, Lib::AsyncSnmp] {
        let results = [
            report("v2c GET", lib, s::v2c_get(lib)).await,
            report("v2c GETBULK", lib, s::v2c_getbulk(lib)).await,
            report("v2c WALK", lib, s::v2c_walk(lib)).await,
            report("v2c community salah", lib, s::v2c_wrong_community(lib)).await,
            report("v3 authPriv", lib, s::v3_auth_priv(lib)).await,
            report("v3 password salah", lib, s::v3_wrong_password(lib)).await,
            report("v3 perangkat reboot", lib, s::v3_device_reboot(lib)).await,
            report("timeout", lib, s::timeout_unreachable(lib)).await,
            report("balasan terlambat", lib, s::late_reply(lib)).await,
            report(
                "menunggu tidak memblokir",
                lib,
                s::waiting_does_not_block(lib),
            )
            .await,
            report(
                "perangkat mati terisolasi",
                lib,
                s::dead_device_is_isolated(lib),
            )
            .await,
            report("biaya kunci v3", lib, s::v3_key_derivation_cost(lib)).await,
            report("tipe lawas dalam WALK", lib, s::unknown_type_in_walk(lib)).await,
        ];
        failed += results.iter().filter(|ok| !**ok).count();
    }
    let desync = s::snmp2_raw_desync();
    report("sesi mentah setelah balasan telat", Lib::Snmp2, desync).await;
    println!("{failed} skenario gagal");
    Ok(())
}
