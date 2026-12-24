//! Skenario evaluasi. Setiap fungsi mengembalikan ringkasan hasil, atau error
//! bila perilaku library tidak sesuai harapan.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::agent::{COMMUNITY, INTERFACES, LEGACY_SUBTREE, TestAgent, expected};
use crate::client::{Client, Lib, Login, SnmpError, V3Cred};
use crate::net::{black_hole, delay_first_reply, legacy_type_proxy, longest_stall};
use crate::{BoxError, Val};

pub type Outcome = Result<String, BoxError>;

const SYS_DESCR: [u32; 9] = [1, 3, 6, 1, 2, 1, 1, 1, 0];
const SYSTEM: [u32; 7] = [1, 3, 6, 1, 2, 1, 1];
const IF_TABLE: [u32; 9] = [1, 3, 6, 1, 2, 1, 2, 2, 1];
const IF_X_TABLE: [u32; 11] = [1, 3, 6, 1, 2, 1, 31, 1, 1, 1, 6];
const IF_X_ROOT: [u32; 10] = [1, 3, 6, 1, 2, 1, 31, 1, 1, 1];
const WAIT: Duration = Duration::from_secs(2);

macro_rules! ensure {
    ($cond:expr, $($msg:tt)+) => {
        if !$cond { return Err(format!($($msg)+).into()); }
    };
}

fn v2c() -> Login {
    Login::V2c(COMMUNITY.into())
}

async fn open(lib: Lib, addr: SocketAddr, login: &Login) -> Result<Client, SnmpError> {
    Client::connect(lib, addr, login, WAIT, 1).await
}

async fn check_get(client: &mut Client) -> Result<(), BoxError> {
    let value = client.get(&SYS_DESCR).await?;
    ensure!(
        value == Val::Bytes(b"NMS spike switch".to_vec()),
        "sysDescr salah: {value:?}"
    );
    Ok(())
}

pub async fn v2c_get(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let mut client = open(lib, agent.addr, &v2c()).await?;
    check_get(&mut client).await?;
    let missing = client.get(&[1, 3, 6, 1, 2, 1, 1, 99, 0]).await?;
    ensure!(missing == Val::Missing, "OID kosong terbaca {missing:?}");
    Ok("nilai benar; OID yang tidak ada terbaca sebagai kosong".into())
}

pub async fn v2c_getbulk(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let mut client = open(lib, agent.addr, &v2c()).await?;
    let rows = client.get_bulk(&IF_X_TABLE, 20).await?;
    let want: Vec<_> = expected(&IF_X_TABLE).into_iter().take(20).collect();
    ensure!(rows == want, "isi GETBULK berbeda dari agen: {rows:?}");
    Ok("20 baris Counter64 (di atas 32-bit) identik".into())
}

async fn walk_all(client: &mut Client) -> Result<usize, BoxError> {
    let mut total = 0;
    for root in [&SYSTEM[..], &IF_TABLE[..], &IF_X_ROOT[..]] {
        let rows = client.walk(root).await?;
        let want = expected(root);
        ensure!(
            rows == want,
            "WALK {root:?}: {} baris, seharusnya {}",
            rows.len(),
            want.len()
        );
        total += rows.len();
    }
    Ok(total)
}

pub async fn v2c_walk(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let mut client = open(lib, agent.addr, &v2c()).await?;
    let start = Instant::now();
    let total = walk_all(&mut client).await?;
    Ok(format!(
        "{total} baris ({INTERFACES} interface) identik, {:?}",
        start.elapsed()
    ))
}

pub async fn v2c_wrong_community(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let login = Login::V2c("salah".into());
    let wait = Duration::from_millis(200);
    let mut client = Client::connect(lib, agent.addr, &login, wait, 0).await?;
    let result = client.get(&SYS_DESCR).await;
    ensure!(result == Err(SnmpError::Timeout), "hasil: {result:?}");
    Ok("timeout (v2c memang tidak memberi tahu alasan)".into())
}

