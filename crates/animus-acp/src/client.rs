use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use animus_protocol::{DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS, DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS};
use tokio::sync::{broadcast, oneshot, Mutex, Notify, RwLock};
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

pub type PermissionHandler =
    Arc<dyn Fn(&serde_json::Value) -> AcpPermissionDecision + Send + Sync + 'static>;

pub type PermissionFuture = Pin<Box<dyn Future<Output = AcpPermissionDecision> + Send>>;

pub type AsyncPermissionHandler =
    Arc<dyn Fn(serde_json::Value) -> PermissionFuture + Send + Sync + 'static>;

pub fn sync_permission_handler(handler: PermissionHandler) -> AsyncPermissionHandler {
    Arc::new(move |params: serde_json::Value| {
        let decision = handler(&params);
        Box::pin(async move { decision })
    })
}

type SharedPermissionHandler = Arc<StdRwLock<Option<AsyncPermissionHandler>>>;

#[derive(Debug, Clone)]
pub struct AcpPromptOutcome {
    pub result: AcpSessionPromptResult,
    pub updates: Vec<AcpSessionUpdateEvent>,
}

pub const MAX_PROMPT_UPDATES: usize = 2_048;

const TIMEOUT_CANCEL_SEND_TIMEOUT: Duration = Duration::from_secs(2);

type PendingRpcMap = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<serde_json::Value, AcpError>>>>>;

struct PendingGuard {
    pending: PendingRpcMap,
    id: i64,
    armed: bool,
}

impl PendingGuard {
    fn new(pending: &PendingRpcMap, id: i64) -> Self {
        Self {
            pending: Arc::clone(pending),
            id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(mut map) = self.pending.try_lock() {
            map.remove(&self.id);
        } else {
            let pending = Arc::clone(&self.pending);
            let id = self.id;
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    pending.lock().await.remove(&id);
                });
            }
        }
    }
}

pub struct AcpClient {
    transport: Arc<dyn AcpTransport>,
    next_id: AtomicI64,
    pending: PendingRpcMap,
    updates_tx: broadcast::Sender<AcpSessionUpdateEvent>,
    activity_notify: Arc<Notify>,
    capabilities: RwLock<Option<AcpInitializeResult>>,
    request_timeout: Duration,
    prompt_idle_timeout: Duration,
    prompt_max_timeout: Duration,
    permission_handler: SharedPermissionHandler,
    reader_task: Mutex<Option<JoinHandle<()>>>,
}

impl AcpClient {
    pub fn spawn(config: AcpProcessConfig) -> Result<Self, AcpError> {
        Self::spawn_with_permission_handler(config, None)
    }

    pub fn spawn_with_permission_handler(
        config: AcpProcessConfig,
        permission_handler: Option<AsyncPermissionHandler>,
    ) -> Result<Self, AcpError> {
        let request_timeout = Duration::from_millis(config.request_timeout_ms);
        let prompt_idle_timeout = Duration::from_millis(config.prompt_idle_timeout_ms);
        let prompt_max_timeout = Duration::from_millis(config.prompt_max_timeout_ms);
        let transport = Arc::new(StdioAcpTransport::spawn(&config)?);
        Ok(Self::from_transport_with_timeouts(
            transport,
            request_timeout,
            prompt_idle_timeout,
            prompt_max_timeout,
            permission_handler,
        ))
    }

    pub fn from_transport(transport: Arc<dyn AcpTransport>) -> Self {
        Self::from_transport_with_timeouts(
            transport,
            Duration::from_secs(30),
            Duration::from_millis(DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS),
            Duration::from_millis(DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS),
            None,
        )
    }

    pub fn from_transport_with_options(
        transport: Arc<dyn AcpTransport>,
        request_timeout: Duration,
        permission_handler: Option<AsyncPermissionHandler>,
    ) -> Self {
        Self::from_transport_with_timeouts(
            transport,
            request_timeout,
            Duration::from_millis(DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS),
            Duration::from_millis(DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS),
            permission_handler,
        )
    }

    pub fn from_transport_with_timeouts(
        transport: Arc<dyn AcpTransport>,
        request_timeout: Duration,
        prompt_idle_timeout: Duration,
        prompt_max_timeout: Duration,
        permission_handler: Option<AsyncPermissionHandler>,
    ) -> Self {
        Self::from_transport_internal(
            transport,
            request_timeout,
            prompt_idle_timeout,
            prompt_max_timeout,
            Arc::new(StdRwLock::new(permission_handler)),
        )
    }

