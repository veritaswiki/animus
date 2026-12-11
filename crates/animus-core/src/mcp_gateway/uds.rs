use std::fs;
use std::io::ErrorKind;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{watch, Semaphore};
use tokio::time::timeout;

use crate::error::CoreError;
use crate::fs_util::{
    resolve_owner_uid, set_permissions_mode, DIR_MODE_PRIVATE, FILE_MODE_PRIVATE,
};

use super::registry::{McpGatewayRegistry, McpGatewayRequest, McpGatewayResponse};

pub const MAX_CONCURRENT_MCP_UDS_CONNECTIONS: usize = 64;

pub const MAX_MCP_UDS_LINE_BYTES: usize = 2 * 1024 * 1024;

const UDS_CONNECTION_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

const UDS_CONNECTION_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(50);

fn remove_socket_file(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

struct SocketCleanupGuard {
    socket_path: PathBuf,
}

impl Drop for SocketCleanupGuard {
    fn drop(&mut self) {
        if let Err(err) = remove_socket_file(&self.socket_path) {
            eprintln!(
                "animus mcp uds socket cleanup failed for '{}': {err}",
                self.socket_path.display()
            );
        }
    }
}

fn check_peer_uid(peer_uid: u32, expected_uid: u32) -> Result<(), CoreError> {
    if peer_uid != expected_uid {
        return Err(CoreError::Unauthorized(format!(
            "UDS peer uid {peer_uid} does not match owner uid {expected_uid}"
        )));
    }
    Ok(())
}

fn verify_stream_peer_uid(stream: &UnixStream, expected_uid: u32) -> Result<(), CoreError> {
    let cred = stream.peer_cred()?;
    check_peer_uid(cred.uid(), expected_uid)
}

async fn read_line_limited<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut String,
    max_bytes: usize,
) -> Result<usize, CoreError> {
    let mut raw = mem::take(buf).into_bytes();
    raw.clear();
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
    *buf = String::from_utf8(raw)
        .map_err(|e| CoreError::McpError(format!("MCP UDS frame is not valid UTF-8: {e}")))?;
    Ok(read_bytes)
}

async fn write_json_line<W, T>(writer: &mut W, value: &T) -> Result<(), CoreError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut payload = serde_json::to_vec(value)?;
    payload.push(b'\n');
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

fn spawn_uds_connection(
    stream: UnixStream,
    expected_uid: u32,
    permits: &Arc<Semaphore>,
    registry: &Arc<McpGatewayRegistry>,
) {
    if let Err(err) = verify_stream_peer_uid(&stream, expected_uid) {
        eprintln!("animus mcp uds peer rejected: {err}");
        return;
    }
    let Ok(permit) = Arc::clone(permits).try_acquire_owned() else {
        return;
    };
    let reg = Arc::clone(registry);
    tokio::spawn(async move {
        let _permit = permit;
        let _ = handle_uds_connection(stream, reg).await;
    });
}

pub struct McpUdsServer {
    socket_path: PathBuf,
    listener: UnixListener,
    registry: Arc<McpGatewayRegistry>,
    expected_uid: u32,
}

impl McpUdsServer {
    pub fn bind(
        socket_path: impl AsRef<Path>,
        registry: Arc<McpGatewayRegistry>,
    ) -> Result<Self, CoreError> {
        let socket_path = socket_path.as_ref().to_path_buf();
        if let Some(parent) = socket_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
            set_permissions_mode(parent, DIR_MODE_PRIVATE)?;
        }
        remove_socket_file(&socket_path)?;
        let listener = UnixListener::bind(&socket_path)?;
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