pub async fn v3_auth_priv(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let mut done = Vec::new();
    for cred in V3Cred::ALL {
        let run = async {
            let mut client = open(lib, agent.addr, &Login::test_v3(cred)).await?;
            check_get(&mut client).await?;
            walk_all(&mut client).await
        };
        run.await.map_err(|e| format!("{}: {e}", cred.user()))?;
        done.push(cred.user());
    }
    Ok(format!("GET + WALK identik: {}", done.join(", ")))
}

pub async fn v3_wrong_password(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let mut seen = Vec::new();
    for (name, auth_pass, priv_pass) in [
        ("auth", "password-salah", V3Cred::PRIV_PASS),
        ("priv", V3Cred::AUTH_PASS, "password-salah"),
    ] {
        let cred = V3Cred::Sha256Aes128;
        let login = Login::V3 {
            cred,
            user: cred.user().into(),
            auth_pass: auth_pass.into(),
            priv_pass: priv_pass.into(),
        };
        let wait = Duration::from_millis(300);
        let result = async {
            Client::connect(lib, agent.addr, &login, wait, 0)
                .await?
                .get(&SYS_DESCR)
                .await
        }
        .await;
        match result {
            Ok(value) => return Err(format!("{name} salah tetapi terbaca {value:?}").into()),
            Err(e) => seen.push(format!("{name} salah -> {e}")),
        }
    }
    Ok(seen.join("; "))
}

pub async fn timeout_unreachable(lib: Lib) -> Outcome {
    let (_socket, addr) = black_hole().await?;
    let wait = Duration::from_millis(300);
    let mut client = Client::connect(lib, addr, &v2c(), wait, 1).await?;
    let start = Instant::now();
    let result = client.get(&SYS_DESCR).await;
    let took = start.elapsed();
    ensure!(result == Err(SnmpError::Timeout), "hasil: {result:?}");
    ensure!(
        took >= wait * 2 && took < wait * 3,
        "timeout 300 ms + 1 retry selesai dalam {took:?}"
    );
    Ok(format!("300 ms x 2 percobaan -> {took:?}"))
}

