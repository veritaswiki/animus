use animus_protocol::ProtocolError;
use thiserror::Error;

/// Errors returned by the Antigravity ACP runtime, warm pool, headless evaluator, or transcript parser.
#[derive(Debug, Error)]
pub enum AcpError {
    /// Safety guardrail rejected a forbidden `--agent` CLI flag (quota-trap defense).
    #[error("forbidden '--agent' flag detected in ACP/CLI arguments: {0}")]
    ForbiddenAgentFlag(String),

    /// Configuration or contract validation failure.
    #[error("invalid ACP configuration: {0}")]
    InvalidConfig(String),

    /// Underlying protocol crate error.
    #[error(transparent)]
    Protocol(#[from] ProtocolError),

    /// Transport I/O or subprocess spawn failure.
    #[error("ACP transport error: {0}")]
    Transport(String),

    /// JSON-RPC 2.0 error returned by the ACP server.
    #[error("ACP JSON-RPC error ({code}): {message}")]
    Rpc {
        code: i32,
        message: String,
        data: Option<serde_json::Value>,
    },

    /// Timed out waiting for an ACP response or headless command.
    #[error("ACP operation timed out after {timeout_ms}ms: {operation}")]
    Timeout { operation: String, timeout_ms: u64 },

    /// The ACP transport or subprocess closed unexpectedly.
    #[error("ACP transport closed unexpectedly")]
    Closed,

    /// Headless `agy -p` exited with a non-zero exit status.
    #[error("headless evaluator exited with code {exit_code:?}: {stderr}")]
    HeadlessFailed {
        exit_code: Option<i32>,
        stderr: String,
    },

    /// JSON serialization/deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
