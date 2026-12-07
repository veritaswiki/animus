#[cfg(any(test, feature = "test-support"))]
use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex as StdMutex; // ASYNC-SYNC-OK: test-support mock only, lock dropped before await

use async_trait::async_trait;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, Mutex};

use crate::config::{assert_no_agent_flag, AcpProcessConfig};
use crate::error::AcpError;

/// Injectable async NDJSON JSON-RPC 2.0 transport for [`crate::AcpClient`].
#[async_trait]
pub trait AcpTransport: Send + Sync {
    /// Sends a single JSON-RPC 2.0 message frame (request, response, or notification).
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError>;

    /// Receives the next JSON-RPC 2.0 message frame, or `Ok(None)` on clean EOF.
    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError>;

    /// Closes the transport and cleans up any underlying subprocess resources.
    async fn close(&self) -> Result<(), AcpError>;

    /// Returns `true` while the transport appears open and ready for I/O.
    fn is_alive(&self) -> bool;
}

/// Factory creating fresh [`AcpTransport`] instances (used by [`crate::AcpWarmPool`]).
#[async_trait]
pub trait AcpTransportFactory: Send + Sync {
    async fn create(&self, config: &AcpProcessConfig) -> Result<Arc<dyn AcpTransport>, AcpError>;
}

/// Bounded channel capacity for ACP subprocess stdout frames (propagates OS pipe backpressure).
pub const ACP_STDOUT_CHANNEL_CAPACITY: usize = 256;

/// Maximum NDJSON frame size read from an ACP subprocess stdout pipe (4 MiB) to prevent OOM DoS.
pub const MAX_ACP_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Maximum stderr line size drained from an ACP subprocess (64 KiB).
const MAX_ACP_STDERR_LINE_BYTES: usize = 64 * 1024;

/// Reads a single newline-delimited UTF-8 frame from `reader` with a hard upper bound of
/// `max_bytes`, preventing unbounded memory growth on runaway/malicious subprocess output.
pub(crate) async fn read_bounded_line<R>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, AcpError>
where
    R: AsyncBufRead + Unpin,
{
    let mut buf = Vec::new();
    let limit = max_bytes.saturating_add(1) as u64;
    let n = reader
        .take(limit)
        .read_until(b'\n', &mut buf)
        .await
        .map_err(|err| AcpError::Transport(format!("ACP stdout read error: {err}")))?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(AcpError::Transport(format!(
            "ACP frame exceeded maximum size of {max_bytes} bytes"
        )));
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|err| AcpError::Transport(format!("ACP stdout invalid UTF-8: {err}")))
}

/// Real subprocess stdio transport launching `agy acp --stdio ...`.
pub struct StdioAcpTransport {
    stdin: Mutex<Option<ChildStdin>>,
    incoming_rx: Mutex<mpsc::Receiver<Result<serde_json::Value, AcpError>>>,
    child: Mutex<Option<Child>>,
    alive: Arc<AtomicBool>,
}

impl StdioAcpTransport {
    /// Spawns a real isolated ACP child process from a validated [`AcpProcessConfig`].
    pub fn spawn(config: &AcpProcessConfig) -> Result<Self, AcpError> {
        let args = config.build_args()?;
        // Redundant belt-and-suspenders guard directly adjacent to process spawn.
        assert_no_agent_flag(&args)?;

        let env_map = config.build_env();
        let mut cmd = Command::new(&config.binary);
        cmd.args(&args)
            .env_clear()
            .envs(env_map)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(dir) = &config.working_dir {
            cmd.current_dir(dir);
        }

        let mut child = cmd.spawn().map_err(|err| {
            AcpError::Transport(format!("failed to spawn '{}': {err}", config.binary))
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AcpError::Transport("child stdin unavailable".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AcpError::Transport("child stdout unavailable".to_string()))?;
        let stderr = child.stderr.take();

        let alive = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::channel(ACP_STDOUT_CHANNEL_CAPACITY);

        // Drain stdout NDJSON lines into bounded channel (backpressure propagates to child pipe).
        let alive_stdout = Arc::clone(&alive);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_bounded_line(&mut reader, MAX_ACP_FRAME_BYTES).await {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<serde_json::Value>(trimmed) {
                            Ok(val) => {
                                if tx.send(Ok(val)).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "ignoring malformed ACP stdout line");
                            }
                        }
                    }
                    Ok(None) => {
                        alive_stdout.store(false, Ordering::SeqCst);
                        break;
                    }
                    Err(err) => {
                        alive_stdout.store(false, Ordering::SeqCst);
                        let _ = tx.send(Err(err)).await;
                        break;
                    }
                }
            }
        });

        // Drain stderr so the child never blocks on a full pipe buffer (bounded per line).
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr);
                while let Ok(Some(line)) =
                    read_bounded_line(&mut reader, MAX_ACP_STDERR_LINE_BYTES).await
                {
                    if !line.trim().is_empty() {
                        tracing::debug!(target: "animus_acp::stderr", "{line}");
                    }
                }
            });
        }

        Ok(Self {
            stdin: Mutex::new(Some(stdin)),
            incoming_rx: Mutex::new(rx),
            child: Mutex::new(Some(child)),
            alive,
        })
    }
}

