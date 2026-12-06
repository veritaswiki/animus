use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;
use tokio::time::timeout;

use crate::error::CoreError;
use crate::fs_util::{set_permissions_mode, DIR_MODE_PRIVATE, FILE_MODE_PRIVATE};

use super::registry::{McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse};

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
