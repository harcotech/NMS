//! Mematikan port untuk OTDR, dengan MikroTik tiruan yang hanya menerima skrip yang terpasang.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_snmp::agent::Agent;
use async_snmp::handler::BoxFuture;
use async_snmp::{
    AuthProtocol, AuthoritativeEngine, ListenerSource, Oid, PrivProtocol, SetHandler, SetRequest,
    SetResult, SetValidationError, UsmConfig, UsmUserEntry, Value, oid,
};
use common::{AnyResult, Mib, device, poller};
use nms_shared::otdr::{Keys, commands};
use nms_worker::otdr;
use nms_worker::poll::Poller;
use secrecy::ExposeSecret;
use sqlx::PgPool;
use uuid::Uuid;

type TestResult = AnyResult<()>;

const ENGINE: &[u8] = b"mikrotik-uji";
const SCRIPTS: [u32; 10] = [4, 1, 14988, 1, 1, 8, 1, 1, 2, 0];

#[derive(Clone, Default)]
struct Router {
    mib: Mib,
    /// Skrip diterima, tetapi portnya tidak berubah.
    stuck: Arc<AtomicBool>,
}

impl Router {
    fn install(&self, number: u32, name: &str) {
        let mut oid = SCRIPTS;
        oid[9] = number;
        self.mib
            .put(&oid, Value::OctetString(name.to_owned().into()));
    }
}

impl SetHandler for Router {
    fn set<'a>(&'a self, request: SetRequest<'a>) -> BoxFuture<'a, SetResult> {
        let run: Oid = oid!(1, 3, 6, 1, 4, 1, 14988, 1, 1, 8, 1, 1, 3);
        let mut result = Ok(());
        for binding in request.bindings() {
            let admin = match binding.oid().as_ref().strip_prefix(run.as_ref()) {
                Some([1]) => 2,
                Some([2]) => 1,
                _ => {
                    result = Err(binding.reject(SetValidationError::NotWritable));
                    break;
                }
            };
            if !self.stuck.load(Ordering::Relaxed) {
                self.mib.set(&[2, 2, 1, 7, 1], Value::Integer(admin));
            }
        }
        Box::pin(async { result })
    }
}

struct Setup {
    poller: Poller,
    router: Router,
    port: Uuid,
    link: Uuid,
    agent: tokio::task::JoinHandle<()>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.agent.abort();
    }
}

/// Kata sandi dibaca dari perintah yang dipasang di MikroTik, jadi keduanya pasti cocok.
fn quoted<'a>(text: &'a str, key: &str) -> AnyResult<&'a str> {
    let rest = text
        .split(&format!("{key}=\""))
        .nth(1)
        .ok_or("tanpa sandi")?;
    Ok(rest.split('"').next().unwrap_or_default())
}

