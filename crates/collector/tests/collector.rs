//! Collector lengkap lewat soket sungguhan. Tiap perangkat memakai alamat loopback sendiri.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use async_snmp::{
    Auth, AuthProtocol, AuthoritativeEngine, Client, LocalEngine, Oid, PrivProtocol, UsmConfig,
    Value, VarBind, oid,
};
use nms_collector::service::{Addresses, Service};
use nms_shared::config::{CollectorConfig, CommonConfig, DatabaseConfig};
use nms_shared::credentials;
use nms_shared::crypto::SecretCipher;
use nms_shared::events::{CHANNEL, Event, LinkSource, LinkState};
use nms_shared::snmp::{self, Credentials, Key, V3Security};
use nms_shared::timezone::AppTimezone;
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpSocket, UdpSocket};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use uuid::Uuid;

type AnyError = Box<dyn std::error::Error + Send + Sync>;
type TestResult<T = ()> = Result<T, AnyError>;

const LIMIT: u32 = 50;

fn cipher() -> TestResult<SecretCipher> {
    Ok(SecretCipher::from_base64(
        &"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWY=".into(),
    )?)
}

fn v2c(community: &str) -> Credentials {
    Credentials::V2c {
        community: community.into(),
    }
}

fn v3(name: &str, auth: &str, privacy: snmp::PrivProtocol) -> Credentials {
    Credentials::V3 {
        username: name.into(),
        security: V3Security::AuthPriv(
            Key {
                protocol: snmp::AuthProtocol::Sha256,
                password: auth.into(),
            },
            Key {
                protocol: privacy,
                password: "privasi-uji".into(),
            },
        ),
    }
}

