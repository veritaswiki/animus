use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{watch, Semaphore};
use tokio::time::timeout;

use crate::error::CoreError;
use crate::fs_util::{
    resolve_owner_uid, set_permissions_mode, DIR_MODE_PRIVATE, FILE_MODE_PRIVATE,
};

use super::registry::{McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse};

#[cfg(unix)]
pub const MAX_CONCURRENT_MCP_UDS_CONNECTIONS: usize = 64;

#[cfg(unix)]
pub const MAX_MCP_UDS_LINE_BYTES: usize = 2 * 1024 * 1024;

#[cfg(unix)]
const UDS_CONNECTION_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(unix)]
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(50);

#[cfg(unix)]
struct SocketCleanupGuard {
    socket_path: PathBuf,
}

#[cfg(unix)]
impl Drop for SocketCleanupGuard {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_file(&self.socket_path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "animus mcp uds socket cleanup failed for '{}': {err}",
                    self.socket_path.display()
                );
            }
        }
    }
}

#[cfg(unix)]
fn check_peer_uid(peer_uid: u32, expected_uid: u32) -> Result<(), CoreError> {
    if peer_uid != expected_uid {
        return Err(CoreError::Unauthorized(format!(
            "UDS peer uid {peer_uid} does not match owner uid {expected_uid}"
        )));
    }
    Ok(())
}

#[cfg(unix)]
fn verify_stream_peer_uid(
    stream: &tokio::net::UnixStream,
    expected_uid: u32,
) -> Result<(), CoreError> {
    let cred = stream.peer_cred()?;
    check_peer_uid(cred.uid(), expected_uid)
}

#[cfg(unix)]
async fn read_line_limited<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut String,
    max_bytes: usize,
) -> Result<usize, CoreError> {
    buf.clear();
    let mut raw = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    let read_bytes = (&mut *reader)
        .take(limit)
        .read_until(b'\n', &mut raw)
        .await?;
    if read_bytes > max_bytes {
        return Err(CoreError::McpError(format!(
            "MCP UDS frame exceeded maximum size of {max_bytes} bytes"
        )));
    }
    let decoded = String::from_utf8(raw)
        .map_err(|e| CoreError::McpError(format!("MCP UDS frame is not valid UTF-8: {e}")))?;
    buf.push_str(&decoded);
    Ok(read_bytes)
}

#[cfg(unix)]
pub struct McpUdsServer {
    socket_path: PathBuf,
    listener: tokio::net::UnixListener,
    registry: Arc<McpGatewayRegistry>,
    expected_uid: u32,
}

#[cfg(unix)]
impl McpUdsServer {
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
        let expected_uid = resolve_owner_uid(&socket_path)?;
        Ok(Self {
            socket_path,
            listener,
            registry,
            expected_uid,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub async fn serve_until(
        self,
        mut shutdown_rx: watch::Receiver<bool>,
    ) -> Result<(), CoreError> {
        let _cleanup = SocketCleanupGuard {
            socket_path: self.socket_path,
        };
        let permits = Arc::new(Semaphore::new(MAX_CONCURRENT_MCP_UDS_CONNECTIONS));

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    let (stream, _) = match accept_res {
                        Ok(conn) => conn,
                        Err(err) => {
                            eprintln!("animus mcp uds accept error: {err}");
                            tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                            continue;
                        }
                    };
                    if let Err(err) = verify_stream_peer_uid(&stream, self.expected_uid) {
                        eprintln!("animus mcp uds peer rejected: {err}");
                        continue;
                    }
                    let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                        continue;
                    };
                    let reg = Arc::clone(&self.registry);
                    tokio::spawn(async move {
                        let _permit = permit;
                        let _ = handle_uds_connection(stream, reg).await;
                    });
                }
            }
        }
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

    loop {
        let read_res = timeout(
            UDS_CONNECTION_IDLE_TIMEOUT,
            read_line_limited(&mut reader, &mut line, MAX_MCP_UDS_LINE_BYTES),
        )
        .await;
        let read_bytes = match read_res {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => n,
            Ok(Err(err)) => return Err(err),
            Err(_) => {
                return Err(CoreError::McpError(format!(
                    "MCP UDS connection idle timeout after {}s",
                    UDS_CONNECTION_IDLE_TIMEOUT.as_secs()
                )));
            }
        };
        if read_bytes == 0 {
            break;
        }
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

#[cfg(unix)]
#[derive(Debug, Clone)]
pub struct McpUdsClient {
    socket_path: PathBuf,
    timeout_duration: Duration,
}

#[cfg(unix)]
impl McpUdsClient {
    pub fn new(socket_path: impl AsRef<Path>) -> Self {
        Self {
            socket_path: socket_path.as_ref().to_path_buf(),
            timeout_duration: Duration::from_secs(5),
        }
    }

    pub fn with_timeout(mut self, duration: Duration) -> Self {
        self.timeout_duration = duration;
        self
    }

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
            let read_bytes =
                read_line_limited(&mut reader, &mut line, MAX_MCP_UDS_LINE_BYTES).await?;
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
#[cfg(unix)]
mod tests {
    use tokio::net::{UnixListener, UnixStream};

    use super::*;

    #[tokio::test]
    async fn uds_server_rejects_oversized_request_line() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = tmp.path().join("run/animus-mcp.sock");
        let registry = Arc::new(McpGatewayRegistry::new(
            256,
            60,
            tmp.path().join("artifacts"),
        ));
        let server = McpUdsServer::bind(&sock_path, Arc::clone(&registry)).unwrap();
        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(async move { server.serve_until(rx).await });

        let stream = UnixStream::connect(&sock_path).await.unwrap();
        let (read_half, mut write_half) = stream.into_split();
        let mut oversized = vec![b'a'; MAX_MCP_UDS_LINE_BYTES + 128];
        oversized.push(b'\n');
        let _ = write_half.write_all(&oversized).await;
        let _ = write_half.flush().await;

        let mut reader = BufReader::new(read_half);
        let mut resp_line = String::new();
        let n = reader.read_line(&mut resp_line).await.unwrap();
        assert_eq!(n, 0);

        let _ = tx.send(true);
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn uds_client_rejects_oversized_response_line() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = tmp.path().join("oversized-resp.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut req_line = String::new();
            let _ = reader.read_line(&mut req_line).await;
            let mut oversized = vec![b'b'; MAX_MCP_UDS_LINE_BYTES + 128];
            oversized.push(b'\n');
            let _ = write_half.write_all(&oversized).await;
            let _ = write_half.flush().await;
        });

        let err = McpUdsClient::new(&sock_path)
            .with_timeout(Duration::from_secs(5))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match err {
            CoreError::McpError(msg) => assert!(msg.contains("exceeded maximum size")),
            other => panic!("expected oversized frame McpError, got {other:?}"),
        }
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn uds_peer_cred_accepts_owner_uid_and_rejects_foreign_uid() {
        let (a, _b) = UnixStream::pair().unwrap();
        let own_uid = a.peer_cred().unwrap().uid();
        verify_stream_peer_uid(&a, own_uid).unwrap();

        let foreign_uid = own_uid.wrapping_add(1);
        let err = verify_stream_peer_uid(&a, foreign_uid).unwrap_err();
        assert!(matches!(err, CoreError::Unauthorized(_)));
    }
}