async fn setup(db: &PgPool) -> AnyResult<Setup> {
    let poller = poller(db)?;
    let keys = Keys::generate();
    let installed = commands([10, 99, 10, 1].into(), &keys, &[1])?;
    let installed = installed.expose_secret();
    let user = UsmConfig::new("nms-otdr").auth_priv(
        AuthProtocol::Sha1,
        quoted(installed, "authentication-password")?,
        PrivProtocol::Aes128,
        quoted(installed, "encryption-password")?,
    )?;
    let router = Router {
        mib: Mib::switch(),
        ..Router::default()
    };
    let running = Agent::builder()
        .listener(ListenerSource::udp("127.0.0.1:0"))
        .community(b"public")
        .authoritative_engine(AuthoritativeEngine::install(ENGINE, |_| {
            Ok::<(), std::convert::Infallible>(())
        })?)
        .usm_user(UsmUserEntry::localized(
            "nms-otdr",
            user.provision_localized_keys(ENGINE)?,
        ))
        .read_handler(oid!(1, 3, 6, 1), Arc::new(router.mib.clone()))
        .set_handler(Arc::new(router.clone()))
        .allow_all_access()
        .spawn()
        .await?;
    let listening = running.agent();
    let address = listening.bound_addresses().first();
    let udp = address.ok_or("tanpa alamat")?.local_addr.port();
    drop(listening);
    let agent = tokio::spawn(async move {
        let _ = running.join().await;
    });
    let id = device(&poller, "CRS", udp).await?;
    let far = device(&poller, "SW-02", 9).await?;
    let (auth, privacy) = keys.seal(&poller.cipher, id)?;
    sqlx::query("INSERT INTO otdr_devices VALUES ($1, $2, $3)")
        .bind(id)
        .bind(auth)
        .bind(privacy)
        .execute(db)
        .await?;
    sqlx::raw_sql(
        "INSERT INTO interfaces (device_id, if_index, if_name, admin_status, oper_status,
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
    sqlx::query("INSERT INTO otdr_ports VALUES ($1)")
        .bind(port)
        .execute(db)
        .await?;
    Ok(Setup {
        poller,
        router,
        port,
        link,
        agent,
    })
}

impl Setup {
    fn db(&self) -> &PgPool {
        &self.poller.db
    }

    async fn command(&self, command: &str) -> AnyResult<Uuid> {
        let id = sqlx::query_scalar(
            "INSERT INTO otdr_cuts (interface_id, command) VALUES ($1, $2)
             ON CONFLICT (interface_id) WHERE ended_at IS NULL
                DO UPDATE SET command = $2, commanded_at = now(), claimed = false
             RETURNING id",
        )
        .bind(self.port)
        .bind(command)
        .fetch_one(self.db())
        .await?;
        otdr::execute(&self.poller, id).await?;
        Ok(id)
    }

    /// (masih mati, galat)
    async fn cut(&self, id: Uuid) -> AnyResult<(bool, Option<String>)> {
        Ok(sqlx::query_as(
            "SELECT off_at IS NOT NULL AND ended_at IS NULL, error FROM otdr_cuts WHERE id = $1",
        )
        .bind(id)
        .fetch_one(self.db())
        .await?)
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
    // Sebelum perintahnya ditempel di MikroTik.
    let id = s.command("off").await?;
    let (off, error) = s.cut(id).await?;
    assert!(!off && error.is_some_and(|e| e.contains("belum terpasang")));
    assert!(s.muted().await? < 3.0, "maintenance tidak boleh tertinggal");
    assert!(s.messages().await?.is_empty());

    s.router.install(1, "nms-otdr-off-1");
    s.router.install(2, "nms-otdr-on-1");
    let id = s.command("off").await?;
    assert_eq!(s.cut(id).await?, (true, None));
    assert!((61.0..64.0).contains(&s.muted().await?));
    let text = s.messages().await?;
    assert_eq!(text.len(), 1);
    assert!(
        text[0].starts_with("[OTDR] CRS - Gi0/1 dimatikan\n"),
        "{}",
        text[0]
    );
    assert!(text[0].contains("Notifikasi jalur A -> B ditahan"));
    // Masih mati: pemeriksaan berkala tidak menganggapnya kembali.
    otdr::sweep(&s.poller).await?;
    assert!(s.cut(id).await?.0);

    let id = s.command("on").await?;
    assert_eq!(s.cut(id).await?, (false, None));
    assert!(s.muted().await? < 3.0);
    let text = s.messages().await?;
    assert_eq!(text.len(), 2);
    assert!(text[1].starts_with("[OTDR SELESAI] CRS - Gi0/1 dinyalakan lagi\n"));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_router_or_the_sweep_brings_it_back(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.router.install(1, "nms-otdr-off-1");
    s.router.install(2, "nms-otdr-on-1");
    // MikroTik menyalakannya sendiri, lalu polling membacanya.
    let id = s.command("off").await?;
    s.router.mib.set(&[2, 2, 1, 7, 1], Value::Integer(1));
    sqlx::query("UPDATE interfaces SET admin_status = 1, status_read_at = now() WHERE id = $1")
        .bind(s.port)
        .execute(&db)
        .await?;
    otdr::sweep(&s.poller).await?;
    assert!(!s.cut(id).await?.0);

    // MikroTik tidak melakukannya dan tidak bisa: dicoba dari NMS, lalu dikabarkan sekali.
    let id = s.command("off").await?;
    sqlx::query(
        "UPDATE otdr_cuts SET off_at = now() - interval '66 minutes',
                              ends_at = now() - interval '6 minutes' WHERE id = $1",
    )
    .bind(id)
    .execute(&db)
    .await?;
    s.router.stuck.store(true, Ordering::Relaxed);
    otdr::sweep(&s.poller).await?;
    otdr::sweep(&s.poller).await?;
    assert!(s.cut(id).await?.0);
    let warned = |text: &[String]| text.iter().filter(|t| t.contains("BELUM menyala")).count();
    assert_eq!(warned(&s.messages().await?), 1);
    s.router.stuck.store(false, Ordering::Relaxed);
    otdr::sweep(&s.poller).await?;
    assert!(!s.cut(id).await?.0);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn unsafe_commands_are_refused(db: PgPool) -> TestResult {
    let s = setup(&db).await?;
    s.router.install(1, "nms-otdr-off-1");
    s.router.install(2, "nms-otdr-on-1");
    let refused = async |reason: &str| -> TestResult {
        let id = s.command("off").await?;
        let (off, error) = s.cut(id).await?;
        assert!(!off);
        let error = error.ok_or("tanpa alasan")?;
        assert!(error.contains(reason), "{error}");
        Ok(())
    };
    s.router.mib.set(&[2, 2, 1, 7, 1], Value::Integer(2));
    refused("sudah dimatikan").await?;
    s.router.mib.set(&[2, 2, 1, 7, 1], Value::Integer(1));
    let name = |name: &str| Value::OctetString(name.to_owned().into());
    s.router.mib.set(&[31, 1, 1, 1, 1, 1], name("sfp9"));
    refused("nama port").await?;
    s.router.mib.set(&[31, 1, 1, 1, 1, 1], name("Gi0/1"));
    sqlx::query("UPDATE vpn_peers SET allowed_subnets = '{}'")
        .execute(&db)
        .await?;
    refused("VPN").await?;
    sqlx::query("UPDATE vpn_peers SET allowed_subnets = '{127.0.0.0/29}'")
        .execute(&db)
        .await?;
    sqlx::query("DELETE FROM otdr_ports").execute(&db).await?;
    refused("tidak diizinkan").await?;
    sqlx::query("INSERT INTO otdr_ports VALUES ($1)")
        .bind(s.port)
        .execute(&db)
        .await?;

    // Perintah basi tidak pernah dijalankan.
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO otdr_cuts (interface_id, command, commanded_at)
         VALUES ($1, 'off', now() - interval '20 seconds') RETURNING id",
    )
    .bind(s.port)
    .fetch_one(&db)
    .await?;
    otdr::execute(&s.poller, id).await?;
    otdr::sweep(&s.poller).await?;
    let (off, error) = s.cut(id).await?;
    assert!(!off && error.is_some());
    assert!(s.messages().await?.is_empty());
    Ok(())
}
