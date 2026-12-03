//! FreeHand Data Plane `0600` UDS Zero-Schema-Tax MCP registry & routing gateway.
//!
//! Keeps long-tail external MCP servers and self-evolved C7 tools OUT of ACP `mcpServers`,
//! avoiding 5K-15K token static schema bloat:
//! - Models discover servers and fetch individual tool schemas on demand via `animus mcp`
//! - Tool calls execute over a `0600` Unix Domain Socket (`<profile_dir>/run/animus-mcp.sock`)
//! - Script/command backends inherit a minimal `SCRUB_ENV` environment
//! - Oversized outputs are spilled to `.animus/outputs/` BEFORE UTF-8-safe `truncate_middle`

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{watch, RwLock};
use tokio::time::timeout;

use crate::context::{spill_and_truncate_output, truncate_middle};
use crate::error::CoreError;
use crate::fs_util::{set_permissions_mode, DIR_MODE_PRIVATE, FILE_MODE_PRIVATE};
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
        }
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
                                return McpGatewayResponse::Error {
                                    code: "TOOL_NOT_FOUND".to_string(),
                                    message: format!(
                                        "tool '{target}' not found on server '{server}'"
                                    ),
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
                let backend = self.backends.read().await.get(&server).cloned();
                let Some(backend) = backend else {
                    return McpGatewayResponse::Error {
                        code: "SERVER_NOT_FOUND".to_string(),
                        message: format!("MCP server '{server}' is not registered"),
                    };
                };

                match backend.call_tool(&tool, arguments).await {
                    Ok(raw) => self.finalize_output(
                        server,
                        tool,
                        raw,
                        turn,
                        call_idx,
                        workspace_dir.as_deref(),
                    ),
                    Err(e) => McpGatewayResponse::Error {
                        code: "CALL_TOOL_FAILED".to_string(),
                        message: e.to_string(),
                    },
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
        let total_chars = raw.output.chars().count();
        let spill_root = workspace_dir.unwrap_or(self.fallback_artifact_root.as_path());
        if total_chars > self.truncate_chars && self.truncate_chars > 0 {
            match spill_and_truncate_output(
                spill_root,
                turn,
                call_idx,
                &raw.output,
                self.truncate_chars,
            ) {
                Ok(spilled) => McpGatewayResponse::ToolResult {
                    server,
                    tool,
                    ok: raw.ok,
                    content: spilled.display_text,
                    truncated: spilled.truncated,
                    artifact_path: Some(spilled.artifact_path),
                    total_chars: spilled.total_chars,
                },
                Err(_) => {
                    let (truncated_text, _) =
                        truncate_middle(&raw.output, self.truncate_chars, None);
                    McpGatewayResponse::ToolResult {
                        server,
                        tool,
                        ok: raw.ok,
                        content: truncated_text,
                        truncated: true,
                        artifact_path: None,
                        total_chars,
                    }
                }
            }
        } else {
            McpGatewayResponse::ToolResult {
                server,
                tool,
                ok: raw.ok,
                content: raw.output,
                truncated: false,
                artifact_path: None,
                total_chars,
            }
        }
    }
}

/// `0600` Unix Domain Socket server exposing [`McpGatewayRegistry`] to `animus mcp` CLI clients.
#[cfg(unix)]
pub struct McpUdsServer {
    socket_path: PathBuf,
    listener: tokio::net::UnixListener,
    registry: Arc<McpGatewayRegistry>,
}

#[cfg(unix)]
impl McpUdsServer {
    /// Binds a `0600` UDS at `socket_path` (creating a `0700` parent run directory as needed).
    pub fn bind(
        socket_path: impl AsRef<Path>,
        registry: Arc<McpGatewayRegistry>,
    ) -> Result<Self, CoreError> {
        let socket_path = socket_path.as_ref().to_path_buf();
        if let Some(parent) = socket_path.parent() {
            fs::create_dir_all(parent)?;
            set_permissions_mode(parent, DIR_MODE_PRIVATE)?;
        }
        if socket_path.exists() {
            fs::remove_file(&socket_path)?;
        }
        let listener = tokio::net::UnixListener::bind(&socket_path)?;
        set_permissions_mode(&socket_path, FILE_MODE_PRIVATE)?;
        Ok(Self {
            socket_path,
            listener,
            registry,
        })
    }

