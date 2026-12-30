//! Pemeriksaan layanan terhadap server tiruan dan database sungguhan.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use axum::response::Redirect;
use axum::routing::get;
use nms_shared::services::is_allowed_address;
use nms_shared::timezone::AppTimezone;
use nms_worker::checks::{Checker, Probe, Verdict};
use nms_worker::services::{load, record, release_paused, run};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::net::TcpListener;
use tokio::time::sleep;

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;
type TestResult = AnyResult<()>;

const LIMIT: Duration = Duration::from_secs(2);

/// Website tiruan. `false` membuat `/` menjawab 502.
async fn site() -> AnyResult<(String, u16, Arc<AtomicBool>)> {
    let healthy = Arc::new(AtomicBool::new(true));
    let state = Arc::clone(&healthy);
    let app = Router::new()
        .route(
            "/",
            get(async move || {
                if state.load(Ordering::SeqCst) {
                    (StatusCode::OK, "Selamat datang")
                } else {
                    (StatusCode::BAD_GATEWAY, "rusak")
                }
            }),
        )
        .route("/pindah", get(async || Redirect::permanent("/")))
        .route(
            "/besar",
            // Tepat 1 MB sampai "BATAS"; sisanya tidak ikut dibaca.
            get(async || "a".repeat(1024 * 1024 - 5) + "BATAS" + "UJUNG"),
        )
        .route("/putar", get(async || Redirect::temporary("/putar")))
        .route(
            "/lambat",
            get(async || sleep(Duration::from_secs(30)).await),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok((format!("http://127.0.0.1:{port}"), port, healthy))
}

fn http(url: String) -> Probe {
    Probe::Http {
        url,
        keyword: None,
        expected: None,
        ignore_tls: false,
    }
}

fn down(reason: &str) -> Verdict {
    Verdict::Down(reason.into())
}

#[tokio::test]
async fn websites_are_judged_by_status_and_content() -> TestResult {
    let (base, _, healthy) = site().await?;
    let checker = Checker::new(|_| true)?;
    let limited = |keyword: Option<&str>, expected, path: &str| Probe::Http {
        url: format!("{base}{path}"),
        keyword: keyword.map(Into::into),
        expected,
        ignore_tls: false,
    };
    for probe in [
        http(base.clone()),
        http(format!("{base}/pindah")),
        limited(Some("datang"), Some(200), "/"),
        limited(Some("BATAS"), None, "/besar"),
        limited(None, Some(308), "/pindah"),
        limited(None, Some(404), "/tidak-ada"),
    ] {
        let verdict = checker.check(&probe, LIMIT).await;
        assert!(
            matches!(verdict, Verdict::Up { latency_ms, .. } if latency_ms > 0.0),
            "{probe:?}: {verdict:?}"
        );
    }
    for (probe, reason) in [
        (http(format!("{base}/tidak-ada")), "HTTP 404"),
        (
            limited(None, Some(301), "/pindah"),
            "HTTP 308, seharusnya 301",
        ),
        (
            limited(Some("Masuk"), None, "/"),
            "teks yang dicari tidak ada di halaman",
        ),
        (
            limited(Some("UJUNG"), None, "/besar"),
            "teks yang dicari tidak ada di halaman",
        ),
        (http(format!("{base}/putar")), "terlalu banyak pengalihan"),
        (
            http(format!("{base}/lambat")),
            "tidak ada jawaban dalam 2 detik",
        ),
    ] {
        assert_eq!(checker.check(&probe, LIMIT).await, down(reason));
    }
    healthy.store(false, Ordering::SeqCst);
    assert_eq!(checker.check(&http(base), LIMIT).await, down("HTTP 502"));
    Ok(())
}

#[tokio::test]
async fn ports_and_forbidden_targets() -> TestResult {
    let (base, port, _) = site().await?;
    let open = Checker::new(|_| true)?;
    let tcp = |host: &str, port| Probe::Tcp {
        host: host.into(),
        port,
    };
    let verdict = open.check(&tcp("127.0.0.1", port), LIMIT).await;
    assert!(matches!(verdict, Verdict::Up { .. }), "{verdict:?}");
    // Port ini baru saja dilepas, jadi tidak ada yang mendengarkan.
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        listener.local_addr()?.port()
    };
    let limit = Duration::from_secs(10);
    assert_eq!(
        open.check(&tcp("127.0.0.1", closed), limit).await,
        down("koneksi ditolak")
    );
    assert_eq!(
        open.check(&http(format!("http://127.0.0.1:{closed}")), limit)
            .await,
        down("koneksi ditolak")
    );
    assert_eq!(
        open.check(&tcp("tidak-ada.invalid", 80), limit).await,
        down("nama host tidak ditemukan")
    );
    assert_eq!(
        open.check(&http("http://tidak-ada.invalid".into()), limit)
            .await,
        down("nama host tidak ditemukan")
    );

    // Seperti di produksi: alamat NMS sendiri tidak bisa dicapai, juga lewat nama host.
    let guarded = Checker::new(is_allowed_address)?;
    let by_name = format!("http://localhost:{port}");
    for probe in [
        http(base),
        http(by_name),
        tcp("localhost", port),
        Probe::Ping {
            host: "127.0.0.1".into(),
        },
    ] {
        assert_eq!(
            guarded.check(&probe, limit).await,
            down("alamat tujuan tidak boleh diperiksa"),
            "{probe:?}"
        );
    }
    Ok(())
}

