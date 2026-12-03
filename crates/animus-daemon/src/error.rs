use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use thiserror::Error;

/// Errors surfaced across `animus-daemon` subsystems (HTTP API, MCP, A2A, crypto, relay).
#[derive(Debug, Error)]
pub enum DaemonError {
    #[error("not found: {0}")]
    NotFound(String),

    #[error("bad request: {0}")]
    BadRequest(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("gone: {0}")]
    Gone(String),

    #[error("security policy violation: {0}")]
    SecurityViolation(String),

    #[error("cryptographic error: {0}")]
    Crypto(String),

    #[error("protocol error: {0}")]
    Protocol(#[from] animus_protocol::ProtocolError),

    #[error("ACP error: {0}")]
    Acp(#[from] animus_acp::AcpError),

    #[error("core error: {0}")]
    Core(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("internal error: {0}")]
    Internal(String),
}

impl From<animus_core::CoreError> for DaemonError {
    fn from(err: animus_core::CoreError) -> Self {
        match err {
            animus_core::CoreError::Protocol(p) => Self::Protocol(p),
            animus_core::CoreError::Io(e) => Self::Io(e),
            animus_core::CoreError::Json(e) => Self::Json(e),
            animus_core::CoreError::PermissionViolation { .. }
            | animus_core::CoreError::ProfileInRepo { .. }
            | animus_core::CoreError::UntrustedDirectory { .. }
            | animus_core::CoreError::SecretRouteDenied { .. } => {
                Self::SecurityViolation(err.to_string())
            }
            animus_core::CoreError::RollbackUnavailable(msg) => Self::Conflict(msg),
            animus_core::CoreError::ProposalNotFound(id) => Self::NotFound(id),
            animus_core::CoreError::ProposalBlocked { .. } => Self::Conflict(err.to_string()),
            other => Self::Core(other.to_string()),
        }
    }
}

impl IntoResponse for DaemonError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request"),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Self::Forbidden(_) | Self::SecurityViolation(_) => (StatusCode::FORBIDDEN, "forbidden"),
            Self::Gone(_) => (StatusCode::GONE, "gone"),
            Self::Crypto(_) => (StatusCode::BAD_REQUEST, "crypto_error"),
            Self::Protocol(_) => (StatusCode::BAD_REQUEST, "protocol_error"),
            Self::Acp(_) => (StatusCode::BAD_GATEWAY, "acp_error"),
            Self::Core(_) | Self::Io(_) | Self::Json(_) | Self::Internal(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
            }
        };

        let body = serde_json::json!({
            "error": {
                "code": code,
                "message": self.to_string(),
            }
        });
        (status, Json(body)).into_response()
    }
}
