use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, oneshot, Mutex, RwLock};
use tokio::task::JoinHandle;

use crate::config::AcpProcessConfig;
use crate::error::AcpError;
use crate::protocol::{
    AcpContentBlock, AcpInitializeParams, AcpInitializeResult, AcpPermissionDecision,
    AcpSessionNewResult, AcpSessionPromptResult, AcpSessionUpdateEvent, SessionNewRequest,
};
use crate::transport::{
    AcpTransport, AcpTransportFactory, StdioAcpTransport, StdioTransportFactory,
};

/// Permission callback invoked when `agy acp` sends an agent-to-client `session/request_permission` RPC.
pub type PermissionHandler =
    Arc<dyn Fn(&serde_json::Value) -> AcpPermissionDecision + Send + Sync + 'static>;

/// Result of a complete `session/prompt` turn including all streamed updates collected during the turn.
#[derive(Debug, Clone)]
pub struct AcpPromptOutcome {
    pub result: AcpSessionPromptResult,
    pub updates: Vec<AcpSessionUpdateEvent>,
}

/// Pending JSON-RPC response map keyed by numeric request ID.
type PendingRpcMap = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<serde_json::Value, AcpError>>>>>;

/// Async JSON-RPC 2.0 client for communicating with an isolated `agy acp` process.
pub struct AcpClient {
    transport: Arc<dyn AcpTransport>,
    next_id: AtomicI64,
    pending: PendingRpcMap,
    updates_tx: broadcast::Sender<AcpSessionUpdateEvent>,
    capabilities: RwLock<Option<AcpInitializeResult>>,
    request_timeout: Duration,
    reader_task: Mutex<Option<JoinHandle<()>>>,
}

impl AcpClient {
    /// Spawns a real isolated `agy acp` subprocess using [`StdioAcpTransport`].
    pub fn spawn(config: AcpProcessConfig) -> Result<Self, AcpError> {
        let timeout = Duration::from_millis(config.request_timeout_ms);
        let transport = Arc::new(StdioAcpTransport::spawn(&config)?);
        Ok(Self::from_transport_with_options(transport, timeout, None))
    }

    /// Creates an [`AcpClient`] backed by an injected [`AcpTransport`] (e.g. [`crate::MockAcpTransport`]).
    pub fn from_transport(transport: Arc<dyn AcpTransport>) -> Self {
        Self::from_transport_with_options(transport, Duration::from_secs(30), None)
    }

    /// Creates an [`AcpClient`] with explicit request timeout and permission callback.
    pub fn from_transport_with_options(
        transport: Arc<dyn AcpTransport>,
        request_timeout: Duration,
        permission_handler: Option<PermissionHandler>,
    ) -> Self {
        let pending: PendingRpcMap = Arc::new(Mutex::new(HashMap::new()));
        let (updates_tx, _) = broadcast::channel(512);

        let reader_transport = Arc::clone(&transport);
        let reader_pending = Arc::clone(&pending);
        let reader_updates = updates_tx.clone();

        let reader_task = tokio::spawn(async move {
            loop {
                match reader_transport.recv().await {
                    Ok(Some(msg)) => {
                        Self::dispatch_inbound(
                            &reader_transport,
                            &reader_pending,
                            &reader_updates,
                            permission_handler.as_ref(),
                            msg,
                        )
                        .await;
                    }
                    Ok(None) => {
                        tracing::debug!("ACP transport reached EOF; failing pending RPC requests");
                        Self::fail_all_pending(&reader_pending, AcpError::Closed).await;
                        break;
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        tracing::warn!(error = %msg, "ACP transport read error; failing pending RPC requests");
                        Self::fail_all_pending(&reader_pending, AcpError::Transport(msg)).await;
                        break;
                    }
                }
            }
        });

        Self {
            transport,
            next_id: AtomicI64::new(1),
            pending,
            updates_tx,
            capabilities: RwLock::new(None),
            request_timeout,
            reader_task: Mutex::new(Some(reader_task)),
        }
    }

