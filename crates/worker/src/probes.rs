//! Uji SNMP yang diminta lewat API untuk perangkat di balik VPN.

use std::time::Duration;

use nms_shared::AppError;
use nms_shared::crypto::SecretCipher;
use nms_shared::snmp::probe::{self, CHANNEL};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use tokio::task::JoinSet;
use tokio::time::sleep;
use uuid::Uuid;

const MAX_PARALLEL: usize = 10;

/// Berjalan sampai dibatalkan.
pub async fn run(db: PgPool, cipher: SecretCipher) {
    loop {
        if let Err(error) = listen(&db, &cipher).await {
            tracing::warn!(%error, "LISTEN uji SNMP terputus; mencoba lagi");
        }
        sleep(Duration::from_secs(2)).await;
    }
}

async fn listen(db: &PgPool, cipher: &SecretCipher) -> Result<(), AppError> {
    let mut listener = PgListener::connect_with(db).await?;
    listener.listen(CHANNEL).await?;
    let mut running = JoinSet::new();
    while let Some(notification) = listener.try_recv().await? {
        let Ok(id) = notification.payload().parse::<Uuid>() else {
            tracing::warn!("permintaan uji SNMP tidak dikenal diabaikan");
            continue;
        };
        while running.len() >= MAX_PARALLEL {
            running.join_next().await;
        }
        let (db, cipher) = (db.clone(), cipher.clone());
        running.spawn(async move {
            if let Err(error) = probe::answer(&db, &cipher, id).await {
                tracing::error!(%error, "uji SNMP gagal dijalankan");
            }
        });
    }
    Ok(())
}
