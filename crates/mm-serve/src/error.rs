//! Server errors and their HTTP mapping.
//!
//! Every error renders as `{error, code}`: `error` is the human message,
//! `code` is the stable machine string (`bad_request`, `not_found`,
//! `unauthorized`, `forbidden`, `busy`, `internal`). `busy` (409) always
//! carries `Retry-After: 1` — the caller quiesces and retries.

use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// A request failure.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// The request was malformed.
    #[error("{0}")]
    BadRequest(String),
    /// The requested session does not exist.
    #[error("{0}")]
    NotFound(String),
    /// Missing or wrong bearer token on a management route.
    #[error("{0}")]
    Unauthorized(String),
    /// The operator API is disabled or the caller refused a confirm gate.
    #[error("{0}")]
    Forbidden(String),
    /// A module is busy: quiesce (stop calling it) and retry.
    #[error("{0}")]
    Busy(String),
    /// The server could not fulfill a valid request.
    #[error("{0}")]
    Internal(String),
}

impl AppError {
    fn code(&self) -> &'static str {
        match self {
            AppError::BadRequest(_) => "bad_request",
            AppError::NotFound(_) => "not_found",
            AppError::Unauthorized(_) => "unauthorized",
            AppError::Forbidden(_) => "forbidden",
            AppError::Busy(_) => "busy",
            AppError::Internal(_) => "internal",
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match self {
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            AppError::Forbidden(_) => StatusCode::FORBIDDEN,
            AppError::Busy(_) => StatusCode::CONFLICT,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let code = self.code();
        let error = self.to_string();
        let mut response = (status, Json(json!({ "error": error, "code": code }))).into_response();
        if matches!(status, StatusCode::CONFLICT) {
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                HeaderValue::from_static("1"),
            );
        }
        response
    }
}

impl From<mm_substrate::ManagerError> for AppError {
    fn from(error: mm_substrate::ManagerError) -> Self {
        use mm_substrate::ManagerError as M;
        match error {
            M::NotFound(detail) => AppError::NotFound(detail),
            M::BadId(_) | M::BadManifest(_, _) | M::Conflict(_, _) | M::AlreadyLoaded(_) => {
                AppError::BadRequest(error.to_string())
            }
            M::LoadFailed(_, _) | M::InitFailed(_, _) => AppError::Internal(error.to_string()),
            M::Busy(detail) => AppError::Busy(detail),
            M::Denied(detail) => AppError::Forbidden(detail),
            M::RebuildFailed(_, _) => AppError::Internal(error.to_string()),
            M::Io(detail) => AppError::Internal(format!("io error: {detail}")),
        }
    }
}

impl From<mm_agentstream::StoreError> for AppError {
    fn from(error: mm_agentstream::StoreError) -> Self {
        AppError::Internal(format!("event store: {error}"))
    }
}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        AppError::Internal(format!("io: {error}"))
    }
}

impl From<mm_core::MmError> for AppError {
    fn from(error: mm_core::MmError) -> Self {
        AppError::Internal(error.to_string())
    }
}

impl From<mm_llm::LlmError> for AppError {
    fn from(error: mm_llm::LlmError) -> Self {
        AppError::Internal(error.to_string())
    }
}
