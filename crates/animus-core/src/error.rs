//! Unified error types for `animus-core`.

use animus_protocol::ProtocolError;
use thiserror::Error;

/// Errors returned by `animus-core` runtime engines.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Underlying protocol contract or validation error.
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    /// Filesystem or OS I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization or deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// TOML deserialization error.
    #[error("TOML parse error: {0}")]
    TomlDe(#[from] toml::de::Error),

    /// TOML serialization error.
    #[error("TOML serialization error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    /// Attempted to place or load personal runtime state inside a git repository/workspace.
    #[error("out-of-repo boundary violation: '{path}' resides inside a repository or workspace")]
    ProfileInRepo { path: String },

    /// File or directory permissions do not satisfy the `0700`/`0600` security policy.
    #[error(
        "permission violation on '{path}': expected mode {expected:04o}, observed {actual:04o}"
    )]
    PermissionViolation {
        path: String,
        actual: u32,
        expected: u32,
    },

    /// Always-on compiled prompt exceeded the hard byte budget (default 3072 bytes).
    #[error("always-on prompt budget exceeded: {actual_bytes} bytes > {max_bytes} bytes hard cap")]
    BudgetExceeded {
        actual_bytes: usize,
        max_bytes: usize,
    },

    /// Adding a new always-on rule/entry violated the one-in-one-out conservation guard.
    #[error(
        "one-in-one-out guard rejected always-on expansion ({component}): proposed {proposed_entries} entries > baseline {baseline_entries} entries"
    )]
    OneInOneOutRequired {
        component: String,
        baseline_entries: usize,
        proposed_entries: usize,
    },

    /// Static gene tree validation reported one or more violations.
    #[error("gene tree static validation failed: {}", .0.join("; "))]
    ValidationFailed(Vec<String>),

    /// Requested CAS blob or manifest hash was not found.
    #[error("CAS object not found: {0}")]
    CasNotFound(String),

    /// SHA-256 content integrity verification failed for a CAS object.
    #[error("CAS integrity mismatch: expected {expected}, computed {actual}")]
    CasIntegrityMismatch { expected: String, actual: String },

    /// Rollback requested when no prior revision or backup exists.
    #[error("rollback unavailable: {0}")]
    RollbackUnavailable(String),

    /// Referenced evolution proposal was not found.
    #[error("evolution proposal not found: {0}")]
    ProposalNotFound(String),

    /// Evolution proposal cannot be approved or applied due to governance gates.
    #[error("evolution proposal '{proposal_id}' blocked: {reason}")]
    ProposalBlocked { proposal_id: String, reason: String },

    /// Attempted to load local skills or context overrides from an untrusted directory.
    #[error("directory is not trusted for local skill/context loading: '{path}'")]
    UntrustedDirectory { path: String },

    /// Heterogeneous DAG contains a cycle.
    #[error("DAG cycle detected involving nodes: {}", .0.join(", "))]
    DagCycleDetected(Vec<String>),

    /// DAG references an unknown node ID.
    #[error("DAG node not found: {0}")]
    DagNodeNotFound(String),

    /// Single-unit rework loop tripped the 3-round circuit breaker.
    #[error("unit '{unit_id}' tripped circuit breaker after rework round {round}")]
    CircuitBroken { unit_id: String, round: u8 },

    /// Requested Varlock secret placeholder was not found in out-of-repo secret store or env.
    #[error("secret '{0}' not found in out-of-repo vault or environment")]
    SecretNotFound(String),

    /// Outbound request attempted to send a secret to an unauthorized `(domain, path, method)`.
    #[error("Varlock route denied for '@secret:{secret_name}' -> {method} {domain}{path}")]
    SecretRouteDenied {
        secret_name: String,
        domain: String,
        path: String,
        method: String,
    },

    /// Outbound secret usage requires Human-in-the-Loop approval before proceeding.
    #[error(
        "HITL approval required for '@secret:{secret_name}' -> {method} {domain}{path}: {reason}"
    )]
    HitlApprovalRequired {
        secret_name: String,
        domain: String,
        path: String,
        method: String,
        reason: String,
    },

    /// Invalid URL supplied to proxy or memory HTTP client.
    #[error("invalid URL '{url}': {reason}")]
    InvalidUrl { url: String, reason: String },

    /// Data-plane MCP gateway error.
    #[error("MCP gateway error: {0}")]
    McpError(String),

    /// Memory provider error.
    #[error("memory provider error: {0}")]
    MemoryError(String),

    /// HTTP transport error.
    #[error("HTTP error: {0}")]
    HttpError(String),

    /// NOEMA cryptographic identity, key derivation, or keystore error.
    #[error("NOEMA crypto error: {0}")]
    NoemaCrypto(String),

    /// NOEMA offline lineage delegation, capability attenuation, revocation, or lease error.
    #[error("NOEMA lineage error: {0}")]
    NoemaLineage(String),

    /// NOEMA-CIPHER v1 (NSRP) handshake, replay, epoch, prefix binding, or AEAD rejection.
    #[error("NOEMA cipher rejection: {0}")]
    NoemaCipherRejected(String),

    /// Pluggable secret provider error (invalid URI, unsupported scheme, upstream error, timeout).
    #[error("secret provider error: {0}")]
    SecretProviderError(String),

    /// Fail-closed 401 identity verification or token revocation rejection.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
}
