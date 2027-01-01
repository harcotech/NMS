//! Mematikan dan menyalakan port lewat SSH, dengan MikroTik tiruan yang menjawab seperti RouterOS 7.25.3.

mod common;

use std::sync::{Arc, Mutex, PoisonError};

use async_snmp::Value;
use common::{AnyResult, Mib, Running, agent, device, poller};
use nms_shared::switching::context;
use nms_worker::poll::Poller;
use nms_worker::ports::{self, Remote};
use nms_worker::ssh::{Login, Reply, SshError};
use secrecy::ExposeSecret;
use sqlx::PgPool;
use uuid::Uuid;

type TestResult = AnyResult<()>;

const KEY: &str = "ssh-ed25519 AAAA";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mood {
    #[default]
    Works,
    /// Perintah diterima, tetapi portnya tidak berubah.
    Stuck,
    /// Ditolak sekali karena terlalu sering login, lalu diterima.
    Busy,
    /// Portnya berubah, lalu sambungannya hilang.
    Lost,
    ReadOnly,
}

#[derive(Clone, Default)]
struct Router {
    mib: Mib,
    mood: Arc<Mutex<Mood>>,
    /// Penyala otomatis terpasang.
    timer: Arc<Mutex<bool>>,
    commands: Arc<Mutex<Vec<String>>>,
}

fn locked<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Router {
    fn mood(&self, mood: Mood) {
        *locked(&self.mood) = mood;
    }
}

impl Remote for Router {
    async fn run(&self, login: &Login, command: &str) -> Result<Reply, SshError> {
        locked(&self.commands).push(command.to_owned());
        let reply = |output: &str| {
            Ok(Reply {
                output: output.into(),
                host_key: KEY.into(),
            })
        };
        if login.username != "nms" || login.password.expose_secret() != "benar" {
            return Err(SshError::Denied);
        }
        if login.host_key.as_deref().is_some_and(|key| key != KEY) {
            return Err(SshError::HostKeyChanged);
        }
        let mood = *locked(&self.mood);
        match mood {
            Mood::Busy => {
                self.mood(Mood::Works);
                return Err(SshError::Denied);
            }
            Mood::ReadOnly => {
                return reply("not enough permissions (9) (/system/scheduler/add; line 1)\n");
            }
            _ => {}
        }
        let (off, on) = ("; /interface disable *1;", "/interface enable *1; ");
        let admin = if let Some(at) = command.find(off) {
            let timer = command.find("/system scheduler add name=\"nms-port-1\"");
            assert!(
                timer.is_some_and(|t| t < at),
                "penyala otomatis harus dipasang dulu"
            );
            *locked(&self.timer) = true;
            2
        } else if command.starts_with(on) {
            *locked(&self.timer) = false;
            1
        } else {
            assert!(
                !command.contains("/interface"),
                "uji login tidak boleh menyentuh port"
            );
            return reply("nms-ok\n");
        };
        if mood != Mood::Stuck {
            self.mib.set(&[2, 2, 1, 7, 1], Value::Integer(admin));
        }
        if mood == Mood::Lost {
            return Err(SshError::Lost);
        }
        reply("nms-ok\n")
    }
}

struct Setup {
    poller: Poller,
    router: Router,
    device: Uuid,
    port: Uuid,
    link: Uuid,
    _agent: Running,
}

async fn setup(db: &PgPool) -> AnyResult<Setup> {
    let poller = poller(db)?;
    let router = Router {
        mib: Mib::switch(),
        ..Router::default()
    };
    let agent = agent(&router.mib, 0)?;
    let id = device(&poller, "CRS", agent.port).await?;
    let far = device(&poller, "SW-02", 9).await?;
    let password = poller.cipher.encrypt(&"benar".into(), &context(id))?;
    sqlx::query(
        "INSERT INTO device_ssh (device_id, username, password_enc) VALUES ($1, 'nms', $2)",
    )
    .bind(id)
    .bind(password)
    .execute(db)
    .await?;
    sqlx::raw_sql(
        "UPDATE devices SET sys_object_id = '1.3.6.1.4.1.14988.1';
         INSERT INTO interfaces (device_id, if_index, if_name, admin_status, oper_status,
                                 status_read_at, last_seen_at)
         SELECT id, 1, 'Gi0/1', 1, 1, now(), now() FROM devices;
         INSERT INTO vpn_peers (name, public_key, preshared_key_enc, tunnel_ip, allowed_subnets)
         VALUES ('Pamah', repeat('A', 44), '', '10.99.10.2', '{127.0.0.0/29}');
         INSERT INTO notification_channels (name, provider, target) VALUES ('grup', 'telegram', '1');",
    )
    .execute(db)
    .await?;
    let port: Uuid = sqlx::query_scalar("SELECT id FROM interfaces WHERE device_id = $1")
        .bind(id)
        .fetch_one(db)
        .await?;
    let link = sqlx::query_scalar(
        "INSERT INTO network_links (name, a_device_id, a_interface_id, b_device_id, b_interface_id, status)
         SELECT 'A -> B', $1, $2, $3, id, 'up' FROM interfaces WHERE device_id = $3 RETURNING id",
    )
    .bind(id)
    .bind(port)
    .bind(far)
    .fetch_one(db)
    .await?;
    sqlx::query("INSERT INTO controlled_ports VALUES ($1)")
        .bind(port)
        .execute(db)
        .await?;
    Ok(Setup {
        poller,
        router,
        device: id,
        port,
        link,
        _agent: agent,
    })
}