#[async_trait]
impl AcpTransport for StdioAcpTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        if !self.is_alive() {
            return Err(AcpError::Closed);
        }
        let mut encoded = serde_json::to_string(message)?;
        encoded.push('\n');

        let mut stdin_guard = self.stdin.lock().await;
        let stdin = stdin_guard.as_mut().ok_or(AcpError::Closed)?;
        stdin
            .write_all(encoded.as_bytes())
            .await
            .map_err(|err| AcpError::Transport(format!("ACP stdin write failed: {err}")))?;
        stdin
            .flush()
            .await
            .map_err(|err| AcpError::Transport(format!("ACP stdin flush failed: {err}")))?;
        Ok(())
    }

    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError> {
        let mut rx = self.incoming_rx.lock().await;
        match rx.recv().await {
            Some(Ok(val)) => Ok(Some(val)),
            Some(Err(err)) => Err(err),
            None => Ok(None),
        }
    }

    async fn close(&self) -> Result<(), AcpError> {
        self.alive.store(false, Ordering::SeqCst);
        {
            let mut stdin_guard = self.stdin.lock().await;
            stdin_guard.take();
        }
        let mut child_guard = self.child.lock().await;
        if let Some(mut child) = child_guard.take() {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
        Ok(())
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

/// Default [`AcpTransportFactory`] spawning real [`StdioAcpTransport`] subprocesses.
#[derive(Debug, Default, Clone, Copy)]
pub struct StdioTransportFactory;

#[async_trait]
impl AcpTransportFactory for StdioTransportFactory {
    async fn create(&self, config: &AcpProcessConfig) -> Result<Arc<dyn AcpTransport>, AcpError> {
        let transport = StdioAcpTransport::spawn(config)?;
        Ok(Arc::new(transport))
    }
}

/// Callback type for [`MockAcpTransport`] scripted responses.
///
/// Given an outbound JSON-RPC message sent by the client, returns zero or more inbound
/// frames (e.g. streaming `session/update` notifications followed by the JSON-RPC response).
#[cfg(any(test, feature = "test-support"))]
pub type MockResponder =
    Arc<dyn Fn(&serde_json::Value) -> Vec<serde_json::Value> + Send + Sync + 'static>;

/// Deterministic in-memory [`AcpTransport`] for unit and end-to-end tests.
#[cfg(any(test, feature = "test-support"))]
pub struct MockAcpTransport {
    sent: StdMutex<Vec<serde_json::Value>>,
    scripted_queue: StdMutex<VecDeque<Vec<serde_json::Value>>>,
    responder: StdMutex<Option<MockResponder>>,
    incoming_tx: StdMutex<Option<mpsc::UnboundedSender<serde_json::Value>>>,
    incoming_rx: Mutex<mpsc::UnboundedReceiver<serde_json::Value>>,
    alive: AtomicBool,
}

#[cfg(any(test, feature = "test-support"))]
impl Default for MockAcpTransport {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl MockAcpTransport {
    /// Creates an empty deterministic mock transport.
    pub fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            sent: StdMutex::new(Vec::new()),
            scripted_queue: StdMutex::new(VecDeque::new()),
            responder: StdMutex::new(None),
            incoming_tx: StdMutex::new(Some(tx)),
            incoming_rx: Mutex::new(rx),
            alive: AtomicBool::new(true),
        }
    }

    /// Creates a mock transport preloaded with a standard `agy acp --process-per-session`
    /// responder handling `initialize`, `session/new`, `session/prompt`, and `session/cancel`.
    pub fn standard_antigravity_mock() -> Arc<Self> {
        let mock = Arc::new(Self::new());
        mock.set_responder(|msg| {
            let id = msg.get("id").cloned();
            let method = msg
                .get("method")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();

            match method {
                "initialize" => vec![serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id.unwrap_or(serde_json::json!(1)),
                    "result": {
                        "protocolVersion": 1,
                        "agentInfo": {
                            "name": "Antigravity ACP Server",
                            "version": "1.5.22-mock"
                        },
                        "agentCapabilities": {
                            "loadSession": true,
                            "mcpCapabilities": { "http": true },
                            "promptCapabilities": { "image": true, "audio": false, "embeddedContext": true },
                            "sessionCapabilities": { "resume": {}, "close": {}, "load": {}, "list": {} },
                            "_meta": {
                                "antigravity": {
                                    "tier": true,
                                    "systemPrompt": { "append": true }
                                }
                            }
                        },
                        "authMethods": []
                    }
                })],
                "session/new" => vec![serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id.unwrap_or(serde_json::json!(2)),
                    "result": {
                        "sessionId": "acp-sess-mock-001"
                    }
                })],
                "session/prompt" => {
                    let session_id = msg
                        .get("params")
                        .and_then(|p| p.get("sessionId"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("acp-sess-mock-001");
                    let prompt_text = msg
                        .get("params")
                        .and_then(|p| p.get("prompt"))
                        .and_then(serde_json::Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|b| b.get("text"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("ok");

                    vec![
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": session_id,
                                "update": {
                                    "sessionUpdate": "agent_thought_chunk",
                                    "content": { "type": "text", "text": "Analyzing request..." }
                                }
                            }
                        }),
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": session_id,
                                "update": {
                                    "sessionUpdate": "tool_call",
                                    "toolCallId": "tc-ui-1",
                                    "name": "animus_render_ui",
                                    "status": "in_progress",
                                    "rawInput": { "mode": "card_schema" }
                                }
                            }
                        }),
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": session_id,
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": format!("Handled: {prompt_text}") }
                                }
                            }
                        }),
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": session_id,
                                "update": {
                                    "sessionUpdate": "usage_update",
                                    "used": 1200,
                                    "size": 1_000_000,
                                    "inputTokens": 1200,
                                    "outputTokens": 180,
                                    "cacheReadTokens": 900
                                }
                            }
                        }),
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap_or(serde_json::json!(3)),
                            "result": {
                                "stopReason": "end_turn"
                            }
                        }),
                    ]
                }
                "session/cancel" => id
                    .map(|req_id| {
                        vec![serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": { "cancelled": true }
                        })]
                    })
                    .unwrap_or_default(),
                _ => id
                    .map(|req_id| {
                        vec![serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "error": {
                                "code": -32601,
                                "message": format!("mock method not found: {method}")
                            }
                        })]
                    })
                    .unwrap_or_default(),
            }
        });
        mock
    }

    /// Registers a dynamic responder invoked whenever [`AcpTransport::send`] is called.
    pub fn set_responder<F>(&self, f: F)
    where
        F: Fn(&serde_json::Value) -> Vec<serde_json::Value> + Send + Sync + 'static,
    {
        *self.responder.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
    }

    /// Enqueues a scripted batch of inbound messages emitted upon the next [`AcpTransport::send`].
    pub fn push_scripted_responses(&self, batch: Vec<serde_json::Value>) {
        self.scripted_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(batch);
    }

    pub fn push_inbound(&self, frame: serde_json::Value) {
        if let Some(tx) = self
            .incoming_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _ = tx.send(frame);
        }
    }

    /// Returns a snapshot of all JSON-RPC frames sent by the client.
    pub fn sent_messages(&self) -> Vec<serde_json::Value> {
        self.sent.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(any(test, feature = "test-support"))]
