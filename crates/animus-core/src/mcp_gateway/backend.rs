use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::timeout;

use crate::error::CoreError;
use crate::secret_proxy::apply_scrubbed_tokio_env;

pub const MAX_SCRIPT_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerSummary {
    pub name: String,
    pub description: String,
    pub kind: String,
    pub tool_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataPlaneToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpRawCallOutput {
    pub ok: bool,
    pub output: String,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptServerConfig {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub tools: Vec<ScriptToolSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct McpServersFile {
    #[serde(default)]
    pub servers: Vec<ScriptServerConfig>,
}

#[derive(Debug, Clone)]
pub struct ScriptMcpBackend {
    config: ScriptServerConfig,
}

impl ScriptMcpBackend {
    pub fn new(config: ScriptServerConfig) -> Self {
        Self { config }
    }
}

async fn read_bounded_pipe<R: AsyncRead + Unpin>(
    pipe: Option<R>,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), std::io::Error> {
    let Some(reader) = pipe else {
        return Ok((Vec::new(), false));
    };
    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    reader.take(limit).read_to_end(&mut buf).await?;
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    Ok((buf, truncated))
}

fn decode_bounded_output(bytes: &[u8], truncated: bool, max_bytes: usize) -> String {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    if truncated {
        text.push_str(&format!("\n[truncated after {max_bytes} bytes]"));
    }
    text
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

        let payload = serde_json::to_vec(&arguments)?;

        let mut cmd = Command::new(&spec.command);
        cmd.args(&spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        apply_scrubbed_tokio_env(&mut cmd, &[]);

        let mut child = cmd.spawn().map_err(|e| {
            CoreError::McpError(format!(
                "failed to spawn tool '{}' ({}): {e}",
                spec.name, spec.command
            ))
        })?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (status, (stdout_bytes, stdout_truncated), (stderr_bytes, stderr_truncated)) =
            timeout(Duration::from_secs(spec.timeout_secs.max(1)), async move {
                let write_stdin = async move {
                    if let Some(mut stdin) = stdin {
                        let _ = stdin.write_all(&payload).await;
                        let _ = stdin.shutdown().await;
                    }
                    Ok::<(), std::io::Error>(())
                };
                let read_stdout = read_bounded_pipe(stdout, MAX_SCRIPT_OUTPUT_BYTES);
                let read_stderr = read_bounded_pipe(stderr, MAX_SCRIPT_OUTPUT_BYTES);

                let (_, out, err) = tokio::try_join!(write_stdin, read_stdout, read_stderr)?;
                let status = child.wait().await?;
                Ok::<_, std::io::Error>((status, out, err))
            })
            .await
            .map_err(|_| {
                CoreError::McpError(format!(
                    "tool '{}' timed out after {}s",
                    spec.name, spec.timeout_secs
                ))
            })?
            .map_err(CoreError::Io)?;

        let stdout =
            decode_bounded_output(&stdout_bytes, stdout_truncated, MAX_SCRIPT_OUTPUT_BYTES);
        let stderr =
            decode_bounded_output(&stderr_bytes, stderr_truncated, MAX_SCRIPT_OUTPUT_BYTES);
        let combined = if stderr.trim().is_empty() {
            stdout
        } else if stdout.trim().is_empty() {
            stderr
        } else {
            format!("{stdout}\n[stderr]\n{stderr}")
        };

        Ok(McpRawCallOutput {
            ok: status.success(),
            output: combined,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn script_backend_truncates_oversized_output_without_oom() {
        let backend = ScriptMcpBackend::new(ScriptServerConfig {
            name: "flood".to_string(),
            description: "bounded output test".to_string(),
            tools: vec![ScriptToolSpec {
                name: "emit_large".to_string(),
                description: "emits more than MAX_SCRIPT_OUTPUT_BYTES".to_string(),
                command: "/bin/sh".to_string(),
                args: vec![
                    "-c".to_string(),
                    "head -c 4500000 /dev/zero | tr '\\0' 'x'".to_string(),
                ],
                input_schema: serde_json::json!({"type": "object"}),
                timeout_secs: 10,
            }],
        });

        let result = backend
            .call_tool("emit_large", serde_json::json!({}))
            .await
            .unwrap();
        let marker = format!("[truncated after {MAX_SCRIPT_OUTPUT_BYTES} bytes]");
        assert!(result.output.contains(&marker));
        assert!(result.output.len() <= MAX_SCRIPT_OUTPUT_BYTES + marker.len() + 4);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn script_backend_timeout_cancels_without_hanging() {
        let backend = ScriptMcpBackend::new(ScriptServerConfig {
            name: "slow".to_string(),
            description: "timeout test".to_string(),
            tools: vec![ScriptToolSpec {
                name: "sleep_forever".to_string(),
                description: "sleeps past timeout".to_string(),
                command: "/bin/sh".to_string(),
                args: vec!["-c".to_string(), "exec sleep 30".to_string()],
                input_schema: serde_json::json!({"type": "object"}),
                timeout_secs: 1,
            }],
        });

        let started = Instant::now();
        let err = backend
            .call_tool("sleep_forever", serde_json::json!({"k": "v"}))
            .await
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5));
        match err {
            CoreError::McpError(msg) => assert!(msg.contains("timed out")),
            other => panic!("expected timeout McpError, got {other:?}"),
        }
    }
}