impl Setup {
    fn db(&self) -> &PgPool {
        &self.poller.db
    }

    /// Galat dari uji login.
    async fn log_in(&self) -> AnyResult<Option<String>> {
        sqlx::query("UPDATE device_ssh SET test_requested_at = now(), tested_at = NULL")
            .execute(self.db())
            .await?;
        ports::test_login(&self.poller, &self.router, self.device).await?;
        Ok(
            sqlx::query_scalar("SELECT test_error FROM device_ssh WHERE tested_at IS NOT NULL")
                .fetch_one(self.db())
                .await?,
        )
    }

    async fn command(&self, command: &str) -> AnyResult<Uuid> {
        let id = sqlx::query_scalar(
            "INSERT INTO port_cuts (interface_id, command) VALUES ($1, $2)
             ON CONFLICT (interface_id) WHERE ended_at IS NULL
                DO UPDATE SET command = $2, commanded_at = now(), claimed = false
             RETURNING id",
        )
        .bind(self.port)
        .bind(command)
        .fetch_one(self.db())
        .await?;
        ports::execute(&self.poller, &self.router, id).await?;
        Ok(id)
    }

    async fn sweep(&self) -> TestResult {
        Ok(ports::sweep(&self.poller, &self.router).await?)
    }

    /// (masih mati, galat)
    async fn cut(&self, id: Uuid) -> AnyResult<(bool, Option<String>)> {
        Ok(sqlx::query_as(
            "SELECT off_at IS NOT NULL AND ended_at IS NULL, error FROM port_cuts WHERE id = $1",
        )
        .bind(id)
        .fetch_one(self.db())
        .await?)
    }

    async fn refused(&self, reason: &str) -> TestResult {
        let id = self.command("off").await?;
        let (off, error) = self.cut(id).await?;
        let error = error.ok_or("tanpa alasan")?;
        assert!(!off && error.contains(reason), "{reason}: {error}");
        assert!(
            self.muted().await? < 3.0,
            "maintenance tidak boleh tertinggal"
        );
        Ok(())
    }