    async fn dispatch_inbound(
        transport: &Arc<dyn AcpTransport>,
        pending: &PendingRpcMap,
        updates_tx: &broadcast::Sender<AcpSessionUpdateEvent>,
        permission_handler: Option<&PermissionHandler>,
        msg: serde_json::Value,
    ) {
        let has_method = msg.get("method").and_then(serde_json::Value::as_str);
        let id_val = msg.get("id").cloned();

        // Case 1: JSON-RPC Response (has id, no method)
        if has_method.is_none() {
            if let Some(id) = id_val.and_then(|v| v.as_i64()) {
                let tx = pending.lock().await.remove(&id);
                if let Some(tx) = tx {
                    if let Some(err_obj) = msg.get("error") {
                        let code = err_obj
                            .get("code")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or(-32603) as i32;
                        let message = err_obj
                            .get("message")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("unknown ACP error")
                            .to_string();
                        let data = err_obj.get("data").cloned();
                        let _ = tx.send(Err(AcpError::Rpc {
                            code,
                            message,
                            data,
                        }));
                    } else {
                        let result = msg
                            .get("result")
                            .cloned()
                            .unwrap_or(serde_json::Value::Null);
                        let _ = tx.send(Ok(result));
                    }
                }
            }
            return;
        }

        let method = has_method.unwrap_or_default();
        let params = msg
            .get("params")
            .cloned()
            .unwrap_or(serde_json::Value::Null);

        // Case 2: Notification `session/update`
        if method == "session/update" {
            if let Some(event) = AcpSessionUpdateEvent::parse_params(&params) {
                let _ = updates_tx.send(event);
            }
            return;
        }

        // Case 3: Agent-to-client request `session/request_permission`
        if method == "session/request_permission" {
            if let Some(req_id) = id_val {
                let decision = if let Some(handler) = permission_handler {
                    handler(&params)
                } else {
                    // Fail-safe default when no interactive policy overrides it: deny unless allowed.
                    AcpPermissionDecision {
                        outcome: "cancelled".to_string(),
                        option_id: None,
                        meta: Default::default(),
                    }
                };
                let reply = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "outcome": {
                            "outcome": decision.outcome,
                            "optionId": decision.option_id,
                        }
                    }
                });
                if let Err(err) = transport.send(&reply).await {
                    tracing::warn!(error = %err, "failed to send ACP session/request_permission reply");
                }
            }
        }
    }

    async fn fail_all_pending(pending: &PendingRpcMap, err: AcpError) {
        let mut guard = pending.lock().await;
        let msg = err.to_string();
        for (_, tx) in guard.drain() {
            let _ = tx.send(Err(AcpError::Transport(msg.clone())));
        }
    }

    /// Sends a JSON-RPC 2.0 request and awaits its response within `self.request_timeout`.
    pub async fn request(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, AcpError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);

        let envelope = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        if let Err(err) = self.transport.send(&envelope).await {
            self.pending.lock().await.remove(&id);
            return Err(err);
        }

        match tokio::time::timeout(self.request_timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AcpError::Closed),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(AcpError::Timeout {
                    operation: method.to_string(),
                    timeout_ms: self.request_timeout.as_millis() as u64,
                })
            }
        }
    }

    /// Performs the ACP JSON-RPC 2.0 `initialize` handshake and caches negotiated capabilities.
    pub async fn initialize(&self) -> Result<AcpInitializeResult, AcpError> {
        let params = serde_json::to_value(AcpInitializeParams::default())?;
        let raw = self.request("initialize", params).await?;
        let parsed: AcpInitializeResult = serde_json::from_value(raw)?;
        *self.capabilities.write().await = Some(parsed.clone());
        Ok(parsed)
    }

    /// Creates an ACP session with `_meta.antigravity.systemPrompt.append` (2-line GenUI contract)
    /// and local Control Plane Streamable HTTP MCP registration.
    pub async fn session_new(
        &self,
        req: &SessionNewRequest,
    ) -> Result<AcpSessionNewResult, AcpError> {
        let raw = self.request("session/new", req.to_wire_params()).await?;
        let parsed: AcpSessionNewResult = serde_json::from_value(raw)?;
        Ok(parsed)
    }

    /// Sends `session/prompt` and returns both the final prompt result and all `session/update`
    /// streaming events observed for `session_id` during the turn.
    pub async fn session_prompt(
        &self,
        session_id: &str,
        prompt: Vec<AcpContentBlock>,
    ) -> Result<AcpPromptOutcome, AcpError> {
        let mut updates_rx = self.updates_tx.subscribe();
        let params = serde_json::json!({
            "sessionId": session_id,
            "prompt": prompt,
        });

        let result_raw = self.request("session/prompt", params).await?;
        let result: AcpSessionPromptResult = serde_json::from_value(result_raw)?;

        // Drain all updates emitted prior to / alongside the turn completion.
        let mut updates = Vec::new();
        while let Ok(ev) = updates_rx.try_recv() {
            if ev.session_id == session_id {
                updates.push(ev);
            }
        }

        Ok(AcpPromptOutcome { result, updates })
    }

    /// Cancels an active turn via `session/cancel`.
    pub async fn session_cancel(&self, session_id: &str) -> Result<(), AcpError> {
        let _ = self
            .request(
                "session/cancel",
                serde_json::json!({ "sessionId": session_id }),
            )
            .await?;
        Ok(())
    }

    /// Subscribes to live `session/update` events from this ACP client.
    pub fn subscribe_updates(&self) -> broadcast::Receiver<AcpSessionUpdateEvent> {
        self.updates_tx.subscribe()
    }

    /// Returns cached capabilities from [`Self::initialize`], if initialized.
    pub async fn capabilities(&self) -> Option<AcpInitializeResult> {
        self.capabilities.read().await.clone()
    }

    /// Returns `true` if the underlying transport is still alive.
    pub fn is_alive(&self) -> bool {
        self.transport.is_alive()
    }

    /// Shuts down the ACP client and terminates any underlying child process.
    pub async fn close(&self) -> Result<(), AcpError> {
        let res = self.transport.close().await;
        if let Some(handle) = self.reader_task.lock().await.take() {
            handle.abort();
        }
        res
    }
}

