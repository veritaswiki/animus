use axum::http::{header, HeaderValue, StatusCode};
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

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),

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
            animus_core::CoreError::NoemaLineage(msg)
            | animus_core::CoreError::NoemaCipherRejected(msg) => Self::Forbidden(msg),
            animus_core::CoreError::NoemaCrypto(msg) => Self::Crypto(msg),
            other => Self::Core(other.to_string()),
        }
    }
}

impl IntoResponse for DaemonError {
    fn into_response(self) -> Response {
        let (status, code, title) = match &self {
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", "Not Found"),
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request", "Bad Request"),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict", "Conflict"),
            Self::Forbidden(_) | Self::SecurityViolation(_) => {
                (StatusCode::FORBIDDEN, "forbidden", "Forbidden")
            }
            Self::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized"),
            Self::ServiceUnavailable(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "service_unavailable",
                "Service Unavailable",
            ),
            Self::Gone(_) => (StatusCode::GONE, "gone", "Gone"),
            Self::Crypto(_) => (
                StatusCode::BAD_REQUEST,
                "crypto_error",
                "Cryptographic Error",
            ),
            Self::Protocol(_) => (StatusCode::BAD_REQUEST, "protocol_error", "Protocol Error"),
            Self::Acp(
                animus_acp::AcpError::ForbiddenAgentFlag(_)
                | animus_acp::AcpError::InvalidConfig(_),
            ) => (StatusCode::BAD_REQUEST, "bad_request", "Bad Request"),
            Self::Acp(_) => (StatusCode::BAD_GATEWAY, "acp_error", "ACP Runtime Error"),
            Self::Core(_) | Self::Io(_) | Self::Json(_) | Self::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Internal Server Error",
            ),
        };

        let detail = if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error_code = code, error = %self, "daemon internal error");
            "internal server error".to_string()
        } else {
            self.to_string()
        };
        // RFC 9457 Problem Details while preserving legacy `error.{code,message}` for full compat.
        let body = serde_json::json!({
            "type": format!("https://animus.wiki/problems/{code}"),
            "title": title,
            "status": status.as_u16(),
            "detail": detail,
            "error": {
                "code": code,
                "message": detail,
            }
        });
        let mut resp = (status, Json(body)).into_response();
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        resp
    }
}