/// Perangkat di 127.0.0.`host` dengan port `ether2` (ifIndex 2).
async fn device(db: &PgPool, host: u8, access: &Credentials) -> TestResult<(Uuid, Uuid)> {
    let mut tx = db.begin().await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO devices (name, hostname_or_ip, snmp_version) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(format!("sw{host}"))
    .bind(format!("127.0.0.{host}"))
    .bind(access.version())
    .fetch_one(&mut *tx)
    .await?;
    credentials::store(&mut tx, &cipher()?, id, access).await?;
    let port = sqlx::query_scalar(
        "INSERT INTO interfaces (device_id, if_index, if_name) VALUES ($1, 2, 'ether2') RETURNING id",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((id, port))
}

struct Running {
    at: Addresses,
    stop: oneshot::Sender<()>,
    task: JoinHandle<TestResult>,
}

impl Running {
    async fn stop(self) -> TestResult {
        let _ = self.stop.send(());
        self.task.await?
    }

    fn trap(&self) -> TestResult<SocketAddr> {
        Ok(self.at.trap.ok_or("tanpa alamat trap")?)
    }
}

async fn start(db: &PgPool) -> TestResult<Running> {
    start_with(db, false).await
}

async fn start_with(db: &PgPool, vpn: bool) -> TestResult<Running> {
    let any = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let config = CollectorConfig {
        common: CommonConfig {
            database: DatabaseConfig {
                options: (*db.connect_options()).clone(),
                max_connections: 5,
            },
            cipher: cipher()?,
            timezone: AppTimezone::parse("Asia/Jakarta")?,
        },
        trap_bind: any,
        syslog_udp_bind: any,
        syslog_tcp_bind: any,
        allowed: if vpn {
            Vec::new()
        } else {
            vec!["127.0.0.0/24".parse()?]
        },
        allow_vpn: vpn,
        max_logs_per_device: LIMIT,
        retention_days: 14,
        max_log_mb: 1,
        heartbeat: None,
    };
    let service = Service::start(db.clone(), config).await?;
    let at = service.addresses()?;
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(service.run(async {
        let _ = stopped.await;
    }));
    // Tanda hidup pertama ditulis setelah daftar perangkat dimuat.
    wait(db, "SELECT count(*) FROM system_heartbeats", 2).await?;
    Ok(Running { at, stop, task })
}

async fn wait(db: &PgPool, query: &'static str, expected: i64) -> TestResult {
    let mut seen = 0;
    for _ in 0..200 {
        seen = sqlx::query_scalar(query).fetch_one(db).await?;
        if seen == expected {
            return Ok(());
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err(format!("{query}: {seen}, seharusnya {expected}").into())
}

async fn link_event(
    events: &mut PgListener,
) -> TestResult<(Uuid, Option<Uuid>, LinkState, LinkSource)> {
    loop {
        let event = timeout(Duration::from_secs(5), events.recv()).await??;
        if let Event::LinkEvent {
            device_id,
            interface_id,
            state,
            source,
            ..
        } = serde_json::from_str(event.payload())?
        {
            return Ok((device_id, interface_id, state, source));
        }
    }
}

async fn listen(db: &PgPool) -> TestResult<PgListener> {
    let mut events = PgListener::connect_with(db).await?;
    events.listen(CHANNEL).await?;
    Ok(events)
}

const LINK_DOWN: &[u32] = &[1, 3, 6, 1, 6, 3, 1, 1, 5, 3];
const LINK_UP: &[u32] = &[1, 3, 6, 1, 6, 3, 1, 1, 5, 4];

async fn send_trap(client: &Client, id: &[u32]) -> TestResult {
    let index = VarBind::new(oid!(1, 3, 6, 1, 2, 1, 2, 2, 1, 1, 2), Value::Integer(2));
    client
        .send_trap(&Oid::from_slice(id), 100, vec![index])
        .await?;
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn link_traps_arrive_within_a_second(db: PgPool) -> TestResult {
    let (sw, port) = device(&db, 1, &v2c("rahasia-trap")).await?;
    let running = start(&db).await?;
    let mut events = listen(&db).await?;
    let target = running.trap()?;

    let wrong = Client::builder(target, Auth::v2c("salah"))
        .connect()
        .await?;
    send_trap(&wrong, LINK_DOWN).await?;

    let client = Client::builder(target, Auth::v2c("rahasia-trap"))
        .connect()
        .await?;
    for (id, state) in [(LINK_DOWN, LinkState::Down), (LINK_UP, LinkState::Up)] {
        let sent = Instant::now();
        send_trap(&client, id).await?;
        // Trap dengan community salah tidak boleh muncul lebih dulu.
        assert_eq!(
            link_event(&mut events).await?,
            (sw, Some(port), state, LinkSource::Trap)
        );
        let elapsed = sent.elapsed();
        println!("trap sampai event: {elapsed:?}");
        assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    }
    wait(&db, "SELECT count(*) FROM device_logs", 2).await?;
    let late: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM device_logs
         WHERE parsed_event_type NOT IN ('link_down', 'link_up') OR app_name <> 'snmptrap'
            OR abs(extract(epoch FROM now() - received_at)) > 5 OR message LIKE '%rahasia%'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(late, 0);
    running.stop().await
}

#[sqlx::test(migrations = "../../migrations")]
async fn v3_traps_need_the_devices_own_keys(db: PgPool) -> TestResult {
    let (sw, port) = device(
        &db,
        1,
        &v3("noc", "kunci-auth-uji", snmp::PrivProtocol::Aes128),
    )
    .await?;
    // Perangkat DES dan perangkat lain tidak boleh menggagalkan pemuatan kredensial.
    device(
        &db,
        2,
        &v3("lama", "kunci-lain-uji", snmp::PrivProtocol::Des),
    )
    .await?;
    let running = start(&db).await?;
    let mut events = listen(&db).await?;

    let sender = async |auth: &str, private: bool, engine: &[u8]| -> TestResult<Client> {
        let user = UsmConfig::new("noc");
        let user = if private {
            user.auth_priv(
                AuthProtocol::Sha256,
                auth,
                PrivProtocol::Aes128,
                "privasi-uji",
            )?
        } else {
            user.auth(AuthProtocol::Sha256, auth)?
        };
        let engine = AuthoritativeEngine::install(engine.to_vec(), |_| {
            Ok::<(), std::convert::Infallible>(())
        })?;
        Ok(Client::builder(running.trap()?, user)
            .local_engine(LocalEngine::new(engine)?)
            .connect()
            .await?)
    };
    send_trap(
        &sender("kunci-salah-uji", true, b"\x80\0\0\0\x05salah").await?,
        LINK_UP,
    )
    .await?;
    // Tanpa enkripsi padahal perangkatnya diatur authPriv.
    send_trap(
        &sender("kunci-auth-uji", false, b"\x80\0\0\0\x05lemah").await?,
        LINK_UP,
    )
    .await?;
    send_trap(
        &sender("kunci-auth-uji", true, b"\x80\0\0\0\x05benar").await?,
        LINK_DOWN,
    )
    .await?;
    assert_eq!(
        link_event(&mut events).await?,
        (sw, Some(port), LinkState::Down, LinkSource::Trap)
    );
    running.stop().await?;

    // Identitas mesin tetap, boots naik setiap start.
    let first: Vec<u8> = sqlx::query_scalar("SELECT engine_id FROM snmp_engine")
        .fetch_one(&db)
        .await?;
    sqlx::query("DELETE FROM system_heartbeats")
        .execute(&db)
        .await?;
    start(&db).await?.stop().await?;
    let second: (Vec<u8>, i32) = sqlx::query_as("SELECT engine_id, boots FROM snmp_engine")
        .fetch_one(&db)
        .await?;
    assert_eq!(second, (first, 2));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn syslog_over_udp_and_tcp(db: PgPool) -> TestResult {
    let (sw, port) = device(&db, 1, &v2c("x")).await?;
    let running = start(&db).await?;
    let mut events = listen(&db).await?;

    let known = UdpSocket::bind("127.0.0.1:0").await?;
    let line = b"<187>7: Dec 25 10:15:42: %LINK-3-UPDOWN: Interface ether2, changed state to down";
    known.send_to(line, running.at.syslog_udp).await?;
    assert_eq!(
        link_event(&mut events).await?,
        (sw, Some(port), LinkState::Down, LinkSource::Syslog)
    );
    // Belum terdaftar: disimpan tanpa perangkat dan tanpa event. Di luar jaringan: ditolak.
    for source in ["127.0.0.9:0", "127.0.9.9:0"] {
        let socket = UdpSocket::bind(source).await?;
        socket
            .send_to(b"<30>ether2 link down", running.at.syslog_udp)
            .await?;
    }

    let socket = TcpSocket::new_v4()?;
    socket.bind("127.0.0.1:0".parse()?)?;
    let mut stream = socket.connect(running.at.syslog_tcp).await?;
    stream
        .write_all(b"<14>1 2026-12-25T10:15:42+07:00 sw1 app - - - satu\n12 <14>dua\nbaris<14>tiga")
        .await?;
    stream.shutdown().await?;

    wait(&db, "SELECT count(*) FROM device_logs", 5).await?;
    let rows: Vec<(Option<Uuid>, String, String, Option<i16>)> = sqlx::query_as(
        "SELECT device_id, host(source_ip), message, severity FROM device_logs ORDER BY message",
    )
    .fetch_all(&db)
    .await?;
    let row = |device, ip: &str, text: &str, severity| (device, ip.into(), text.into(), severity);
    assert_eq!(
        rows,
        [
            row(
                Some(sw),
                "127.0.0.1",
                "%LINK-3-UPDOWN: Interface ether2, changed state to down",
                Some(3)
            ),
            row(Some(sw), "127.0.0.1", "dua\nbari", Some(6)),
            row(None, "127.0.0.9", "ether2 link down", Some(6)),
            row(Some(sw), "127.0.0.1", "s<14>tiga", None),
            row(Some(sw), "127.0.0.1", "satu", Some(6)),
        ]
    );
    running.stop().await
}

/// Setelah VPN MikroTik tersambung ulang, nama yang sama ada di beberapa ifIndex.
#[sqlx::test(migrations = "../../migrations")]
async fn link_events_by_name_pick_the_live_interface(db: PgPool) -> TestResult {
    let (sw, _) = device(&db, 1, &v2c("x")).await?;
    // 31 dan 32 sama-sama ada; 32 terakhir terlihat. 30 dan 40 sudah hilang.
    sqlx::query(
        "INSERT INTO interfaces (device_id, if_index, if_name, oper_status, last_seen_at)
         SELECT $1, i, '<ovpn-SERVER300>', oper, now() - age * interval '1 minute'
         FROM (VALUES (30, 6, 9), (31, 1, 5), (32, 1, 1), (40, 6, 0)) t (i, oper, age)",
    )
    .bind(sw)
    .execute(&db)
    .await?;
    let running = start(&db).await?;
    let mut events = listen(&db).await?;
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let line = b"<30>interface,info <ovpn-SERVER300> link up";
    let picked = async |events: &mut PgListener| -> TestResult<i32> {
        socket.send_to(line, running.at.syslog_udp).await?;
        let port = link_event(events).await?.1;
        Ok(
            sqlx::query_scalar("SELECT if_index FROM interfaces WHERE id = $1")
                .bind(port)
                .fetch_one(&db)
                .await?,
        )
    };
    assert_eq!(picked(&mut events).await?, 32);
    // Semuanya hilang: yang terakhir terlihat.
    sqlx::query("UPDATE interfaces SET oper_status = 6 WHERE if_index <> 2")
        .execute(&db)
        .await?;
    assert_eq!(picked(&mut events).await?, 40);
    running.stop().await
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_log_storm_stays_contained(db: PgPool) -> TestResult {
    let (noisy, _) = device(&db, 1, &v2c("x")).await?;
    let (quiet, port) = device(&db, 2, &v2c("x")).await?;
    let running = start(&db).await?;
    let mut events = listen(&db).await?;
    let target = running.at.syslog_udp;

    let flood = tokio::spawn(async move {
        let socket = UdpSocket::bind("127.0.0.1:0").await?;
        let start = Instant::now();
        let mut sent = 0u32;
        while start.elapsed() < Duration::from_secs(4) {
            for _ in 0..100 {
                socket
                    .send_to(b"<30>pesan berulang tanpa henti", target)
                    .await?;
                sent += 1;
            }
            tokio::task::yield_now().await;
        }
        Ok::<u32, std::io::Error>(sent)
    });
    sleep(Duration::from_secs(1)).await;
    let socket = UdpSocket::bind("127.0.0.2:0").await?;
    // UDP boleh hilang di antrean sistem operasi, jadi dikirim beberapa kali seperti switch sungguhan.
    let sent = Instant::now();
    for _ in 0..5 {
        socket.send_to(b"<30>ether2 link down", target).await?;
        sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        link_event(&mut events).await?,
        (quiet, Some(port), LinkState::Down, LinkSource::Syslog)
    );
    let elapsed = sent.elapsed();
    let count = flood.await??;
    wait(
        &db,
        "SELECT count(*) FROM alerts WHERE rule_type = 'log_storm' AND status = 'open'",
        1,
    )
    .await?;
    let alerted: Uuid = sqlx::query_scalar("SELECT device_id FROM alerts")
        .fetch_one(&db)
        .await?;
    assert_eq!(alerted, noisy);
    running.stop().await?;
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM device_logs WHERE device_id = $1")
        .bind(noisy)
        .fetch_one(&db)
        .await?;
    println!("dikirim {count}, disimpan {stored}, event perangkat lain dalam {elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    // Empat detik banjir menyentuh paling banyak enam jendela satu detik.
    assert!(stored > 0 && stored <= i64::from(LIMIT) * 6, "{stored}");
    assert!(i64::from(count) > stored * 10);

    // Alert selesai sendiri setelah badainya tidak ada lagi, juga bila collector sempat mati.
    sqlx::query("DELETE FROM system_heartbeats")
        .execute(&db)
        .await?;
    let running = start(&db).await?;
    wait(
        &db,
        "SELECT count(*) FROM alerts WHERE status = 'resolved'",
        1,
    )
    .await?;
    running.stop().await?;
    Ok(())
}

fn ber(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u16::try_from(body.len()).unwrap_or(u16::MAX).to_be_bytes();
    [&[tag, 0x82, length[0], length[1]], body].concat()
}

/// Trap v2c dengan satu varbind teks.
fn raw_trap(community: &str, text: &[u8]) -> Vec<u8> {
    let bind = |id: &[u8], value: Vec<u8>| ber(0x30, &[ber(0x06, id), value].concat());
    let enterprise = [0x2b, 6, 1, 4, 1, 9, 9, 1];
    let binds = [
        bind(&[0x2b, 6, 1, 2, 1, 1, 3, 0], ber(0x43, &[1])),
        bind(&[0x2b, 6, 1, 6, 3, 1, 1, 4, 1, 0], ber(0x06, &enterprise)),
        bind(&enterprise, ber(0x04, text)),
    ]
    .concat();
    let (zero, id) = (ber(0x02, &[0]), ber(0x02, &[7]));
    let pdu = ber(0xa7, &[id, zero.clone(), zero, ber(0x30, &binds)].concat());
    let version = ber(0x02, &[1]);
    ber(
        0x30,
        &[version, ber(0x04, community.as_bytes()), pdu].concat(),
    )
}

/// Log yang mencapai batas ukuran tidak boleh memenuhi disk, tetapi yang penting tetap tersimpan.
#[sqlx::test(migrations = "../../migrations")]
async fn a_full_log_store_keeps_only_what_matters(db: PgPool) -> TestResult {
    device(&db, 1, &v2c("x")).await?;
    sqlx::raw_sql(
        "SELECT maintain_device_logs(14);
         INSERT INTO device_logs (source_ip, message, received_at)
         SELECT '127.0.0.1', repeat(md5(n::text), 30), now() FROM generate_series(1, 2000) n",
    )
    .execute(&db)
    .await?;
    let running = start(&db).await?;
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    for line in ["<30>biasa", "<27>galat", "<30>ether2 link down"] {
        socket
            .send_to(line.as_bytes(), running.at.syslog_udp)
            .await?;
    }
    wait(&db, "SELECT count(*) FROM device_logs", 2002).await?;
    wait(
        &db,
        "SELECT count(*) FROM system_heartbeats
         WHERE component = 'syslog_collector' AND status = 'degraded'
           AND details_json @> '{\"full\": true, \"over_size\": 1}'",
        1,
    )
    .await?;
    running.stop().await?;
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT message FROM device_logs WHERE length(message) < 100 ORDER BY message",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(stored, ["ether2 link down", "galat"]);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_oversized_trap_does_not_lose_its_batch(db: PgPool) -> TestResult {
    device(&db, 1, &v2c("rahasia-trap")).await?;
    let running = start(&db).await?;
    let client = Client::builder(running.trap()?, Auth::v2c("rahasia-trap"))
        .connect()
        .await?;
    send_trap(&client, LINK_DOWN).await?;
    // Pustaka menolak mengirim trap di atas satu MTU, jadi paketnya disusun sendiri.
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let packet = raw_trap("rahasia-trap", "€".repeat(3100).as_bytes());
    socket.send_to(&packet, running.trap()?).await?;
    send_trap(&client, LINK_UP).await?;
    wait(&db, "SELECT count(*) FROM device_logs", 3).await?;
    let longest: i32 = sqlx::query_scalar("SELECT max(octet_length(message)) FROM device_logs")
        .fetch_one(&db)
        .await?;
    assert!((1900..=2000).contains(&longest), "{longest}");
    running.stop().await
}

/// Jaringan site VPN diterima dan dicabut tanpa memulai ulang collector.
#[sqlx::test(migrations = "../../migrations")]
async fn vpn_networks_are_followed(db: PgPool) -> TestResult {
    let running = start_with(&db, true).await?;
    let sender = UdpSocket::bind("127.0.0.7:0").await?;
    let send = async |text: &str| sender.send_to(text.as_bytes(), running.at.syslog_udp).await;
    send("<30>ditolak").await?;
    sqlx::query(
        "INSERT INTO vpn_peers (name, public_key, preshared_key_enc, tunnel_ip, allowed_subnets)
         VALUES ('Pamah', repeat('A', 44), '', '10.99.10.2', '{127.0.0.0/29}')",
    )
    .execute(&db)
    .await?;
    let count = "SELECT count(*) FROM device_logs WHERE message = 'diterima'";
    let mut stored = 0i64;
    for _ in 0..80 {
        send("<30>diterima").await?;
        sleep(Duration::from_millis(100)).await;
        stored = sqlx::query_scalar(count).fetch_one(&db).await?;
        if stored > 0 {
            break;
        }
    }
    assert!(stored > 0, "jaringan site belum diterima");
    let refused: i64 =
        sqlx::query_scalar("SELECT count(*) FROM device_logs WHERE message = 'ditolak'")
            .fetch_one(&db)
            .await?;
    assert_eq!(refused, 0);
    running.stop().await
}
