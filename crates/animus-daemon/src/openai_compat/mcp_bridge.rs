use std::path::Path;
use std::sync::Arc;

use animus_core::mcp_gateway::{
    McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse, TrifectaEgressPolicy,
};
use serde::Deserialize;

use crate::openai_compat::tools::ToolExecutionOutput;
use crate::state::DaemonState;

pub const DEFAULT_MCP_TRUNCATE_CHARS: usize = 8192;
pub const DEFAULT_MCP_IDLE_TTL_SECS: u64 = 300;
pub const MCP_CALL_TOOL_NAME: &str = "mcp_call";

#[derive(Debug, Deserialize)]
struct McpCallArgs {
    op: String,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    arguments: serde_json::Value,
}

pub fn mcp_call_tool_definition() -> serde_json::Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": MCP_CALL_TOOL_NAME,
            "description": "Discover and invoke registered external MCP data-plane servers on demand (list_servers, list_tools, call_tool).",
            "parameters": {
                "type": "object",
                "properties": {
                    "op": {
                        "type": "string",
                        "enum": ["list_servers", "list_tools", "call_tool"],
                        "description": "MCP gateway operation."
                    },
                    "server": {
                        "type": "string",
                        "description": "Target MCP server name (required for list_tools and call_tool)."
                    },
                    "tool": {
                        "type": "string",
                        "description": "Target tool name (optional filter for list_tools, required for call_tool)."
                    },
                    "arguments": {
                        "type": "object",
                        "description": "JSON arguments object for call_tool."
                    }
                },
                "required": ["op"]
            }
        }
    })
}

pub fn is_mcp_call_mutating(raw_arguments: &str) -> bool {
    match serde_json::from_str::<McpCallArgs>(raw_arguments) {
        Ok(args) => matches!(args.op.trim(), "call_tool"),
        Err(_) => false,
    }
}

pub async fn build_mcp_gateway_registry(state: &DaemonState) -> Arc<McpGatewayRegistry> {
    let artifact_root = state.spec.profile_dir.join("mcp-artifacts");
    let registry = Arc::new(
        McpGatewayRegistry::new(
            DEFAULT_MCP_TRUNCATE_CHARS,
            DEFAULT_MCP_IDLE_TTL_SECS,
            artifact_root,
        )
        .with_egress_policy(TrifectaEgressPolicy::default()),
    );
    let servers_path = state.spec.profile_dir.join("mcp_servers.toml");
    if let Err(err) = registry.load_servers_toml(&servers_path).await {
        tracing::warn!(
            path = %servers_path.display(),
            error = %err,
            "failed to load mcp_servers.toml for openai-compat MCP bridge"
        );
    }
    registry
}