    /// Path of the bound `0600` UDS socket.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Runs the accept loop until `shutdown_rx` resolves to `true`.
    pub async fn serve_until(
        self,
        mut shutdown_rx: watch::Receiver<bool>,
    ) -> Result<(), CoreError> {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    let (stream, _) = accept_res?;
                    let reg = Arc::clone(&self.registry);
                    tokio::spawn(async move {
                        let _ = handle_uds_connection(stream, reg).await;
                    });
                }
            }
        }
        let _ = fs::remove_file(&self.socket_path);
        Ok(())
    }
}

#[cfg(unix)]
async fn handle_uds_connection(
    stream: tokio::net::UnixStream,
    registry: Arc<McpGatewayRegistry>,
) -> Result<(), CoreError> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();

    while reader.read_line(&mut line).await? > 0 {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            let response = match serde_json::from_str::<McpGatewayRequest>(trimmed) {
                Ok(req) => registry.handle_request(req).await,
                Err(e) => McpGatewayResponse::Error {
                    code: "INVALID_REQUEST".to_string(),
                    message: e.to_string(),
                },
            };
            let mut encoded = serde_json::to_string(&response)?;
            encoded.push('\n');
            write_half.write_all(encoded.as_bytes()).await?;
            write_half.flush().await?;
        }
        line.clear();
    }
    Ok(())
}

/// Thin async client talking to [`McpUdsServer`] over the channel-isolated `0600` UDS socket.
#[cfg(unix)]
#[derive(Debug, Clone)]
pub struct McpUdsClient {
    socket_path: PathBuf,
    timeout_duration: Duration,
}

#[cfg(unix)]
impl McpUdsClient {
    /// Creates a client bound to `socket_path` with a default 5-second RPC timeout.
    pub fn new(socket_path: impl AsRef<Path>) -> Self {
        Self {
            socket_path: socket_path.as_ref().to_path_buf(),
            timeout_duration: Duration::from_secs(5),
        }
    }

    /// Overrides the per-request RPC timeout.
    pub fn with_timeout(mut self, duration: Duration) -> Self {
        self.timeout_duration = duration;
        self
    }

