use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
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

const MAX_MCP_SERVERS_TOML_BYTES: usize = 512 * 1024;
const MAX_MCP_SERVERS_COUNT: usize = 128;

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

pub struct McpGatewayRegistry {
    backends: RwLock<BTreeMap<String, Arc<dyn McpToolBackend>>>,
    truncate_chars: usize,
    idle_ttl_secs: u64,
    fallback_artifact_root: PathBuf,
    egress_policy: TrifectaEgressPolicy,
}

impl McpGatewayRegistry {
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

    pub fn with_egress_policy(mut self, policy: TrifectaEgressPolicy) -> Self {
        self.egress_policy = policy;
        self
    }

    pub async fn register(&self, backend: Arc<dyn McpToolBackend>) {
        let name = backend.summary().name;
        self.backends.write().await.insert(name, backend);
    }

    pub async fn load_servers_toml(&self, path: impl AsRef<Path>) -> Result<usize, CoreError> {
        let path = path.as_ref();
        let link_meta = match tokio::fs::symlink_metadata(path).await {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(CoreError::Io(e)),
        };
        if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "mcp_servers.toml must be a regular file and not a symlink",
            )));
        }

        let file = tokio::fs::File::open(path).await?;
        let handle_meta = file.metadata().await?;
        if !handle_meta.file_type().is_file() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "mcp_servers.toml handle is not a regular file",
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (handle_meta.dev(), handle_meta.ino()) != (link_meta.dev(), link_meta.ino()) {
                return Err(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "mcp_servers.toml changed between metadata check and open",
                )));
            }
        }

        let mut buf = Vec::new();
        tokio::io::AsyncReadExt::take(file, (MAX_MCP_SERVERS_TOML_BYTES as u64) + 1)
            .read_to_end(&mut buf)
            .await?;
        if buf.len() > MAX_MCP_SERVERS_TOML_BYTES {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "mcp_servers.toml exceeds maximum size of {} bytes",
                    MAX_MCP_SERVERS_TOML_BYTES
                ),
            )));
        }
        let raw = String::from_utf8(buf).map_err(|e| {
            CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("mcp_servers.toml is not valid UTF-8: {e}"),
            ))
        })?;

        let parsed: McpServersFile = toml::from_str(&raw)?;
        if parsed.servers.len() > MAX_MCP_SERVERS_COUNT {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "mcp_servers.toml declares {} servers, exceeding maximum of {}",
                    parsed.servers.len(),
                    MAX_MCP_SERVERS_COUNT
                ),
            )));
        }
        let count = parsed.servers.len();
        for srv in parsed.servers {
            self.register(Arc::new(ScriptMcpBackend::new(srv))).await;
        }
        Ok(count)
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn load_servers_toml_missing_file_returns_zero() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let registry = McpGatewayRegistry::new(4096, 60, dir.path());
        let missing = dir.path().join("mcp_servers.toml");
        let loaded = registry.load_servers_toml(&missing).await?;
        assert_eq!(loaded, 0);
        Ok(())
    }

    #[tokio::test]
    async fn load_servers_toml_rejects_oversized_file() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let registry = McpGatewayRegistry::new(4096, 60, dir.path());
        let path = dir.path().join("mcp_servers.toml");
        let oversized = vec![b' '; MAX_MCP_SERVERS_TOML_BYTES + 1];
        tokio::fs::write(&path, oversized).await?;
        let err = registry.load_servers_toml(&path).await;
        assert!(matches!(
            err,
            Err(CoreError::Io(io_err)) if io_err.kind() == std::io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn load_servers_toml_rejects_symlink() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let registry = McpGatewayRegistry::new(4096, 60, dir.path());
        let target = dir.path().join("real_servers.toml");
        let link = dir.path().join("mcp_servers.toml");
        tokio::fs::write(&target, "").await?;
        tokio::fs::symlink(&target, &link).await?;
        let err = registry.load_servers_toml(&link).await;
        assert!(matches!(
            err,
            Err(CoreError::Io(io_err)) if io_err.kind() == std::io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    #[tokio::test]
    async fn load_servers_toml_rejects_excessive_server_count(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let registry = McpGatewayRegistry::new(4096, 60, dir.path());
        let path = dir.path().join("mcp_servers.toml");
        let mut toml_body = String::new();
        for idx in 0..=MAX_MCP_SERVERS_COUNT {
            toml_body.push_str(&format!(
                "[[servers]]\nname = \"srv-{idx}\"\ndescription = \"d\"\n\n"
            ));
        }
        tokio::fs::write(&path, toml_body).await?;
        let err = registry.load_servers_toml(&path).await;
        assert!(matches!(
            err,
            Err(CoreError::Io(io_err)) if io_err.kind() == std::io::ErrorKind::InvalidData
        ));
        Ok(())
    }
}
