//! Bentuk error tunggal untuk seluruh API:
//! `{"error": {"code": "...", "message": "...", "fields": {...}}}`.

use std::collections::BTreeMap;

use axum::Json;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use nms_shared::AppError;
use serde::Serialize;

pub type ApiResult<T> = Result<T, ApiError>;
pub type Fields = BTreeMap<String, String>;

#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    Validation(Fields),
    Unauthorized,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    Conflict(&'static str),
    /// Detik sampai boleh mencoba lagi.
    RateLimited(u64),
    /// Detailnya hanya masuk log, tidak pernah ke klien.
    Internal(String),
}

#[derive(Serialize)]
struct Body {
    error: Detail,
}

#[derive(Serialize)]
struct Detail {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fields: Option<Fields>,
}

impl ApiError {
    pub fn field(name: &str, message: &str) -> Self {
        Self::Validation(Fields::from([(name.into(), message.into())]))
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self::Internal(error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        use StatusCode as S;
        let retry_after = match self {
            Self::RateLimited(seconds) => Some(seconds),
            _ => None,
        };
        let (status, code, message, fields) = match self {
            Self::BadRequest(message) => (S::BAD_REQUEST, "bad_request", message, None),
            Self::Validation(fields) => (
                S::UNPROCESSABLE_ENTITY,
                "validation",
                "data tidak valid".into(),
                Some(fields),
            ),
            Self::Unauthorized => (
                S::UNAUTHORIZED,
                "unauthorized",
                "login diperlukan atau kredensial salah".into(),
                None,
            ),
            Self::Forbidden => (S::FORBIDDEN, "forbidden", "akses ditolak".into(), None),
            Self::NotFound => (S::NOT_FOUND, "not_found", "tidak ditemukan".into(), None),
            Self::MethodNotAllowed => (
                S::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "metode tidak didukung".into(),
                None,
            ),
            Self::Conflict(message) => (S::CONFLICT, "conflict", message.into(), None),
            Self::RateLimited(seconds) => (
                S::TOO_MANY_REQUESTS,
                "rate_limited",
                format!("terlalu banyak percobaan; coba lagi dalam {seconds} detik"),
                None,
            ),
            Self::Internal(error) => {
                tracing::error!(%error, "kesalahan internal");
                (
                    S::INTERNAL_SERVER_ERROR,
                    "internal",
                    "kesalahan internal".into(),
                    None,
                )
            }
        };
        let error = Detail {
            code,
            message,
            fields,
        };
        let mut response = (status, Json(Body { error })).into_response();
        if let Some(seconds) = retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

impl From<AppError> for ApiError {
    fn from(error: AppError) -> Self {
        Self::internal(error)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        // Karakter NUL sah di JSON tetapi ditolak PostgreSQL.
        if error
            .as_database_error()
            .and_then(|e| e.code())
            .is_some_and(|code| code == "22021")
        {
            return Self::BadRequest("teks memuat karakter yang tidak didukung".into());
        }
        let constraint = error.as_database_error().and_then(|e| e.constraint());
        match constraint {
            Some("users_username_key") => Self::Conflict("username sudah dipakai"),
            Some("users_email_key") => Self::Conflict("email sudah dipakai"),
            Some("devices_target_key") => {
                Self::Conflict("perangkat dengan alamat dan port ini sudah ada")
            }
            Some("pops_name_key") => Self::Conflict("nama POP sudah dipakai"),
            Some("pops_code_key") => Self::Conflict("kode POP sudah dipakai"),
            Some("ip_networks_no_overlap") => {
                Self::Conflict("jaringan ini bertumpang tindih dengan yang sudah ada")
            }
            Some("ip_addresses_address_key") => Self::Conflict("alamat ini sudah dicatat"),
            Some("ip_addresses_network_id_fkey") => {
                Self::Conflict("jaringan masih berisi catatan; hapus dulu catatannya")
            }
            Some("ip_addresses_pop_id_fkey") => Self::field("pop_id", "POP tidak ditemukan"),
            Some("services_name_key") => Self::Conflict("nama layanan sudah dipakai"),
            Some("services_netwatch_key") => Self::Conflict("Netwatch ini sudah dipantau"),
            Some("notification_channels_name_key") => Self::Conflict("nama kanal sudah dipakai"),
            Some("vpn_peers_name_key") => Self::Conflict("nama site sudah dipakai"),
            Some("vpn_peers_public_key_key") => {
                Self::Conflict("public key ini sudah dipakai site lain")
            }
            Some("devices_pop_id_fkey") => Self::field("pop_id", "POP tidak ditemukan"),
            Some(
                "network_links_a_interface_id_key"
                | "network_links_b_interface_id_key"
                | "network_links_one_link_per_port",
            ) => Self::Conflict("port sudah dipakai jalur lain"),
            _ => Self::internal(error),
        }
    }
}
