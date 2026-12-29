//! Peringatan tentang server NMS sendiri, sampai ke antrean pesan.

use nms_shared::timezone::AppTimezone;
use nms_worker::host::{Disk, check};
use sqlx::PgPool;

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

const GIB: u64 = 1 << 30;

fn disk(free: u64) -> Option<Disk> {
    Some(Disk {
        total: 40 * GIB,
        free: free * GIB,
    })
}

async fn channel(db: &PgPool) -> TestResult {
    sqlx::raw_sql(
        "INSERT INTO notification_channels (name, provider, target) VALUES ('grup', 'telegram', '1')",
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn messages(db: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT split_part(payload_json->>'text', E'\n', 1) FROM notification_outbox ORDER BY id",
    )
    .fetch_all(db)
    .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_nearly_full_disk_is_announced_once(db: PgPool) -> TestResult {
    let zone = AppTimezone::parse("Asia/Jakarta")?;
    channel(&db).await?;
    check(&db, &zone, disk(23)).await?;
    // Mulai penuh: cukup di dashboard.
    check(&db, &zone, disk(9)).await?;
    assert!(messages(&db).await?.is_empty());
    check(&db, &zone, disk(5)).await?;
    check(&db, &zone, disk(5)).await?;
    // Tidak terbaca berarti tidak diketahui, bukan pulih.
    check(&db, &zone, None).await?;
    assert_eq!(messages(&db).await?, ["[DISK] Server NMS hampir penuh"]);
    let text: String = sqlx::query_scalar("SELECT payload_json->>'text' FROM notification_outbox")
        .fetch_one(&db)
        .await?;
    assert!(text.contains("\nSisa: 5,0 GB dari 40,0 GB\n"), "{text}");
    let status: String =
        sqlx::query_scalar("SELECT status FROM system_heartbeats WHERE component = 'disk'")
            .fetch_one(&db)
            .await?;
    assert_eq!(status, "down");
    check(&db, &zone, disk(12)).await?;
    assert_eq!(messages(&db).await?.len(), 2);

    // Diselesaikan pengguna padahal masih penuh: tidak langsung dikirim lagi.
    check(&db, &zone, disk(5)).await?;
    sqlx::raw_sql(
        "UPDATE alerts SET status = 'resolved', resolved_at = now(), acknowledged_at = now()
         WHERE status = 'open'",
    )
    .execute(&db)
    .await?;
    check(&db, &zone, disk(5)).await?;
    assert_eq!(messages(&db).await?.len(), 3);
    sqlx::raw_sql("UPDATE alerts SET resolved_at = now() - interval '7 hours'")
        .execute(&db)
        .await?;
    check(&db, &zone, disk(5)).await?;
    assert_eq!(messages(&db).await?.len(), 4);
    Ok(())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_or_missing_backup_is_announced(db: PgPool) -> TestResult {
    let zone = AppTimezone::parse("Asia/Jakarta")?;
    channel(&db).await?;
    // Tanpa backup harian, tidak ada yang diperingatkan.
    check(&db, &zone, None).await?;
    assert!(messages(&db).await?.is_empty());
    for (state, expected) in [
        ("'ok', now() - interval '25 hours'", None),
        (
            "'ok', now() - interval '27 hours'",
            Some("[BACKUP] Backup database NMS tidak berjalan sejak kemarin"),
        ),
        (
            "'ok', now()",
            Some("[SELESAI] Backup database NMS berhasil lagi"),
        ),
        (
            "'down', 'epoch'",
            Some("[BACKUP] Backup database NMS gagal"),
        ),
    ] {
        sqlx::query("DELETE FROM system_heartbeats")
            .execute(&db)
            .await?;
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "INSERT INTO system_heartbeats (component, status, last_heartbeat_at)
             VALUES ('backup', {state})"
        )))
        .execute(&db)
        .await?;
        let before = messages(&db).await?.len();
        check(&db, &zone, None).await?;
        let after = messages(&db).await?;
        assert_eq!(
            after.len() - before,
            usize::from(expected.is_some()),
            "{state}"
        );
        if let Some(expected) = expected {
            assert_eq!(after.last().map(String::as_str), Some(expected));
        }
    }
    let text: String = sqlx::query_scalar(
        "SELECT payload_json->>'text' FROM notification_outbox ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&db)
    .await?;
    assert!(text.ends_with("Terakhir berhasil: belum pernah"), "{text}");
    Ok(())
}
