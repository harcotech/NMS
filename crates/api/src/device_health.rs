//! CPU, RAM, dan suhu perangkat, beserta batas alert-nya.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::{Validate, ValidationError};

use crate::AppState;
use crate::auth::Operator;
use crate::devices::{self, Device};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiPath, nullable};

/// Dari view `device_health`. Nilai `null`: tidak dilaporkan atau sudah lama. Batas `null`: tidak diperiksa.
#[derive(Serialize, sqlx::FromRow)]
pub struct Health {
    /// Pernah melaporkan CPU atau RAM; riwayatnya mungkin ada walau nilainya sekarang `null`.
    reports_load: bool,
    reports_temperature: bool,
    cpu_percent: Option<f32>,
    memory_percent: Option<f32>,
    /// Sensor terpanas di luar modul SFP.
    temperature_c: Option<f32>,
    cpu_limit: Option<f64>,
    memory_limit: Option<f64>,
    temperature_limit: Option<f64>,
}

/// Field yang tidak dikirim tidak berubah; `null` mematikan pemeriksaannya di perangkat ini.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default, deserialize_with = "nullable")]
    #[validate(custom(function = check_percent))]
    cpu_limit: Option<Option<f64>>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(custom(function = check_percent))]
    memory_limit: Option<Option<f64>>,
    #[serde(default, deserialize_with = "nullable")]
    #[validate(custom(function = check_celsius))]
    temperature_limit: Option<Option<f64>>,
}

fn check_percent(value: f64) -> Result<(), ValidationError> {
    if (1.0..=100.0).contains(&value) {
        return Ok(());
    }
    Err(ValidationError::new("percent").with_message("harus 1 sampai 100%".into()))
}

fn check_celsius(value: f64) -> Result<(), ValidationError> {
    if (20.0..=125.0).contains(&value) {
        return Ok(());
    }
    Err(ValidationError::new("celsius").with_message("harus 20 sampai 125 °C".into()))
}

/// Alert dengan batas baru dihitung di polling berikutnya.
pub async fn set_limits(
    Operator(actor): Operator,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<Limits>,
) -> ApiResult<Json<Device>> {
    let mut tx = state.db.begin().await?;
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM devices WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    exists.ok_or(ApiError::NotFound)?;
    for (rule, limit) in [
        ("high_cpu", input.cpu_limit),
        ("high_memory", input.memory_limit),
        ("high_temperature", input.temperature_limit),
    ] {
        let Some(limit) = limit else { continue };
        // Tingkatnya mengikuti aturan umum; hanya batasnya yang khusus untuk perangkat ini.
        sqlx::query(
            "INSERT INTO alert_rules (device_id, rule_type, severity, threshold, enabled)
             VALUES ($1, $2, coalesce((SELECT severity FROM alert_rules
                                       WHERE device_id IS NULL AND rule_type = $2), 'critical'),
                     $3, $3 IS NOT NULL)
             ON CONFLICT (device_id, rule_type)
             DO UPDATE SET threshold = excluded.threshold, enabled = excluded.enabled",
        )
        .bind(id)
        .bind(rule)
        .bind(limit)
        .execute(&mut *tx)
        .await?;
        tracing::info!(actor = %actor.id, device = %id, rule, ?limit, "batas perangkat diubah");
    }
    let device = devices::find(&mut *tx, id).await?;
    tx.commit().await?;
    Ok(Json(device))
}