    fn from_transport_internal(
        transport: Arc<dyn AcpTransport>,
        request_timeout: Duration,
        prompt_idle_timeout: Duration,
        prompt_max_timeout: Duration,
        permission_handler: SharedPermissionHandler,
    ) -> Self {
        let pending: PendingRpcMap = Arc::new(Mutex::new(HashMap::new()));
        let (updates_tx, _) = broadcast::channel(512);
        let activity_notify = Arc::new(Notify::new());

        let reader_transport = Arc::clone(&transport);
        let reader_pending = Arc::clone(&pending);
        let reader_updates = updates_tx.clone();
        let reader_activity = Arc::clone(&activity_notify);
        let reader_perm = Arc::clone(&permission_handler);

        let reader_task = tokio::spawn(async move {
            loop {
                match reader_transport.recv().await {
                    Ok(Some(msg)) => {
                        Self::dispatch_inbound(
                            &reader_transport,
                            &reader_pending,
                            &reader_updates,
                            &reader_activity,
                            &reader_perm,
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
            activity_notify,
            capabilities: RwLock::new(None),
            request_timeout,
            prompt_idle_timeout,
            prompt_max_timeout,
            permission_handler,
            reader_task: Mutex::new(Some(reader_task)),
        }
    }

    pub fn set_permission_handler(&self, handler: Option<AsyncPermissionHandler>) {
        *self
            .permission_handler
            .write()
            .unwrap_or_else(|e| e.into_inner()) = handler;
    }

    async fn dispatch_inbound(
        transport: &Arc<dyn AcpTransport>,
        pending: &PendingRpcMap,
        updates_tx: &broadcast::Sender<AcpSessionUpdateEvent>,
        activity_notify: &Arc<Notify>,
        permission_handler: &SharedPermissionHandler,
        msg: serde_json::Value,
    ) {
        let has_method = msg.get("method").and_then(serde_json::Value::as_str);
        let id_val = msg.get("id").cloned();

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

        if method == "session/update" {
            if let Some(event) = AcpSessionUpdateEvent::parse_params(&params) {
                let _ = updates_tx.send(event);
                activity_notify.notify_waiters();
            }
            return;
        }

        if method == "session/request_permission" {
            if let Some(req_id) = id_val {
                activity_notify.notify_waiters();
                let handler = permission_handler
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let reply_transport = Arc::clone(transport);
                let reply_activity = Arc::clone(activity_notify);
                tokio::spawn(async move {
                    let decision = if let Some(handler) = handler {
                        handler(params).await
                    } else {
                        AcpPermissionDecision {
                            outcome: "cancelled".to_string(),
                            option_id: None,
                            meta: Default::default(),
                        }
                    };
                    let outcome_obj = if let Some(option_id) = decision.option_id {
                        serde_json::json!({
                            "outcome": decision.outcome,
                            "optionId": option_id,
                        })
                    } else {
                        serde_json::json!({
                            "outcome": decision.outcome,
                        })
                    };
                    let reply = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {
                            "outcome": outcome_obj
                        }
                    });
                    if let Err(err) = reply_transport.send(&reply).await {
                        tracing::warn!(error = %err, "failed to send ACP session/request_permission reply");
                    }
                    reply_activity.notify_waiters();
                });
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

    pub async fn request(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, AcpError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let mut guard = PendingGuard::new(&self.pending, id);

        let envelope = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        if let Err(err) = self.transport.send(&envelope).await {
            self.pending.lock().await.remove(&id);
            guard.disarm();
            return Err(err);
        }

        match tokio::time::timeout(self.request_timeout, rx).await {
            Ok(Ok(result)) => {
                guard.disarm();
                result
            }
            Ok(Err(_)) => {
                guard.disarm();
                Err(AcpError::Closed)
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                guard.disarm();
                Err(AcpError::Timeout {
                    operation: method.to_string(),
                    timeout_ms: self.request_timeout.as_millis() as u64,
                })
            }
        }
    }

    pub async fn initialize(&self) -> Result<AcpInitializeResult, AcpError> {
        let params = serde_json::to_value(AcpInitializeParams::default())?;
        let raw = self.request("initialize", params).await?;
        let parsed: AcpInitializeResult = serde_json::from_value(raw)?;
        *self.capabilities.write().await = Some(parsed.clone());
        Ok(parsed)
    }

    pub async fn session_new(
        &self,
        req: &SessionNewRequest,
    ) -> Result<AcpSessionNewResult, AcpError> {
        let raw = self.request("session/new", req.to_wire_params()).await?;
        let parsed: AcpSessionNewResult = serde_json::from_value(raw)?;
        Ok(parsed)
    }

    pub async fn session_prompt(
        &self,
        session_id: &str,
        prompt: Vec<AcpContentBlock>,
    ) -> Result<AcpPromptOutcome, AcpError> {
        let mut updates_rx = self.updates_tx.subscribe();
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, mut rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let mut guard = PendingGuard::new(&self.pending, id);

        let envelope = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": prompt,
            },
        });

        if let Err(err) = self.transport.send(&envelope).await {
            self.pending.lock().await.remove(&id);
            guard.disarm();
            return Err(err);
        }

        let idle_timeout = self.prompt_idle_timeout;
        let max_timeout = self.prompt_max_timeout;
        let mut idle_sleep = Box::pin(tokio::time::sleep(idle_timeout));
        let mut max_sleep = Box::pin(tokio::time::sleep(max_timeout));
        let mut updates = Vec::new();
        let mut updates_open = true;

        let result_raw = loop {
            tokio::select! {
                res = &mut rx => {
                    guard.disarm();
                    match res {
                        Ok(Ok(val)) => break val,
                        Ok(Err(err)) => return Err(err),
                        Err(_) => return Err(AcpError::Closed),
                    }
                }
                ev = updates_rx.recv(), if updates_open => {
                    match ev {
                        Ok(ev) => {
                            if ev.session_id == session_id {
                                if updates.len() < MAX_PROMPT_UPDATES {
                                    updates.push(ev);
                                }
                                idle_sleep.as_mut().reset(tokio::time::Instant::now() + idle_timeout);
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            idle_sleep.as_mut().reset(tokio::time::Instant::now() + idle_timeout);
                        }
                        Err(broadcast::error::RecvError::Closed) => {
                            updates_open = false;
                        }
                    }
                }
                _ = self.activity_notify.notified() => {
                    idle_sleep.as_mut().reset(tokio::time::Instant::now() + idle_timeout);
                }
                _ = &mut idle_sleep => {
                    self.pending.lock().await.remove(&id);
                    guard.disarm();
                    self.send_best_effort_cancel(session_id).await;
                    return Err(AcpError::Timeout {
                        operation: "session/prompt (idle)".to_string(),
                        timeout_ms: idle_timeout.as_millis() as u64,
                    });
                }
                _ = &mut max_sleep => {
                    self.pending.lock().await.remove(&id);
                    guard.disarm();
                    self.send_best_effort_cancel(session_id).await;
                    return Err(AcpError::Timeout {
                        operation: "session/prompt (max)".to_string(),
                        timeout_ms: max_timeout.as_millis() as u64,
                    });
                }
            }
        };

        let result: AcpSessionPromptResult = serde_json::from_value(result_raw)?;

        while let Ok(ev) = updates_rx.try_recv() {
            if ev.session_id == session_id && updates.len() < MAX_PROMPT_UPDATES {
                updates.push(ev);
            }
        }

        Ok(AcpPromptOutcome { result, updates })
    }

    async fn send_best_effort_cancel(&self, session_id: &str) {
        let cancel_frame = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": { "sessionId": session_id },
        });
        let _ = tokio::time::timeout(
            TIMEOUT_CANCEL_SEND_TIMEOUT,
            self.transport.send(&cancel_frame),
        )
        .await;
    }

    pub async fn session_cancel(&self, session_id: &str) -> Result<(), AcpError> {
        let _ = self
            .request(
                "session/cancel",
                serde_json::json!({ "sessionId": session_id }),
            )
            .await?;
        Ok(())
    }

    pub fn subscribe_updates(&self) -> broadcast::Receiver<AcpSessionUpdateEvent> {
        self.updates_tx.subscribe()
    }

    pub async fn capabilities(&self) -> Option<AcpInitializeResult> {
        self.capabilities.read().await.clone()
    }

    pub fn is_alive(&self) -> bool {
        self.transport.is_alive()
    }

    #[cfg(test)]
    pub(crate) async fn pending_count(&self) -> usize {
        self.pending.lock().await.len()
    }

    pub async fn close(&self) -> Result<(), AcpError> {
        let res = self.transport.close().await;
        if let Some(handle) = self.reader_task.lock().await.take() {
            handle.abort();
        }
        res
    }
}

impl Drop for AcpClient {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.reader_task.try_lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

pub struct AcpWarmPool {
    config: AcpProcessConfig,
    factory: Arc<dyn AcpTransportFactory>,
    permission_handler: SharedPermissionHandler,
    ready: Arc<Mutex<VecDeque<AcpClient>>>,
    shutting_down: Arc<AtomicBool>,
    uses_real_stdio: bool,
}

impl AcpWarmPool {
    pub fn new(config: AcpProcessConfig) -> Result<Self, AcpError> {
        let mut pool = Self::with_factory(config, Arc::new(StdioTransportFactory))?;
        pool.uses_real_stdio = true;
        Ok(pool)
    }

    pub fn with_factory(
        config: AcpProcessConfig,
        factory: Arc<dyn AcpTransportFactory>,
    ) -> Result<Self, AcpError> {
        Self::with_factory_and_handler(config, factory, None)
    }

    pub fn with_factory_and_handler(
        config: AcpProcessConfig,
        factory: Arc<dyn AcpTransportFactory>,
        permission_handler: Option<AsyncPermissionHandler>,
    ) -> Result<Self, AcpError> {
        config.validate()?;
        Ok(Self {
            config,
            factory,
            permission_handler: Arc::new(StdRwLock::new(permission_handler)),
            ready: Arc::new(Mutex::new(VecDeque::new())),
            shutting_down: Arc::new(AtomicBool::new(false)),
            uses_real_stdio: false,
        })
    }

    pub fn uses_real_stdio(&self) -> bool {
        self.uses_real_stdio
    }

    pub fn set_permission_handler(&self, handler: Option<AsyncPermissionHandler>) {
        *self
            .permission_handler
            .write()
            .unwrap_or_else(|e| e.into_inner()) = handler;
    }

    pub async fn warm_up(&self) -> Result<usize, AcpError> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err(AcpError::Closed);
        }
        let target = self.config.warm_pool_size;
        let current = self.ready.lock().await.len();
        let needed = target.saturating_sub(current);

        for _ in 0..needed {
            if self.shutting_down.load(Ordering::Acquire) {
                return Err(AcpError::Closed);
            }
            let client = self.spawn_initialized().await?;
            let closed_during_spawn = {
                let mut guard = self.ready.lock().await;
                if self.shutting_down.load(Ordering::Acquire) {
                    Some(client)
                } else {
                    guard.push_back(client);
                    None
                }
            };
            if let Some(stale) = closed_during_spawn {
                let _ = stale.close().await;
                return Err(AcpError::Closed);
            }
        }
        Ok(self.ready.lock().await.len())
    }

    pub async fn acquire(&self) -> Result<AcpClient, AcpError> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err(AcpError::Closed);
        }
        let maybe_warm = {
            let mut guard = self.ready.lock().await;
            if self.shutting_down.load(Ordering::Acquire) {
                return Err(AcpError::Closed);
            }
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
            None => {
                let spawned = self.spawn_initialized().await?;
                if self.shutting_down.load(Ordering::Acquire) {
                    let _ = spawned.close().await;
                    return Err(AcpError::Closed);
                }
                spawned
            }
        };