    async fn messages(&self) -> AnyResult<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT payload_json->>'text' FROM notification_outbox ORDER BY created_at, dedup_key",
        )
        .fetch_all(self.db())
        .await?)
    }

    /// Menit sampai maintenance jalurnya berakhir.
    async fn muted(&self) -> AnyResult<f64> {
        Ok(sqlx::query_scalar(
            "SELECT coalesce(extract(epoch FROM maintenance_until - now()) / 60, 0)::float8
             FROM network_links WHERE id = $1",
        )
        .bind(self.link)
        .fetch_one(self.db())
        .await?)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_port_goes_off_and_comes_back(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.refused("belum pernah berhasil diuji").await?;
    assert!(locked(&s.router.commands).is_empty());
    assert_eq!(s.log_in().await?, None);

    let id = s.command("off").await?;
    assert_eq!(s.cut(id).await?, (true, None));
    assert!(*locked(&s.router.timer), "port harus bisa menyala sendiri");
    assert!((61.0..64.0).contains(&s.muted().await?));
    let text = s.messages().await?;
    assert_eq!(text.len(), 1);
    assert!(
        text[0].starts_with("[PORT DIMATIKAN] CRS - Gi0/1\n"),
        "{}",
        text[0]
    );
    assert!(text[0].contains("Notifikasi jalur A -> B ditahan"));
    // Masih mati: pemeriksaan berkala tidak menganggapnya kembali.
    s.sweep().await?;
    assert!(s.cut(id).await?.0);

    let id = s.command("on").await?;
    assert_eq!(s.cut(id).await?, (false, None));
    assert!(
        !*locked(&s.router.timer),
        "penyala otomatis tidak boleh tertinggal"
    );
    assert!(s.muted().await? < 3.0);
    let text = s.messages().await?;
    assert_eq!(text.len(), 2);
    assert!(
        text[1].starts_with("[PORT DINYALAKAN] CRS - Gi0/1\nOleh: otomatis\n"),
        "{}",
        text[1]
    );
    let everything: String = sqlx::query_scalar(
        "SELECT concat((SELECT string_agg(c::text, '') FROM port_cuts c),
                       (SELECT string_agg(s::text, '') FROM device_ssh s))",
    )
    .fetch_one(&db)
    .await?;
    assert!(!everything.contains("benar"), "password harus terenkripsi");
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_device_or_the_sweep_brings_it_back(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.log_in().await?;
    // Perangkat menyalakannya sendiri, lalu polling membacanya.
    let id = s.command("off").await?;
    sqlx::query("UPDATE interfaces SET admin_status = 1, status_read_at = now() WHERE id = $1")
        .bind(s.port)
        .execute(&db)
        .await?;
    s.sweep().await?;
    assert!(!s.cut(id).await?.0);
    s.router.mib.set(&[2, 2, 1, 7, 1], Value::Integer(1));

    // Perangkat tidak melakukannya dan tidak bisa: dicoba dari NMS sekali semenit, lalu dikabarkan sekali.
    let id = s.command("off").await?;
    let long_ago = "UPDATE port_cuts SET commanded_at = now() - interval '66 minutes', off_at = now() - interval '66 minutes',
                           ends_at = now() - interval '6 minutes' WHERE ended_at IS NULL";
    sqlx::raw_sql(long_ago).execute(&db).await?;
    s.router.mood(Mood::Stuck);
    let before = locked(&s.router.commands).len();
    s.sweep().await?;
    s.sweep().await?;
    assert_eq!(
        locked(&s.router.commands).len(),
        before + 1,
        "router tidak boleh dibanjiri login"
    );
    sqlx::raw_sql(long_ago).execute(&db).await?;
    s.sweep().await?;
    assert!(s.cut(id).await?.0);
    let text = s.messages().await?;
    assert_eq!(
        text.iter().filter(|t| t.contains("BELUM MENYALA")).count(),
        1
    );
    s.router.mood(Mood::Works);
    sqlx::raw_sql(long_ago).execute(&db).await?;
    s.sweep().await?;
    assert!(!s.cut(id).await?.0);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_lost_answer_counts_as_off(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.log_in().await?;
    s.router.mood(Mood::Lost);
    let id = s.command("off").await?;
    assert_eq!(s.cut(id).await?, (true, None));
    assert!(s.messages().await?[0].contains("Belum terkonfirmasi"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_throttled_login_is_retried_once(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.log_in().await?;
    s.router.mood(Mood::Busy);
    let id = s.command("off").await?;
    assert_eq!(s.cut(id).await?, (true, None));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn unsafe_commands_are_refused(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.router.mood(Mood::ReadOnly);
    assert!(
        s.log_in()
            .await?
            .is_some_and(|e| e.contains("read dan write"))
    );
    s.router.mood(Mood::Works);
    s.log_in().await?;

    s.router.mib.set(&[2, 2, 1, 7, 1], Value::Integer(2));
    s.refused("sudah dimatikan").await?;
    s.router.mib.set(&[2, 2, 1, 7, 1], Value::Integer(1));
    let name = |name: &str| Value::OctetString(name.to_owned().into());
    s.router.mib.set(&[31, 1, 1, 1, 1, 1], name("sfp9"));
    s.refused("nama port").await?;
    s.router.mib.set(&[31, 1, 1, 1, 1, 1], name("Gi0/1"));
    for (broken, fixed, reason) in [
        (
            "UPDATE vpn_peers SET allowed_subnets = '{}'",
            "UPDATE vpn_peers SET allowed_subnets = '{127.0.0.0/29}'",
            "VPN",
        ),
        (
            "UPDATE devices SET sys_object_id = '1.3.6.1.4.1.9.1.1'",
            "UPDATE devices SET sys_object_id = '1.3.6.1.4.1.14988.1'",
            "baru MikroTik",
        ),
        (
            "UPDATE device_ssh SET host_key = 'ssh-ed25519 BBBB'",
            "UPDATE device_ssh SET host_key = 'ssh-ed25519 AAAA'",
            "berubah",
        ),
        (
            "DELETE FROM controlled_ports",
            "INSERT INTO controlled_ports SELECT id FROM interfaces",
            "tidak diizinkan",
        ),
    ] {
        sqlx::raw_sql(broken).execute(&db).await?;
        s.refused(reason).await?;
        sqlx::raw_sql(fixed).execute(&db).await?;
    }

    // Perintah basi tidak pernah dijalankan.
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO port_cuts (interface_id, command, commanded_at)
         VALUES ($1, 'off', now() - interval '20 seconds') RETURNING id",
    )
    .bind(s.port)
    .fetch_one(&db)
    .await?;
    let before = locked(&s.router.commands).len();
    ports::execute(&s.poller, &s.router, id).await?;
    s.sweep().await?;
    assert_eq!(locked(&s.router.commands).len(), before);
    let (off, error) = s.cut(id).await?;
    assert!(!off && error.is_some());
    assert!(s.messages().await?.is_empty());
    Ok(())
}

/// Dianggap mati, supaya bisa di-Enable, sampai polling membaca portnya menyala.
#[sqlx::test(migrations = "../../migrations")]
async fn an_unseen_change_counts_as_off(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.log_in().await?;
    s.router.mood(Mood::Stuck);
    let id = s.command("off").await?;
    s.sweep().await?;
    assert_eq!(s.cut(id).await?, (true, None));
    assert!(s.messages().await?[0].contains("Belum terkonfirmasi"));
    sqlx::raw_sql("UPDATE interfaces SET admin_status = 1, status_read_at = now()")
        .execute(&db)
        .await?;
    s.sweep().await?;
    assert_eq!(s.cut(id).await?, (false, None));
    assert!(s.muted().await? < 3.0);
    Ok(())
}