/// Pre-warmed pool of initialized [`AcpClient`] workers amortizing ~200ms ACP cold-start overhead.
pub struct AcpWarmPool {
    config: AcpProcessConfig,
    factory: Arc<dyn AcpTransportFactory>,
    ready: Arc<Mutex<VecDeque<AcpClient>>>,
}

impl AcpWarmPool {
    /// Creates a warm pool using real [`StdioAcpTransport`] subprocesses.
    pub fn new(config: AcpProcessConfig) -> Result<Self, AcpError> {
        Self::with_factory(config, Arc::new(StdioTransportFactory))
    }

    /// Creates a warm pool with an injectable [`AcpTransportFactory`] (for deterministic testing).
    pub fn with_factory(
        config: AcpProcessConfig,
        factory: Arc<dyn AcpTransportFactory>,
    ) -> Result<Self, AcpError> {
        config.validate()?;
        Ok(Self {
            config,
            factory,
            ready: Arc::new(Mutex::new(VecDeque::new())),
        })
    }

    /// Pre-spawns and initializes up to `config.warm_pool_size` ready [`AcpClient`] instances.
    pub async fn warm_up(&self) -> Result<usize, AcpError> {
        let target = self.config.warm_pool_size;
        let current = self.ready.lock().await.len();
        let needed = target.saturating_sub(current);

        for _ in 0..needed {
            let client = self.spawn_initialized().await?;
            self.ready.lock().await.push_back(client);
        }
        Ok(self.ready.lock().await.len())
    }

    /// Acquires a pre-initialized [`AcpClient`] from the warm pool (or spawns one on demand),
    /// and asynchronously replenishes the pool in the background when `warm_pool_size > 0`.
    pub async fn acquire(&self) -> Result<AcpClient, AcpError> {
        let maybe_warm = {
            let mut guard = self.ready.lock().await;
            let mut found = None;
            while let Some(candidate) = guard.pop_front() {
                if candidate.is_alive() {
                    found = Some(candidate);
                    break;
                }
            }
            found
        };

        let client = match maybe_warm {
            Some(c) => c,
            None => self.spawn_initialized().await?,
        };

        // Trigger best-effort background refill so the next session gets ~0ms cold start.
        if self.config.warm_pool_size > 0 {
            let config = self.config.clone();
            let factory = Arc::clone(&self.factory);
            let ready = Arc::clone(&self.ready);
            tokio::spawn(async move {
                let current_len = ready.lock().await.len();
                if current_len < config.warm_pool_size {
                    match Self::spawn_initialized_with(&config, &factory).await {
                        Ok(fresh) => {
                            let mut guard = ready.lock().await;
                            if guard.len() < config.warm_pool_size {
                                guard.push_back(fresh);
                            } else {
                                let _ = fresh.close().await;
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "background ACP warm-pool refill failed");
                        }
                    }
                }
            });
        }

        Ok(client)
    }

    /// Current number of live pre-warmed clients waiting in the pool.
    pub async fn ready_count(&self) -> usize {
        let guard = self.ready.lock().await;
        guard.iter().filter(|c| c.is_alive()).count()
    }

    /// Returns the pool's process configuration.
    pub fn config(&self) -> &AcpProcessConfig {
        &self.config
    }

    /// Shuts down and drains all idle pre-warmed clients.
    pub async fn shutdown(&self) {
        let drained: Vec<AcpClient> = self.ready.lock().await.drain(..).collect();
        for client in drained {
            let _ = client.close().await;
        }
    }

    async fn spawn_initialized(&self) -> Result<AcpClient, AcpError> {
        Self::spawn_initialized_with(&self.config, &self.factory).await
    }

    async fn spawn_initialized_with(
        config: &AcpProcessConfig,
        factory: &Arc<dyn AcpTransportFactory>,
    ) -> Result<AcpClient, AcpError> {
        let transport = factory.create(config).await?;
        let client = AcpClient::from_transport_with_options(
            transport,
            Duration::from_millis(config.request_timeout_ms),
            None,
        );
        client.initialize().await?;
        Ok(client)
    }
}