        if self.config.warm_pool_size > 0 && !self.shutting_down.load(Ordering::Acquire) {
            let config = self.config.clone();
            let factory = Arc::clone(&self.factory);
            let permission_handler = Arc::clone(&self.permission_handler);
            let ready = Arc::clone(&self.ready);
            let shutting_down = Arc::clone(&self.shutting_down);
            tokio::spawn(async move {
                if shutting_down.load(Ordering::Acquire) {
                    return;
                }
                let current_len = ready.lock().await.len();
                if current_len < config.warm_pool_size && !shutting_down.load(Ordering::Acquire) {
                    match Self::spawn_initialized_with(&config, &factory, &permission_handler).await
                    {
                        Ok(fresh) => {
                            let overflow = {
                                let mut guard = ready.lock().await;
                                if shutting_down.load(Ordering::Acquire)
                                    || guard.len() >= config.warm_pool_size
                                {
                                    Some(fresh)
                                } else {
                                    guard.push_back(fresh);
                                    None
                                }
                            };
                            if let Some(stale) = overflow {
                                let _ = stale.close().await;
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

    pub async fn ready_count(&self) -> usize {
        let guard = self.ready.lock().await;
        guard.iter().filter(|c| c.is_alive()).count()
    }

    pub fn config(&self) -> &AcpProcessConfig {
        &self.config
    }

    pub async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        let drained: Vec<AcpClient> = self.ready.lock().await.drain(..).collect();
        for client in drained {
            let _ = client.close().await;
        }
    }

    async fn spawn_initialized(&self) -> Result<AcpClient, AcpError> {
        Self::spawn_initialized_with(&self.config, &self.factory, &self.permission_handler).await
    }

    async fn spawn_initialized_with(
        config: &AcpProcessConfig,
        factory: &Arc<dyn AcpTransportFactory>,
        permission_handler: &SharedPermissionHandler,
    ) -> Result<AcpClient, AcpError> {
        let transport = factory.create(config).await?;
        let client = AcpClient::from_transport_internal(
            transport,
            Duration::from_millis(config.request_timeout_ms),
            Duration::from_millis(config.prompt_idle_timeout_ms),
            Duration::from_millis(config.prompt_max_timeout_ms),
            Arc::clone(permission_handler),
        );
        client.initialize().await?;
        Ok(client)
    }
}
