//! FreeHand Data Plane `0600` UDS Zero-Schema-Tax MCP registry & routing gateway.
//!
//! Keeps long-tail external MCP servers and self-evolved C7 tools OUT of ACP `mcpServers`,
//! avoiding 5K-15K token static schema bloat, while enforcing Simon Willison's Lethal Trifecta
//! egress guard, Anthropic-style actionable errors, and structured tool-result clearing.

mod backend;
mod registry;
mod trifecta;
#[cfg(unix)]
mod uds;

#[cfg(test)]
mod mcp_gateway_test;
#[cfg(test)]
mod trifecta_test;

pub use backend::{
    DataPlaneToolDescriptor, McpRawCallOutput, McpServerSummary, McpServersFile, McpToolBackend,
    ScriptMcpBackend, ScriptServerConfig, ScriptToolSpec,
};
pub use registry::{McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse};
pub use trifecta::{
    clear_or_bound_tool_result, evaluate_egress_guard, ActionableMcpError, BoundedToolResult,
    TrifectaEgressPolicy,
};
#[cfg(unix)]
pub use uds::{McpUdsClient, McpUdsServer};