fn zone() -> AnyResult<AppTimezone> {
    Ok(AppTimezone::parse("Asia/Jakarta")?)
}

fn up(cert_days: Option<i64>, now: OffsetDateTime) -> Verdict {
    Verdict::Up {
        latency_ms: 12.0,
        cert_expires_at: cert_days
            .map(|days| now + time::Duration::days(days) + time::Duration::HOUR),
    }
}

async fn seed(db: &PgPool, url: &str) -> TestResult {
    sqlx::query(
        "INSERT INTO services (name, kind, target, interval_sec, timeout_sec)
         VALUES ('Web Harga', 'http', $1, 20, 2)",
    )
    .bind(url)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO notification_channels (name, provider, target, min_severity)
         VALUES ('Grup', 'telegram', '-1', 'critical')",
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn texts(db: &PgPool) -> AnyResult<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT payload_json ->> 'text' FROM notification_outbox ORDER BY id")
            .fetch_all(db)
            .await?,
    )
}

async fn state(db: &PgPool) -> AnyResult<(String, i64, i64)> {
    Ok(sqlx::query_as(
        "SELECT s.status, (SELECT count(*) FROM alerts WHERE status <> 'resolved'),
                (SELECT count(*) FROM service_checks)
         FROM services s",
    )
    .fetch_one(db)
    .await?)
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_outage_is_announced_once_and_then_its_recovery(db: PgPool) -> TestResult {
    let zone = zone()?;
    seed(&db, "http://contoh.id").await?;
    let target = load(&db).await?.remove(0);
    let start = OffsetDateTime::now_utc() - time::Duration::HOUR;
    let at = |seconds| start + time::Duration::seconds(seconds);
    record(&db, &zone, &target, at(0), up(None, start)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 0, 1));
    assert!(texts(&db).await?.is_empty());

    for (seconds, reason) in [(60, "HTTP 502"), (120, "HTTP 503")] {
        record(&db, &zone, &target, at(seconds), down(reason)).await?;
    }
    assert_eq!(state(&db).await?, ("down".into(), 1, 3));
    // Alert yang diselesaikan pengguna tidak muncul lagi, dan kabar pulihnya tetap dikirim.
    sqlx::query("UPDATE alerts SET status = 'resolved', resolved_at = now()")
        .execute(&db)
        .await?;
    record(&db, &zone, &target, at(180), down("HTTP 502")).await?;
    assert_eq!(state(&db).await?, ("down".into(), 0, 4));
    record(&db, &zone, &target, at(386), up(None, start)).await?;
    record(&db, &zone, &target, at(446), up(None, start)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 0, 6));
    assert_eq!(
        texts(&db).await?,
        [
            format!(
                "[DOWN] Web Harga\nWaktu: {}\nSebab: HTTP 502",
                zone.date_time(at(60))?
            ),
            format!(
                "[UP] Web Harga\nWaktu: {}\nDurasi Down: 5m 26d",
                zone.date_time(at(386))?
            ),
        ]
    );
    let (checks, failures): (i64, i64) =
        sqlx::query_as("SELECT sum(checks), sum(failures) FROM service_hours")
            .fetch_one(&db)
            .await?;
    assert_eq!((checks, failures), (6, 3));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn pausing_or_changing_a_service_drops_its_old_state(db: PgPool) -> TestResult {
    let zone = zone()?;
    seed(&db, "http://contoh.id").await?;
    let target = load(&db).await?.remove(0);
    let now = OffsetDateTime::now_utc();
    let broken = Verdict::Broken("NMS tidak bisa mengirim ping".into());
    record(&db, &zone, &target, now, broken).await?;
    assert_eq!(state(&db).await?, ("unknown".into(), 0, 0));

    record(&db, &zone, &target, now, down("HTTP 502")).await?;
    release_paused(&db, &zone).await?;
    assert_eq!(state(&db).await?, ("down".into(), 1, 1));
    sqlx::query("UPDATE services SET enabled = false")
        .execute(&db)
        .await?;
    // Pemeriksaan yang sedang berjalan saat dijeda.
    record(&db, &zone, &target, now, down("HTTP 502")).await?;
    release_paused(&db, &zone).await?;
    assert_eq!(state(&db).await?, ("unknown".into(), 0, 1));
    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 2);
    assert!(
        sent[1].starts_with("[SELESAI] Web Harga\nPemantauan dijeda."),
        "{sent:?}"
    );

    // Hasil untuk alamat lama tidak berlaku bagi alamat baru.
    sqlx::query("UPDATE services SET enabled = true, target = 'http://baru.id'")
        .execute(&db)
        .await?;
    record(&db, &zone, &target, now, down("HTTP 502")).await?;
    assert_eq!(state(&db).await?, ("unknown".into(), 0, 1));
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_expiring_certificate_is_announced_per_level(db: PgPool) -> TestResult {
    let zone = zone()?;
    seed(&db, "https://contoh.id").await?;
    let target = load(&db).await?.remove(0);
    let now = OffsetDateTime::now_utc();
    let later = now + time::Duration::days(6);
    record(&db, &zone, &target, now, up(Some(30), now)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 0, 1));
    // Tingkat peringatan tampil di web, tetapi kanal ini hanya menerima yang kritis.
    record(&db, &zone, &target, now, up(Some(12), now)).await?;
    record(&db, &zone, &target, now, up(Some(12), now)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 1, 3));
    assert!(texts(&db).await?.is_empty());
    for _ in 0..2 {
        record(&db, &zone, &target, later, up(Some(12), now)).await?;
    }
    assert_eq!(state(&db).await?, ("up".into(), 1, 5));
    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("[SERTIFIKAT] Web Harga\n") && sent[0].ends_with("Sisa: 6 hari"));

    // Diselesaikan pengguna: tidak dibuka lagi, sampai sertifikatnya diganti.
    sqlx::query(
        "UPDATE alerts SET status = 'resolved', resolved_at = now(), acknowledged_at = now(),
                triggered_at = now() - interval '2 days'",
    )
    .execute(&db)
    .await?;
    record(&db, &zone, &target, later, up(Some(12), now)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 0, 6));
    record(&db, &zone, &target, now, up(Some(3), now)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 1, 7));
    record(&db, &zone, &target, now, up(Some(89), now)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 0, 8));
    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(sent[2].starts_with("[SELESAI] Sertifikat Web Harga\nBerlaku sampai: "));
    Ok(())
}

