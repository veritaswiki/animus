//! Persistent Rust daemon for Animus:
#![forbid(unsafe_code)]
//! - Dual-channel isolation (`dev` vs `stable`, `0600` UDS + localhost HTTP)
//! - Control Plane Streamable HTTP MCP Server (`/mcp`, `<= 2` tools, `< 900 tokens`)
//! - Desktop/Web API (`/api/v1/...`, SSE events, CSP-hardened artifacts, `diffSha256` approvals, 6 Antigravity hooks, channel-isolated ops)
//! - Google A2A `v1.0.1` Server + Client (`/.well-known/agent-card.json`, JSON-RPC 2.0 PascalCase, HTTP+JSON+SSE)
//! - Cloudflare Workers/DO Outbound WebSocket Relay Connector (`wss://app.animus.wiki/relay/v1/connect`, zero exposed inbound ports)

pub mod a2a;
pub mod a2a_client;
pub mod api;
pub mod crypto;
pub mod error;
pub mod mcp;
pub mod ops;
pub mod relay;
pub mod security_mw;
pub mod server;
pub mod state;

pub use a2a::{build_agent_card, dispatch_a2a_operation, validate_a2a_version};
pub use a2a_client::A2aClient;
pub use crypto::{
    canonicalize_json_jcs, decode_verifying_key_b64url, verify_agent_card_signature,
    verify_hub_approval_attestation, verify_relay_challenge_signature, DeviceIdentity,
    HubApprovalAttestation, HubApprovalAttestationPayload,
};
pub use error::DaemonError;
pub use mcp::{
    control_plane_tools, estimate_schema_tokens, ControlPlaneToolDescriptor,
    MAX_CONTROL_PLANE_SCHEMA_TOKENS,
};
pub use ops::{
    build_ops_status, execute_ops_action, is_strict_semver_release_tag,
    validate_stable_signed_release, OpsActionRequest, OpsActionResponse, OpsStatusResponse,
};
pub use relay::{
    compute_reconnect_backoff_ms, validate_relay_url, DisconnectReason, RelayConnector,
    RelayConnectorConfig,
};
pub use server::{build_router, start_dual_server, RunningDaemonServer};
pub use state::{ApprovalRecord, ApprovalStatus, ArtifactStore, DaemonState, SessionState};
