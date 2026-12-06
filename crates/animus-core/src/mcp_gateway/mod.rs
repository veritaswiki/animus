//! FreeHand Data Plane `0600` UDS Zero-Schema-Tax MCP registry & routing gateway.
//!
//! Keeps long-tail external MCP servers and self-evolved C7 tools OUT of ACP `mcpServers`,
//! avoiding 5K-15K token static schema bloat:
//! - Models discover servers and fetch individual tool schemas on demand via `animus mcp`
//! - Tool calls execute over a `0600` Unix Domain Socket (`<profile_dir>/run/animus-mcp.sock`)
//! - Script/command backends inherit a minimal `SCRUB_ENV` environment
//! - Oversized outputs are spilled to `.animus/outputs/` BEFORE UTF-8-safe `truncate_middle`

mod backend;
mod registry;
mod uds;

#[cfg(test)]
mod mcp_gateway_test;

pub use backend::{
    DataPlaneToolDescriptor, McpRawCallOutput, McpServerSummary, McpServersFile, McpToolBackend,
    ScriptMcpBackend, ScriptServerConfig, ScriptToolSpec,
};
pub use registry::{McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse};
#[cfg(unix)]
pub use uds::{McpUdsClient, McpUdsServer};