/// Alert sertifikat yang tertutup sendiri tidak boleh hilang untuk seterusnya.
#[sqlx::test(migrations = "../../migrations")]
async fn a_certificate_alert_returns_after_closing_by_itself(db: PgPool) -> TestResult {
    let zone = zone()?;
    seed(&db, "https://contoh.id").await?;
    let target = load(&db).await?.remove(0);
    let now = OffsetDateTime::now_utc();
    let old = |days| {
        sqlx::query("UPDATE alerts SET triggered_at = now() - make_interval(days => $1)").bind(days)
    };
    let enable = |on: bool| sqlx::query("UPDATE services SET enabled = $1").bind(on);
    record(&db, &zone, &target, now, up(Some(5), now)).await?;
    let message: String = sqlx::query_scalar("SELECT message FROM alerts")
        .fetch_one(&db)
        .await?;
    let end = zone.date_time(now + time::Duration::days(5) + time::Duration::HOUR)?;
    assert_eq!(message, format!("Sertifikat Web Harga berakhir {end}"));

    old(2).execute(&db).await?;
    enable(false).execute(&db).await?;
    release_paused(&db, &zone).await?;
    assert_eq!(state(&db).await?, ("unknown".into(), 0, 1));
    enable(true).execute(&db).await?;
    record(&db, &zone, &target, now, up(Some(5), now)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 1, 2));
    assert_eq!(texts(&db).await?.len(), 3);

    // Dua server di satu alamat, dengan sertifikat berbeda: tidak dikabarkan tiap pemeriksaan.
    for _ in 0..3 {
        record(&db, &zone, &target, now, up(Some(60), now)).await?;
        record(&db, &zone, &target, now, up(Some(5), now)).await?;
    }
    assert_eq!(state(&db).await?, ("up".into(), 0, 8));
    assert_eq!(texts(&db).await?.len(), 4);
    old(2).execute(&db).await?;
    record(&db, &zone, &target, now, up(Some(5), now)).await?;
    assert_eq!(state(&db).await?, ("up".into(), 1, 9));
    Ok(())
}

