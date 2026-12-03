use thiserror::Error;

/// Errors returned while parsing or validating Animus protocol contracts.
#[derive(Debug, Error)]
pub enum ProtocolError {
    /// An unrecognized channel string was supplied (silent fallback is forbidden).
    #[error("invalid channel '{0}': expected 'dev' or 'stable'")]
    InvalidChannel(String),

    /// A `dev` operation attempted to touch `stable` resources or vice versa.
    #[error("cross-channel isolation violation: channel '{channel}' cannot access '{path}'")]
    CrossChannelViolation { channel: String, path: String },

    /// Failed to parse a TOML configuration document.
    #[error("failed to parse TOML configuration: {0}")]
    ConfigParse(#[from] toml::de::Error),

    /// Semantic validation error on configuration or protocol fields.
    #[error("configuration validation error: {0}")]
    ConfigValidation(String),

    /// Static safety check rejected a Tier 2 Generative UI payload.
    #[error("unsafe Generative UI payload: {0}")]
    UnsafeGenUiPayload(String),

    /// Hard guardrail rejected a forbidden custom `--agent` CLI flag.
    #[error(
        "forbidden custom --agent flag detected ('{0}'): custom --agent invocations are prohibited"
    )]
    ForbiddenAgentFlag(String),

    /// JSON serialization or deserialization failure.
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}