#[async_trait]
impl AcpTransport for MockAcpTransport {
    async fn send(&self, message: &serde_json::Value) -> Result<(), AcpError> {
        if !self.is_alive() {
            return Err(AcpError::Closed);
        }
        self.sent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(message.clone());

        let scripted = self
            .scripted_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front();
        let responses = if let Some(batch) = scripted {
            batch
        } else if let Some(responder) = self
            .responder
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            responder(message)
        } else {
            Vec::new()
        };

        if let Some(tx) = self
            .incoming_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            for frame in responses {
                let _ = tx.send(frame);
            }
        }
        Ok(())
    }

    async fn recv(&self) -> Result<Option<serde_json::Value>, AcpError> {
        let mut rx = self.incoming_rx.lock().await;
        Ok(rx.recv().await)
    }

    async fn close(&self) -> Result<(), AcpError> {
        self.alive.store(false, Ordering::SeqCst);
        self.incoming_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        Ok(())
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

/// Deterministic [`AcpTransportFactory`] creating [`MockAcpTransport`] instances for pool tests.
#[cfg(any(test, feature = "test-support"))]
pub struct MockTransportFactory {
    spawn_count: std::sync::atomic::AtomicUsize,
}

#[cfg(any(test, feature = "test-support"))]
impl Default for MockTransportFactory {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl MockTransportFactory {
    pub fn new() -> Self {
        Self {
            spawn_count: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub fn spawn_count(&self) -> usize {
        self.spawn_count.load(Ordering::SeqCst)
    }
}

#[cfg(any(test, feature = "test-support"))]
#[async_trait]
impl AcpTransportFactory for MockTransportFactory {
    async fn create(&self, config: &AcpProcessConfig) -> Result<Arc<dyn AcpTransport>, AcpError> {
        // Still validate config & enforce --agent prohibition in mock mode!
        let _ = config.build_args()?;
        self.spawn_count.fetch_add(1, Ordering::SeqCst);
        Ok(MockAcpTransport::standard_antigravity_mock())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_bounded_line_handles_lf_crlf_and_eof_without_newline() {
        let data =
            b"{\"jsonrpc\":\"2.0\",\"id\":1}\n{\"jsonrpc\":\"2.0\",\"id\":2}\r\n{\"tail\":true}";
        let mut reader = BufReader::new(&data[..]);

        let first = read_bounded_line(&mut reader, 1024).await.unwrap();
        assert_eq!(first.as_deref(), Some(r#"{"jsonrpc":"2.0","id":1}"#));

        let second = read_bounded_line(&mut reader, 1024).await.unwrap();
        assert_eq!(second.as_deref(), Some(r#"{"jsonrpc":"2.0","id":2}"#));

        let third = read_bounded_line(&mut reader, 1024).await.unwrap();
        assert_eq!(third.as_deref(), Some(r#"{"tail":true}"#));

        let eof = read_bounded_line(&mut reader, 1024).await.unwrap();
        assert_eq!(eof, None);
    }

    #[tokio::test]
    async fn read_bounded_line_rejects_oversized_frame() {
        let oversized = [b'a'; 128];
        let mut reader = BufReader::new(&oversized[..]);

        let err = read_bounded_line(&mut reader, 64)
            .await
            .expect_err("oversized frame must return AcpError::Transport");
        assert!(
            matches!(err, AcpError::Transport(ref msg) if msg.contains("exceeded maximum size")),
            "unexpected error: {err:?}"
        );
    }

    #[tokio::test]
    async fn read_bounded_line_rejects_invalid_utf8() {
        let invalid: &[u8] = &[0xFF, 0xFE, b'\n'];
        let mut reader = BufReader::new(invalid);

        let err = read_bounded_line(&mut reader, 64)
            .await
            .expect_err("invalid UTF-8 must return AcpError::Transport");
        assert!(
            matches!(err, AcpError::Transport(ref msg) if msg.contains("invalid UTF-8")),
            "unexpected error: {err:?}"
        );
    }
}