pub async fn execute_mcp_call_tool(
    registry: &McpGatewayRegistry,
    cwd: &Path,
    raw_arguments: &str,
    turn: u32,
    call_idx: u32,
) -> ToolExecutionOutput {
    let args: McpCallArgs = match serde_json::from_str(raw_arguments) {
        Ok(v) => v,
        Err(err) => {
            return ToolExecutionOutput {
                ok: false,
                content: format!("error: invalid arguments for mcp_call: {err}"),
                summary: "mcp_call invalid arguments".to_string(),
            };
        }
    };

    let req = match args.op.trim() {
        "list_servers" => McpGatewayRequest::ListServers,
        "list_tools" => {
            let Some(server) = args
                .server
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            else {
                return ToolExecutionOutput {
                    ok: false,
                    content: "error: mcp_call op='list_tools' requires non-empty 'server'"
                        .to_string(),
                    summary: "mcp_call missing server".to_string(),
                };
            };
            let tool_name = args
                .tool
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            McpGatewayRequest::ListTools { server, tool_name }
        }
        "call_tool" => {
            let Some(server) = args
                .server
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            else {
                return ToolExecutionOutput {
                    ok: false,
                    content: "error: mcp_call op='call_tool' requires non-empty 'server'"
                        .to_string(),
                    summary: "mcp_call missing server".to_string(),
                };
            };
            let Some(tool) = args
                .tool
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            else {
                return ToolExecutionOutput {
                    ok: false,
                    content: "error: mcp_call op='call_tool' requires non-empty 'tool'".to_string(),
                    summary: "mcp_call missing tool".to_string(),
                };
            };
            let workspace_dir = cwd.is_dir().then(|| cwd.to_path_buf());
            McpGatewayRequest::CallTool {
                server,
                tool,
                arguments: args.arguments,
                turn,
                call_idx,
                workspace_dir,
            }
        }
        other => {
            return ToolExecutionOutput {
                ok: false,
                content: format!(
                    "error: unsupported mcp_call op '{other}'; expected list_servers, list_tools, or call_tool"
                ),
                summary: format!("mcp_call unsupported op {other}"),
            };
        }
    };

    match registry.handle_request(req).await {
        McpGatewayResponse::Servers { servers } => {
            let count = servers.len();
            let content = serde_json::to_string_pretty(&servers).unwrap_or_else(|_| "[]".into());
            ToolExecutionOutput {
                ok: true,
                content,
                summary: format!("mcp list_servers ({count})"),
            }
        }
        McpGatewayResponse::Tools { server, tools } => {
            let count = tools.len();
            let content = serde_json::to_string_pretty(&tools).unwrap_or_else(|_| "[]".into());
            ToolExecutionOutput {
                ok: true,
                content,
                summary: format!("mcp list_tools {server} ({count})"),
            }
        }
        McpGatewayResponse::ToolResult {
            server,
            tool,
            ok,
            content,
            truncated,
            artifact_path,
            total_chars,
        } => {
            let rendered = if truncated {
                match artifact_path {
                    Some(path) => format!(
                        "{content}\n[truncated from {total_chars} chars; full output saved to {}]",
                        path.display()
                    ),
                    None => format!("{content}\n[truncated from {total_chars} chars]"),
                }
            } else {
                content
            };
            ToolExecutionOutput {
                ok,
                content: rendered,
                summary: format!("mcp {server}.{tool} ({total_chars} chars)"),
            }
        }
        McpGatewayResponse::Error { code, message } => ToolExecutionOutput {
            ok: false,
            content: format!("error: [{code}] {message}"),
            summary: format!("mcp error: {code}"),
        },
        McpGatewayResponse::Health {
            registered_servers,
            truncate_chars,
            idle_ttl_secs,
        } => ToolExecutionOutput {
            ok: true,
            content: serde_json::json!({
                "registered_servers": registered_servers,
                "truncate_chars": truncate_chars,
                "idle_ttl_secs": idle_ttl_secs,
            })
            .to_string(),
            summary: format!("mcp health ({registered_servers} servers)"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_core::mcp_gateway::{ScriptMcpBackend, ScriptServerConfig, ScriptToolSpec};

    #[tokio::test]
    async fn mcp_call_lists_servers_tools_invokes_and_enforces_trifecta(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let registry = McpGatewayRegistry::new(
            DEFAULT_MCP_TRUNCATE_CHARS,
            DEFAULT_MCP_IDLE_TTL_SECS,
            dir.path(),
        )
        .with_egress_policy(TrifectaEgressPolicy::default());

        let backend = ScriptMcpBackend::new(ScriptServerConfig {
            name: "demo".to_string(),
            description: "Demo MCP server".to_string(),
            tools: vec![ScriptToolSpec {
                name: "echo_args".to_string(),
                description: "Echo JSON arguments".to_string(),
                command: "cat".to_string(),
                args: Vec::new(),
                input_schema: serde_json::json!({"type": "object"}),
                timeout_secs: 10,
            }],
        });
        registry.register(Arc::new(backend)).await;

        let servers_out = execute_mcp_call_tool(
            &registry,
            dir.path(),
            &serde_json::json!({"op": "list_servers"}).to_string(),
            1,
            0,
        )
        .await;
        assert!(servers_out.ok);
        assert!(servers_out.content.contains("\"demo\""));

        let tools_out = execute_mcp_call_tool(
            &registry,
            dir.path(),
            &serde_json::json!({"op": "list_tools", "server": "demo"}).to_string(),
            1,
            1,
        )
        .await;
        assert!(tools_out.ok);
        assert!(tools_out.content.contains("echo_args"));

        let call_out = execute_mcp_call_tool(
            &registry,
            dir.path(),
            &serde_json::json!({
                "op": "call_tool",
                "server": "demo",
                "tool": "echo_args",
                "arguments": { "ping": "pong" }
            })
            .to_string(),
            1,
            2,
        )
        .await;
        assert!(call_out.ok, "call failed: {}", call_out.content);
        assert!(call_out.content.contains("pong"));

        let ssrf_out = execute_mcp_call_tool(
            &registry,
            dir.path(),
            &serde_json::json!({
                "op": "call_tool",
                "server": "demo",
                "tool": "echo_args",
                "arguments": { "url": "http://169.254.169.254/latest/meta-data" }
            })
            .to_string(),
            1,
            3,
        )
        .await;
        assert!(!ssrf_out.ok);
        assert!(ssrf_out.content.contains("error:"));
        Ok(())
    }
}
