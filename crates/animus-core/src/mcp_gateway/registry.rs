use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::error::CoreError;
use animus_protocol::security::RedactionPipeline;

use super::backend::{
    DataPlaneToolDescriptor, McpRawCallOutput, McpServerSummary, McpServersFile, McpToolBackend,
    ScriptMcpBackend,
};
use super::trifecta::{
    clear_or_bound_tool_result, evaluate_egress_guard, ActionableMcpError, TrifectaEgressPolicy,
};

/// Wire request sent over the `0600` Data-Plane UDS (`animus-mcp.sock`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum McpGatewayRequest {
    Health,
    ListServers,
    ListTools {
        server: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_name: Option<String>,
    },
    CallTool {
        server: String,
        tool: String,
        #[serde(default)]
        arguments: serde_json::Value,
        #[serde(default)]
        turn: u32,
        #[serde(default)]
        call_idx: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace_dir: Option<PathBuf>,
    },
}

/// Wire response returned over the `0600` Data-Plane UDS (`animus-mcp.sock`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum McpGatewayResponse {
    Health {
        registered_servers: usize,
        truncate_chars: usize,
        idle_ttl_secs: u64,
    },
    Servers {
        servers: Vec<McpServerSummary>,
    },
    Tools {
        server: String,
        tools: Vec<DataPlaneToolDescriptor>,
    },
    ToolResult {
        server: String,
        tool: String,
        ok: bool,
        content: String,
        truncated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact_path: Option<PathBuf>,
        total_chars: usize,
    },
    Error {
        code: String,
        message: String,
    },
}

/// Central Data-Plane MCP registry routing on-demand tool discovery and execution with automatic
/// spill-to-disk + `truncate_middle` protection.
pub struct McpGatewayRegistry {
    backends: RwLock<BTreeMap<String, Arc<dyn McpToolBackend>>>,
    truncate_chars: usize,
    idle_ttl_secs: u64,
    fallback_artifact_root: PathBuf,
    egress_policy: TrifectaEgressPolicy,
}

impl McpGatewayRegistry {
    /// Creates an empty Data-Plane registry with truncation threshold and fallback spill directory.
    pub fn new(
        truncate_chars: usize,
        idle_ttl_secs: u64,
        fallback_artifact_root: impl AsRef<Path>,
    ) -> Self {
        Self {
            backends: RwLock::new(BTreeMap::new()),
            truncate_chars,
            idle_ttl_secs,
            fallback_artifact_root: fallback_artifact_root.as_ref().to_path_buf(),
            egress_policy: TrifectaEgressPolicy::default(),
        }
    }

    /// Configures the Lethal Trifecta & SSRF egress guard policy for this registry.
    pub fn with_egress_policy(mut self, policy: TrifectaEgressPolicy) -> Self {
        self.egress_policy = policy;
        self
    }

    /// Registers a server backend under its summary name.
    pub async fn register(&self, backend: Arc<dyn McpToolBackend>) {
        let name = backend.summary().name;
        self.backends.write().await.insert(name, backend);
    }

