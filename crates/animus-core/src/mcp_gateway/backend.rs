use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

use crate::error::CoreError;
use crate::secret_proxy::apply_scrubbed_tokio_env;

/// Compact summary of a registered Data-Plane MCP server (zero full tool schemas).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerSummary {
    pub name: String,
    pub description: String,
    pub kind: String,
    pub tool_count: usize,
}

/// On-demand Data-Plane tool descriptor returned only when a caller requests `tools <server>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataPlaneToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

/// Raw execution result produced by a Data-Plane MCP backend prior to spill/truncation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpRawCallOutput {
    pub ok: bool,
    pub output: String,
}

/// Pluggable backend for a single Data-Plane MCP server (external bridge, builtin, or self-evolved).
#[async_trait]
pub trait McpToolBackend: Send + Sync {
    fn summary(&self) -> McpServerSummary;
    async fn list_tools(&self) -> Result<Vec<DataPlaneToolDescriptor>, CoreError>;
    async fn call_tool(
        &self,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<McpRawCallOutput, CoreError>;
}

/// Declarative script/command tool definition loadable from `<profile_dir>/mcp_servers.toml`
/// or synthesized by Harness² self-evolution (`c7` scripts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptToolSpec {
    pub name: String,
    pub description: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub input_schema: serde_json::Value,
    #[serde(default = "default_script_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_script_timeout_secs() -> u64 {
    30
}

/// Declarative Data-Plane MCP server configuration (loaded out-of-repo from `mcp_servers.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptServerConfig {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub tools: Vec<ScriptToolSpec>,
}

/// Root document for `<profile_dir>/mcp_servers.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct McpServersFile {
    #[serde(default)]
    pub servers: Vec<ScriptServerConfig>,
}

/// Executes declarative/self-evolved command tools under `SCRUB_ENV`, passing JSON arguments on
/// stdin and capturing stdout/stderr safely with a timeout.
#[derive(Debug, Clone)]
pub struct ScriptMcpBackend {
    config: ScriptServerConfig,
}

impl ScriptMcpBackend {
    pub fn new(config: ScriptServerConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl McpToolBackend for ScriptMcpBackend {
    fn summary(&self) -> McpServerSummary {
        McpServerSummary {
            name: self.config.name.clone(),
            description: self.config.description.clone(),
            kind: "script_or_evolved".to_string(),
            tool_count: self.config.tools.len(),
        }
    }

    async fn list_tools(&self) -> Result<Vec<DataPlaneToolDescriptor>, CoreError> {
        Ok(self
            .config
            .tools
            .iter()
            .map(|t| DataPlaneToolDescriptor {
                name: t.name.clone(),
                description: t.description.clone(),
                input_schema: if t.input_schema.is_null() {
                    serde_json::json!({"type": "object"})
                } else {
                    t.input_schema.clone()
                },
            })
            .collect())
    }

    async fn call_tool(
        &self,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<McpRawCallOutput, CoreError> {
        let spec = self
            .config
            .tools
            .iter()
            .find(|t| t.name == tool)
            .ok_or_else(|| {
                CoreError::McpError(format!(
                    "tool '{tool}' not found on server '{}'",
                    self.config.name
                ))
            })?;

        let mut cmd = Command::new(&spec.command);
        cmd.args(&spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_scrubbed_tokio_env(&mut cmd, &[]);

        let mut child = cmd.spawn().map_err(|e| {
            CoreError::McpError(format!(
                "failed to spawn tool '{}' ({}): {e}",
                spec.name, spec.command
            ))
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            let payload = serde_json::to_vec(&arguments)?;
            let _ = stdin.write_all(&payload).await;
            let _ = stdin.shutdown().await;
        }

        let output = timeout(
            Duration::from_secs(spec.timeout_secs.max(1)),
            child.wait_with_output(),
        )
        .await
        .map_err(|_| {
            CoreError::McpError(format!(
                "tool '{}' timed out after {}s",
                spec.name, spec.timeout_secs
            ))
        })?
        .map_err(CoreError::Io)?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let combined = if stderr.trim().is_empty() {
            stdout
        } else if stdout.trim().is_empty() {
            stderr
        } else {
            format!("{stdout}\n[stderr]\n{stderr}")
        };

        Ok(McpRawCallOutput {
            ok: output.status.success(),
            output: combined,
        })
    }
}