    /// Sends a single [`McpGatewayRequest`] over UDS and returns the decoded response.
    pub async fn request(&self, req: &McpGatewayRequest) -> Result<McpGatewayResponse, CoreError> {
        let fut = async {
            let stream = tokio::net::UnixStream::connect(&self.socket_path)
                .await
                .map_err(|e| {
                    CoreError::McpError(format!(
                        "cannot connect to Data-Plane MCP socket '{}': {e}",
                        self.socket_path.display()
                    ))
                })?;
            let (read_half, mut write_half) = stream.into_split();
            let mut payload = serde_json::to_string(req)?;
            payload.push('\n');
            write_half.write_all(payload.as_bytes()).await?;
            write_half.flush().await?;

            let mut reader = BufReader::new(read_half);
            let mut line = String::new();
            let read_bytes = reader.read_line(&mut line).await?;
            if read_bytes == 0 {
                return Err(CoreError::McpError(
                    "MCP gateway closed UDS connection without response".to_string(),
                ));
            }
            let resp: McpGatewayResponse = serde_json::from_str(line.trim())?;
            Ok(resp)
        };

        timeout(self.timeout_duration, fut).await.map_err(|_| {
            CoreError::McpError(format!(
                "MCP gateway request timed out after {:?}",
                self.timeout_duration
            ))
        })?
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;
    use crate::profile::read_permissions_mode;

    struct LargeOutputBackend;

    #[async_trait]
    impl McpToolBackend for LargeOutputBackend {
        fn summary(&self) -> McpServerSummary {
            McpServerSummary {
                name: "diag".to_string(),
                description: "Diagnostic tools".to_string(),
                kind: "builtin".to_string(),
                tool_count: 1,
            }
        }

        async fn list_tools(&self) -> Result<Vec<DataPlaneToolDescriptor>, CoreError> {
            Ok(vec![DataPlaneToolDescriptor {
                name: "dump_logs".to_string(),
                description: "Returns a large diagnostic log".to_string(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {"lines": {"type": "integer"}}
                }),
            }])
        }

        async fn call_tool(
            &self,
            tool: &str,
            _arguments: serde_json::Value,
        ) -> Result<McpRawCallOutput, CoreError> {
            if tool != "dump_logs" {
                return Err(CoreError::McpError("unknown tool".to_string()));
            }
            Ok(McpRawCallOutput {
                ok: true,
                output: format!("HEAD-MARKER-{}TAIL-MARKER", "log-entry-line\n".repeat(400)),
            })
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_0600_gateway_lists_calls_and_spills_large_output() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let workspace = tmp.path().join("ws");
        let sock_path = tmp.path().join("run/animus-mcp.sock");
        fs::create_dir_all(&workspace).unwrap();

        let registry = Arc::new(McpGatewayRegistry::new(
            120,
            600,
            tmp.path().join("artifacts"),
        ));
        registry.register(Arc::new(LargeOutputBackend)).await;

        let hint = registry.format_context_hint().await;
        assert!(hint.contains("servers=[diag]"));
        assert!(hint.contains("animus mcp tools"));

        let server = McpUdsServer::bind(&sock_path, Arc::clone(&registry)).unwrap();
        assert_eq!(read_permissions_mode(&sock_path).unwrap(), Some(0o600));

        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(async move { server.serve_until(rx).await });

        let client = McpUdsClient::new(&sock_path);

        // 1. Enumerate servers without paying tool schema tax.
        match client
            .request(&McpGatewayRequest::ListServers)
            .await
            .unwrap()
        {
            McpGatewayResponse::Servers { servers } => {
                assert_eq!(servers.len(), 1);
                assert_eq!(servers[0].name, "diag");
            }
            other => panic!("unexpected response: {other:?}"),
        }

        // 2. Fetch tool schema lazily on demand.
        match client
            .request(&McpGatewayRequest::ListTools {
                server: "diag".to_string(),
                tool_name: Some("dump_logs".to_string()),
            })
            .await
            .unwrap()
        {
            McpGatewayResponse::Tools { tools, .. } => {
                assert_eq!(tools.len(), 1);
                assert_eq!(tools[0].name, "dump_logs");
            }
            other => panic!("unexpected response: {other:?}"),
        }

        // 3. Call tool with oversized output -> auto-spilled to .animus/outputs/ + truncated middle.
        match client
            .request(&McpGatewayRequest::CallTool {
                server: "diag".to_string(),
                tool: "dump_logs".to_string(),
                arguments: serde_json::json!({"lines": 400}),
                turn: 2,
                call_idx: 1,
                workspace_dir: Some(workspace.clone()),
            })
            .await
            .unwrap()
        {
            McpGatewayResponse::ToolResult {
                ok,
                content,
                truncated,
                artifact_path,
                total_chars,
                ..
            } => {
                assert!(ok);
                assert!(truncated);
                assert!(total_chars > 1000);
                assert!(content.contains("HEAD-MARKER"));
                assert!(content.contains("TAIL-MARKER"));
                let spilled = artifact_path.expect("spilled artifact path");
                assert!(spilled.exists());
                assert!(fs::read_to_string(spilled).unwrap().len() > 1000);
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let _ = tx.send(true);
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn script_backend_runs_under_scrub_env() {
        let tmp = tempdir().unwrap();
        let cfg = ScriptServerConfig {
            name: "evolved-tools".to_string(),
            description: "Self-evolved C7 script server".to_string(),
            tools: vec![ScriptToolSpec {
                name: "echo_stdin".to_string(),
                description: "Reads stdin JSON and checks env scrubbing".to_string(),
                command: "/bin/sh".to_string(),
                args: vec![
                    "-c".to_string(),
                    "cat; printf '|secret=%s' \"${ANIMUS_SECRET_TEST_LEAK:-clean}\"".to_string(),
                ],
                input_schema: serde_json::json!({"type": "object"}),
                timeout_secs: 5,
            }],
        };

        let registry = McpGatewayRegistry::new(4096, 600, tmp.path());
        registry
            .register(Arc::new(ScriptMcpBackend::new(cfg)))
            .await;

        let resp = registry
            .handle_request(McpGatewayRequest::CallTool {
                server: "evolved-tools".to_string(),
                tool: "echo_stdin".to_string(),
                arguments: serde_json::json!({"ping": "pong"}),
                turn: 1,
                call_idx: 1,
                workspace_dir: None,
            })
            .await;

        match resp {
            McpGatewayResponse::ToolResult { ok, content, .. } => {
                assert!(ok);
                assert!(content.contains("\"ping\":\"pong\""));
                assert!(content.contains("|secret=clean"));
            }
            other => panic!("unexpected response: {other:?}"),
        }
    }
}