/// Balasan pertama datang setelah timeout; sesi yang sama harus tetap benar.
pub async fn late_reply(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let proxy = delay_first_reply(agent.addr, Duration::from_millis(300)).await?;
    let mut client = Client::connect(lib, proxy, &v2c(), Duration::from_millis(150), 0).await?;
    let first = client.get(&SYS_DESCR).await;
    ensure!(first == Err(SnmpError::Timeout), "pertama: {first:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let name = client.get(&[1, 3, 6, 1, 2, 1, 1, 5, 0]).await?;
    ensure!(
        name == Val::Bytes(b"SW-01".to_vec()),
        "balasan basi tertukar: {name:?}"
    );
    Ok("balasan basi tidak tertukar dengan permintaan baru".into())
}

pub async fn v3_device_reboot(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let port = agent.addr.port();
    let login = Login::test_v3(V3Cred::Sha256Aes128);
    let mut client = open(lib, agent.addr, &login).await?;
    check_get(&mut client).await?;
    drop(agent);
    let _agent = TestAgent::start(port, 2)?;
    check_get(&mut client)
        .await
        .map_err(|e| format!("sesi lama gagal setelah reboot: {e}"))?;
    Ok("sesi lama pulih setelah engineBoots naik".into())
}

/// 50 perangkat mati ditunggu bersamaan di satu thread; thread tidak boleh macet.
pub async fn waiting_does_not_block(lib: Lib) -> Outcome {
    let (_socket, addr) = black_hole().await?;
    let work = async {
        let mut set = JoinSet::new();
        for _ in 0..50 {
            set.spawn(async move {
                let login = v2c();
                let wait = Duration::from_millis(500);
                Client::connect(lib, addr, &login, wait, 0)
                    .await?
                    .get(&SYS_DESCR)
                    .await
            });
        }
        set.join_all().await
    };
    let start = Instant::now();
    let (results, stall) = longest_stall(work).await;
    let took = start.elapsed();
    ensure!(
        results.iter().all(|r| *r == Err(SnmpError::Timeout)),
        "ada hasil selain timeout"
    );
    ensure!(took < Duration::from_secs(1), "berjalan serial: {took:?}");
    ensure!(stall < Duration::from_millis(100), "thread macet {stall:?}");
    Ok(format!(
        "50 paralel dalam {took:?}, jeda terpanjang {stall:?}"
    ))
}

/// Satu perangkat mati tidak boleh memperlambat 49 perangkat sehat.
pub async fn dead_device_is_isolated(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let (_socket, dead) = black_hole().await?;
    let healthy = agent.addr;
    let start = Instant::now();
    let mut set = JoinSet::new();
    for n in 0..50 {
        set.spawn(async move {
            let addr = if n == 0 { dead } else { healthy };
            let mut client = Client::connect(lib, addr, &v2c(), WAIT, 0).await?;
            let rows = client.walk(&IF_X_TABLE).await?;
            Ok::<_, SnmpError>((rows.len(), start.elapsed()))
        });
    }
    let results = set.join_all().await;
    let slowest = results
        .iter()
        .flatten()
        .map(|(_, took)| *took)
        .max()
        .unwrap_or_default();
    let good = results
        .iter()
        .flatten()
        .filter(|(rows, _)| *rows == INTERFACES as usize)
        .count();
    ensure!(good == 49, "hanya {good}/49 perangkat sehat yang lengkap");
    ensure!(slowest < WAIT, "perangkat sehat ikut tertahan: {slowest:?}");
    Ok(format!("49/49 lengkap, paling lambat {slowest:?}"))
}

/// Berapa lama derivasi kunci v3 menahan thread. Informasi, bukan lulus/gagal.
pub async fn v3_key_derivation_cost(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let addr = agent.addr;
    let work = async {
        let mut set = JoinSet::new();
        for _ in 0..20 {
            set.spawn(async move {
                let login = Login::test_v3(V3Cred::Sha256Aes256);
                let wait = Duration::from_secs(5);
                Client::connect(lib, addr, &login, wait, 0)
                    .await?
                    .get(&SYS_DESCR)
                    .await
            });
        }
        set.join_all().await
    };
    let start = Instant::now();
    let (results, stall) = longest_stall(work).await;
    let took = start.elapsed();
    for result in results {
        result?;
    }
    Ok(format!(
        "20 login v3 di satu thread: total {took:?}, thread tertahan maks {stall:?}"
    ))
}

/// WALK melewati tipe lawas UInteger32 (0x47) harus tetap mengembalikan 3 baris.
pub async fn unknown_type_in_walk(lib: Lib) -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let proxy = legacy_type_proxy(agent.addr).await?;
    let mut client = open(lib, proxy, &v2c()).await?;
    let rows = client.walk(&LEGACY_SUBTREE).await?;
    ensure!(rows.len() == 3, "hanya {}/3 baris, tanpa error", rows.len());
    Ok("3/3 baris".into())
}

/// Tanpa pembungkus: satu balasan telat membuat sesi `snmp2` gagal terus,
/// karena setiap permintaan membaca balasan untuk permintaan sebelumnya.
pub async fn snmp2_raw_desync() -> Outcome {
    let agent = TestAgent::start(0, 1)?;
    let proxy = delay_first_reply(agent.addr, Duration::from_millis(200)).await?;
    let mut session = snmp2::AsyncSession::new_v2c(proxy, COMMUNITY.as_bytes(), 1).await?;
    let oid = snmp2::Oid::from(&[1, 3, 6, 1, 2, 1, 1, 1, 0]).map_err(|e| format!("{e:?}"))?;
    let first = tokio::time::timeout(Duration::from_millis(100), session.get(&oid)).await;
    ensure!(first.is_err(), "permintaan pertama seharusnya timeout");
    tokio::time::sleep(Duration::from_millis(300)).await;
    for n in 1..=10 {
        let result = session.get(&oid).await.map(|_| ());
        ensure!(
            result == Err(snmp2::Error::RequestIdMismatch),
            "permintaan ke-{n}: {result:?}"
        );
        // Beri waktu balasan ini tiba sebelum permintaan berikutnya.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok("terbukti: 10 dari 10 permintaan sesudahnya gagal".into())
}
