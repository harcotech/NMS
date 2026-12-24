use tracing_subscriber::EnvFilter;

use crate::AppError;

/// Level dari `RUST_LOG` (default `info`); bentuk dari `LOG_FORMAT`: `pretty` atau `json`.
pub fn init() -> Result<(), AppError> {
    let invalid = |name, reason: String| AppError::Config { name, reason };
    let filter = match std::env::var("RUST_LOG") {
        Ok(raw) if !raw.trim().is_empty() => {
            EnvFilter::try_new(raw).map_err(|e| invalid("RUST_LOG", e.to_string()))?
        }
        _ => EnvFilter::new("info"),
    };
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let result = match std::env::var("LOG_FORMAT").as_deref() {
        Ok("json") => builder.json().try_init(),
        Ok("pretty" | "") | Err(_) => builder.try_init(),
        Ok(_) => return Err(invalid("LOG_FORMAT", "harus pretty atau json".into())),
    };
    result.map_err(|e| invalid("logging", e.to_string()))
}
