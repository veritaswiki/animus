use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use animus_acp::AcpClient;
use animus_protocol::AcpProviderKind;
use tokio::sync::Mutex as AsyncMutex;

pub const DEFAULT_EPHEMERAL_TTL_SECS: u64 = 300;
pub const MAX_EPHEMERAL_TTL_SECS: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentLifecycle {
    #[default]
    Resident,
    Ephemeral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionLifecyclePolicy {
    pub lifecycle: AgentLifecycle,
    pub ttl_secs: Option<u64>,
    pub max_turns: Option<u32>,
}

impl Default for SessionLifecyclePolicy {
    fn default() -> Self {
        Self::resident()
    }
}

impl SessionLifecyclePolicy {
    pub const fn resident() -> Self {
        Self {
            lifecycle: AgentLifecycle::Resident,
            ttl_secs: None,
            max_turns: None,
        }
    }

    pub fn ephemeral(ttl_secs: u64, max_turns: Option<u32>) -> Self {
        Self {
            lifecycle: AgentLifecycle::Ephemeral,
            ttl_secs: Some(ttl_secs.min(MAX_EPHEMERAL_TTL_SECS)),
            max_turns: max_turns.map(|m| m.max(1)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionReapReason {
    ExpiredTtl,
    MaxTurnsReached,
    TerminalState,
    TransportClosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReapedSessionRecord {
    pub session_id: String,
    pub acp_session_id: String,
    pub lifecycle: AgentLifecycle,
    pub reason: SessionReapReason,
}

pub struct SessionAcpBinding {
    pub client: Arc<AcpClient>,
    pub acp_session_id: String,
    pub cwd: String,
    pub provider: AcpProviderKind,
    pub turn_lock: Arc<AsyncMutex<()>>,
    pub lifecycle: AgentLifecycle,
    pub ttl_secs: Option<u64>,
    pub max_turns: Option<u32>,
    pub created_at: Instant,
    last_active_ms: AtomicU64,
    turns_executed: AtomicU32,
    terminal: AtomicBool,
}

impl SessionAcpBinding {
    pub fn new(
        client: Arc<AcpClient>,
        acp_session_id: String,
        cwd: String,
        provider: AcpProviderKind,
        policy: SessionLifecyclePolicy,
    ) -> Self {
        Self {
            client,
            acp_session_id,
            cwd,
            provider,
            turn_lock: Arc::new(AsyncMutex::new(())),
            lifecycle: policy.lifecycle,
            ttl_secs: policy.ttl_secs,
            max_turns: policy.max_turns,
            created_at: Instant::now(),
            last_active_ms: AtomicU64::new(0),
            turns_executed: AtomicU32::new(0),
            terminal: AtomicBool::new(false),
        }
    }

    pub fn touch_activity(&self, now: Instant) {
        let elapsed_ms = u64::try_from(now.saturating_duration_since(self.created_at).as_millis())
            .unwrap_or(u64::MAX);
        self.last_active_ms.fetch_max(elapsed_ms, Ordering::AcqRel);
    }

    pub fn record_turn_completed(&self, now: Instant) -> u32 {
        self.touch_activity(now);
        self.turns_executed
            .fetch_add(1, Ordering::AcqRel)
            .saturating_add(1)
    }

    pub fn turns_executed(&self) -> u32 {
        self.turns_executed.load(Ordering::Acquire)
    }

    pub fn mark_terminal(&self) {
        self.terminal.store(true, Ordering::Release);
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::Acquire)
    }

    pub fn evaluate_reap_reason(&self, now: Instant) -> Option<SessionReapReason> {
        if !self.client.is_alive() {
            return Some(SessionReapReason::TransportClosed);
        }
        if self.lifecycle == AgentLifecycle::Resident {
            return None;
        }
        if self.terminal.load(Ordering::Acquire) {
            return Some(SessionReapReason::TerminalState);
        }
        if self
            .max_turns
            .is_some_and(|max_turns| self.turns_executed.load(Ordering::Acquire) >= max_turns)
        {
            return Some(SessionReapReason::MaxTurnsReached);
        }
        if let Some(ttl_secs) = self.ttl_secs {
            let offset = Duration::from_millis(self.last_active_ms.load(Ordering::Acquire));
            let last_active = self
                .created_at
                .checked_add(offset)
                .unwrap_or(self.created_at);
            if now.saturating_duration_since(last_active) >= Duration::from_secs(ttl_secs) {
                return Some(SessionReapReason::ExpiredTtl);
            }
        }
        None
    }
}