/// Pengguna sudah menutup alert-nya, tetapi pesan terakhir di grup masih `[DOWN]`.
#[sqlx::test(migrations = "../../migrations")]
async fn pausing_tells_the_group_even_if_the_alert_was_closed(db: PgPool) -> TestResult {
    let zone = zone()?;
    seed(&db, "http://contoh.id").await?;
    let target = load(&db).await?.remove(0);
    record(
        &db,
        &zone,
        &target,
        OffsetDateTime::now_utc(),
        down("HTTP 502"),
    )
    .await?;
    sqlx::query("UPDATE alerts SET status = 'resolved', resolved_at = now()")
        .execute(&db)
        .await?;
    sqlx::query("UPDATE services SET enabled = false")
        .execute(&db)
        .await?;
    for _ in 0..2 {
        release_paused(&db, &zone).await?;
    }
    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[1].starts_with("[SELESAI] Web Harga\nPemantauan dijeda."),
        "{sent:?}"
    );
    Ok(())
}

async fn wait_for(db: &PgPool, status: &str) -> AnyResult<Duration> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(40) {
        if state(db).await?.0 == status {
            return Ok(start.elapsed());
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err(format!("status tidak menjadi {status}").into())
}

/// Penjadwal sungguhan: layanan baru segera diperiksa, dan satu kegagalan sesaat tidak dikabarkan.
#[sqlx::test(migrations = "../../migrations")]
async fn the_schedule_confirms_an_outage_before_announcing_it(db: PgPool) -> TestResult {
    let (base, _, healthy) = site().await?;
    seed(&db, &base).await?;
    let task = tokio::spawn(run(db.clone(), zone()?, Checker::new(|_| true)?));
    assert!(wait_for(&db, "up").await? < Duration::from_secs(8));
    healthy.store(false, Ordering::SeqCst);
    // Perubahan pengaturan membuatnya langsung diperiksa lagi.
    sqlx::query("UPDATE services SET timeout_sec = 3")
        .execute(&db)
        .await?;
    let taken = wait_for(&db, "down").await?;
    assert!(taken >= Duration::from_secs(3), "{taken:?}");
    healthy.store(true, Ordering::SeqCst);
    sqlx::query("UPDATE services SET timeout_sec = 2")
        .execute(&db)
        .await?;
    wait_for(&db, "up").await?;
    task.abort();
    let sent = texts(&db).await?;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].contains("Sebab: HTTP 502") && sent[1].starts_with("[UP] Web Harga"));
    Ok(())
}