        while !*shutdown_rx.borrow() {
            tokio::select! {
                biased;
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    match accept_res {
                        Ok((stream, _)) => {
                            spawn_uds_connection(
                                stream,
                                self.expected_uid,
                                &permits,
                                &self.registry,
                            );
                        }
                        Err(err) => {
                            eprintln!("animus mcp uds accept error: {err}");
                            tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

async fn handle_uds_connection(
    stream: UnixStream,
    registry: Arc<McpGatewayRegistry>,
) -> Result<(), CoreError> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();

    loop {
        match timeout(
            UDS_CONNECTION_IDLE_TIMEOUT,
            read_line_limited(&mut reader, &mut line, MAX_MCP_UDS_LINE_BYTES),
        )
        .await
        {
            Ok(Ok(0)) => break,
            Ok(Ok(_)) => {}
            Ok(Err(err)) => return Err(err),
            Err(_) => {
                return Err(CoreError::McpError(format!(
                    "MCP UDS connection idle timeout after {}s",
                    UDS_CONNECTION_IDLE_TIMEOUT.as_secs()
                )));
            }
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
            timeout(
                UDS_CONNECTION_WRITE_TIMEOUT,
                write_json_line(&mut write_half, &response),
            )
            .await
            .map_err(|_| {
                CoreError::McpError(format!(
                    "MCP UDS connection write timeout after {}s",
                    UDS_CONNECTION_WRITE_TIMEOUT.as_secs()
                ))
            })??;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct McpUdsClient {
    socket_path: PathBuf,
    timeout_duration: Duration,
}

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
            let stream = UnixStream::connect(&self.socket_path).await.map_err(|e| {
                CoreError::McpError(format!(
                    "cannot connect to Data-Plane MCP socket '{}': {e}",
                    self.socket_path.display()
                ))
            })?;
            let (read_half, mut write_half) = stream.into_split();
            write_json_line(&mut write_half, req).await?;

            let mut reader = BufReader::new(read_half);
            let mut line = String::new();
            if read_line_limited(&mut reader, &mut line, MAX_MCP_UDS_LINE_BYTES).await? == 0 {
                return Err(CoreError::McpError(
                    "MCP gateway closed UDS connection without response".to_string(),
                ));
            }
            Ok(serde_json::from_str(line.trim())?)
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
    use std::os::unix::fs::PermissionsExt;

    use tokio::net::{UnixListener, UnixStream};
    use tokio::sync::oneshot;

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

    #[tokio::test]
    async fn read_line_limited_enforces_exact_boundary_and_rejects_invalid_utf8() {
        let mut buf = String::from("stale");

        let mut empty = BufReader::new(&b""[..]);
        assert_eq!(read_line_limited(&mut empty, &mut buf, 8).await.unwrap(), 0);
        assert!(buf.is_empty());

        let mut exact = BufReader::new(&b"abcd\n"[..]);
        assert_eq!(read_line_limited(&mut exact, &mut buf, 5).await.unwrap(), 5);
        assert_eq!(buf, "abcd\n");
        assert_eq!(read_line_limited(&mut exact, &mut buf, 5).await.unwrap(), 0);
        assert!(buf.is_empty());

        let mut exact_no_nl = BufReader::new(&b"abcde"[..]);
        assert_eq!(
            read_line_limited(&mut exact_no_nl, &mut buf, 5)
                .await
                .unwrap(),
            5
        );
        assert_eq!(buf, "abcde");

        let mut over = BufReader::new(&b"abcde\n"[..]);
        let over_err = read_line_limited(&mut over, &mut buf, 5).await.unwrap_err();
        match over_err {
            CoreError::McpError(msg) => assert!(msg.contains("exceeded maximum size")),
            other => panic!("expected oversized frame McpError, got {other:?}"),
        }

        let invalid: &[u8] = &[0xff, 0xfe, b'\n'];
        let mut bad_utf8 = BufReader::new(invalid);
        let utf8_err = read_line_limited(&mut bad_utf8, &mut buf, 16)
            .await
            .unwrap_err();
        match utf8_err {
            CoreError::McpError(msg) => assert!(msg.contains("not valid UTF-8")),
            other => panic!("expected invalid UTF-8 McpError, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn uds_server_handles_malformed_json_blank_lines_and_pipelined_requests() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = tmp.path().join("run/pipeline.sock");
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
        let valid_req = serde_json::to_string(&McpGatewayRequest::Health).unwrap();
        let payload = format!("\n   \n\t\n{{not-valid-json\n{valid_req}\n");
        write_half.write_all(payload.as_bytes()).await.unwrap();
        write_half.flush().await.unwrap();

        let mut reader = BufReader::new(read_half);
        let mut line = String::new();

        let n1 = reader.read_line(&mut line).await.unwrap();
        assert!(n1 > 0);
        let resp1: McpGatewayResponse = serde_json::from_str(line.trim()).unwrap();
        match resp1 {
            McpGatewayResponse::Error { code, .. } => assert_eq!(code, "INVALID_REQUEST"),
            other => panic!("expected INVALID_REQUEST error, got {other:?}"),
        }

        line.clear();
        let n2 = reader.read_line(&mut line).await.unwrap();
        assert!(n2 > 0);
        let resp2: McpGatewayResponse = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(
            resp2,
            McpGatewayResponse::Health {
                registered_servers: 0,
                truncate_chars: 256,
                idle_ttl_secs: 60,
            }
        );

        let _ = tx.send(true);
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn uds_server_cleans_up_socket_on_shutdown_and_rebinds_stale_socket() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_dir = tmp.path().join("run");
        fs::create_dir_all(&sock_dir).unwrap();
        let sock_path = sock_dir.join("stale.sock");
        fs::write(&sock_path, b"stale").unwrap();

        let registry = Arc::new(McpGatewayRegistry::new(
            128,
            30,
            tmp.path().join("artifacts"),
        ));
        let server = McpUdsServer::bind(&sock_path, Arc::clone(&registry)).unwrap();
        assert_eq!(server.socket_path(), sock_path.as_path());
        assert_eq!(
            fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777,
            FILE_MODE_PRIVATE
        );
        assert_eq!(
            fs::metadata(&sock_dir).unwrap().permissions().mode() & 0o777,
            DIR_MODE_PRIVATE
        );

        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(async move { server.serve_until(rx).await });

        let resp = McpUdsClient::new(&sock_path)
            .with_timeout(Duration::from_secs(2))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap();
        assert_eq!(
            resp,
            McpGatewayResponse::Health {
                registered_servers: 0,
                truncate_chars: 128,
                idle_ttl_secs: 30,
            }
        );

        let _ = tx.send(true);
        handle.await.unwrap().unwrap();
        assert!(!sock_path.exists());
    }

    #[tokio::test]
    async fn uds_client_handles_missing_socket_early_eof_and_timeout() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();

        let missing_err = McpUdsClient::new(tmp.path().join("missing.sock"))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match missing_err {
            CoreError::McpError(msg) => assert!(msg.contains("cannot connect")),
            other => panic!("expected missing socket McpError, got {other:?}"),
        }

        let eof_sock = tmp.path().join("eof.sock");
        let eof_listener = UnixListener::bind(&eof_sock).unwrap();
        let eof_task = tokio::spawn(async move {
            let (stream, _) = eof_listener.accept().await.unwrap();
            let (read_half, _write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut req_line = String::new();
            let _ = reader.read_line(&mut req_line).await;
        });

        let eof_err = McpUdsClient::new(&eof_sock)
            .with_timeout(Duration::from_secs(2))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match eof_err {
            CoreError::McpError(msg) => assert!(msg.contains("without response")),
            other => panic!("expected early EOF McpError, got {other:?}"),
        }
        eof_task.await.unwrap();

        let stall_sock = tmp.path().join("stall.sock");
        let stall_listener = UnixListener::bind(&stall_sock).unwrap();
        let (release_tx, release_rx) = oneshot::channel::<()>();
        let stall_task = tokio::spawn(async move {
            let (_stream, _) = stall_listener.accept().await.unwrap();
            let _ = release_rx.await;
        });

        let timeout_err = McpUdsClient::new(&stall_sock)
            .with_timeout(Duration::from_millis(50))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match timeout_err {
            CoreError::McpError(msg) => assert!(msg.contains("timed out")),
            other => panic!("expected timeout McpError, got {other:?}"),
        }
        let _ = release_tx.send(());
        stall_task.await.unwrap();
    }

    #[tokio::test]
    async fn check_peer_uid_boundary_values() {
        check_peer_uid(0, 0).unwrap();
        check_peer_uid(u32::MAX, u32::MAX).unwrap();
        check_peer_uid(1000, 1000).unwrap();

        assert!(matches!(
            check_peer_uid(0, 1),
            Err(CoreError::Unauthorized(_))
        ));
        assert!(matches!(
            check_peer_uid(1, 0),
            Err(CoreError::Unauthorized(_))
        ));
        assert!(matches!(
            check_peer_uid(u32::MAX, 0),
            Err(CoreError::Unauthorized(_))
        ));
        assert!(matches!(
            check_peer_uid(0, u32::MAX),
            Err(CoreError::Unauthorized(_))
        ));
        assert!(matches!(
            check_peer_uid(u32::MAX - 1, u32::MAX),
            Err(CoreError::Unauthorized(_))
        ));
    }

    #[tokio::test]
    async fn uds_client_rejects_invalid_utf8_response() {
        let tmp = tempfile::Builder::new()
            .prefix("mg")
            .tempdir_in("/tmp")
            .unwrap();
        let sock_path = tmp.path().join("bad-utf8.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut req_line = String::new();
            let _ = reader.read_line(&mut req_line).await;
            let _ = write_half.write_all(&[0xff, 0xfe, b'\n']).await;
            let _ = write_half.flush().await;
        });

        let err = McpUdsClient::new(&sock_path)
            .with_timeout(Duration::from_secs(2))
            .request(&McpGatewayRequest::Health)
            .await
            .unwrap_err();
        match err {
            CoreError::McpError(msg) => assert!(msg.contains("not valid UTF-8")),
            other => panic!("expected invalid UTF-8 McpError, got {other:?}"),
        }
        server_task.await.unwrap();
    }
}