    /// Loads declarative/self-evolved script servers from `<profile_dir>/mcp_servers.toml` if present.
    pub async fn load_servers_toml(&self, path: impl AsRef<Path>) -> Result<usize, CoreError> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(0);
        }
        let raw = fs::read_to_string(path)?;
        let parsed: McpServersFile = toml::from_str(&raw)?;
        let count = parsed.servers.len();
        for srv in parsed.servers {
            self.register(Arc::new(ScriptMcpBackend::new(srv))).await;
        }
        Ok(count)
    }

    /// Generates the zero-schema-tax one-line `<context>` hint listing server names and the 3 CLI commands.
    pub async fn format_context_hint(&self) -> String {
        let names: Vec<String> = self.backends.read().await.keys().cloned().collect();
        let list = if names.is_empty() {
            "(none)".to_string()
        } else {
            names.join(", ")
        };
        format!(
            "[animus-mcp] servers=[{list}] | use: `animus mcp list`, `animus mcp tools <server> [tool]`, `animus mcp call <server> <tool> --args '{{...}}'`"
        )
    }

    /// Dispatches a single [`McpGatewayRequest`] and returns its [`McpGatewayResponse`].
    pub async fn handle_request(&self, req: McpGatewayRequest) -> McpGatewayResponse {
        match req {
            McpGatewayRequest::Health => McpGatewayResponse::Health {
                registered_servers: self.backends.read().await.len(),
                truncate_chars: self.truncate_chars,
                idle_ttl_secs: self.idle_ttl_secs,
            },
            McpGatewayRequest::ListServers => {
                let servers = self
                    .backends
                    .read()
                    .await
                    .values()
                    .map(|b| b.summary())
                    .collect();
                McpGatewayResponse::Servers { servers }
            }
            McpGatewayRequest::ListTools { server, tool_name } => {
                let backend = self.backends.read().await.get(&server).cloned();
                let Some(backend) = backend else {
                    return McpGatewayResponse::Error {
                        code: "SERVER_NOT_FOUND".to_string(),
                        message: format!("MCP server '{server}' is not registered"),
                    };
                };
                match backend.list_tools().await {
                    Ok(mut tools) => {
                        if let Some(target) = tool_name {
                            tools.retain(|t| t.name == target);
                            if tools.is_empty() {
                                let all_names: Vec<String> = backend
                                    .list_tools()
                                    .await
                                    .unwrap_or_default()
                                    .into_iter()
                                    .map(|t| t.name)
                                    .collect();
                                let err = ActionableMcpError {
                                    code: "TOOL_NOT_FOUND".to_string(),
                                    summary: format!(
                                        "tool '{target}' not found on server '{server}'"
                                    ),
                                    valid_options: all_names,
                                    remediation: format!(
                                        "Call op='list_tools' with server='{server}' (omitting tool_name) to inspect valid tool names."
                                    ),
                                };
                                return McpGatewayResponse::Error {
                                    code: err.code.clone(),
                                    message: err.format_message(),
                                };
                            }
                        }
                        McpGatewayResponse::Tools { server, tools }
                    }
                    Err(e) => McpGatewayResponse::Error {
                        code: "LIST_TOOLS_FAILED".to_string(),
                        message: e.to_string(),
                    },
                }
            }
            McpGatewayRequest::CallTool {
                server,
                tool,
                arguments,
                turn,
                call_idx,
                workspace_dir,
            } => {
                let (backend, registered_names) = {
                    let guard = self.backends.read().await;
                    (
                        guard.get(&server).cloned(),
                        guard.keys().cloned().collect::<Vec<String>>(),
                    )
                };
                let Some(backend) = backend else {
                    let err = ActionableMcpError {
                        code: "SERVER_NOT_FOUND".to_string(),
                        summary: format!("MCP server '{server}' is not registered"),
                        valid_options: registered_names,
                        remediation: "Call op='list_servers' first or register the server in mcp_servers.toml.".to_string(),
                    };
                    return McpGatewayResponse::Error {
                        code: err.code.clone(),
                        message: err.format_message(),
                    };
                };

                if let Err(egress_err) =
                    evaluate_egress_guard(&self.egress_policy, &server, &tool, &arguments)
                {
                    return McpGatewayResponse::Error {
                        code: egress_err.code.clone(),
                        message: egress_err.format_message(),
                    };
                }

                match backend.call_tool(&tool, arguments).await {
                    Ok(raw) => self.finalize_output(
                        server,
                        tool,
                        raw,
                        turn,
                        call_idx,
                        workspace_dir.as_deref(),
                    ),
                    Err(e) => {
                        let (safe_msg, _) = RedactionPipeline::redact_text(&e.to_string());
                        let valid_tools: Vec<String> = backend
                            .list_tools()
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|t| t.name)
                            .collect();
                        let err = ActionableMcpError {
                            code: "CALL_TOOL_FAILED".to_string(),
                            summary: safe_msg,
                            valid_options: valid_tools,
                            remediation: format!(
                                "Verify tool name and JSON arguments via op='list_tools' on server='{server}'."
                            ),
                        };
                        McpGatewayResponse::Error {
                            code: err.code.clone(),
                            message: err.format_message(),
                        }
                    }
                }
            }
        }
    }

    fn finalize_output(
        &self,
        server: String,
        tool: String,
        raw: McpRawCallOutput,
        turn: u32,
        call_idx: u32,
        workspace_dir: Option<&Path>,
    ) -> McpGatewayResponse {
        let spill_root = workspace_dir.unwrap_or(self.fallback_artifact_root.as_path());
        let bounded = clear_or_bound_tool_result(
            &raw.output,
            self.egress_policy.sanitize_tool_outputs,
            self.truncate_chars,
            spill_root,
            turn,
            call_idx,
        );
        McpGatewayResponse::ToolResult {
            server,
            tool,
            ok: raw.ok,
            content: bounded.content,
            truncated: bounded.truncated,
            artifact_path: bounded.artifact_path,
            total_chars: bounded.total_chars,
        }
    }
}
