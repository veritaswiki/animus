pub mod cockpit;
pub mod evolution;
pub mod lock;
pub mod prefix_guard;
#[cfg(test)]
mod sidecar_test;
pub mod spi;

pub use cockpit::*;
pub use evolution::*;
pub use lock::*;
pub use prefix_guard::*;
pub use spi::*;

use serde::{Deserialize, Serialize};

pub const DENY_BANNED_MODEL: &str = "DENY_BANNED_MODEL";
pub const DENY_CACHE_PREFIX_DRIFT: &str = "DENY_CACHE_PREFIX_DRIFT";
pub const DENY_MODEL_DRIFT: &str = "DENY_MODEL_DRIFT";
pub const DENY_EFFORT_DRIFT: &str = "DENY_EFFORT_DRIFT";
pub const DENY_TOOL_DRIFT: &str = "DENY_TOOL_DRIFT";
pub const DENY_PREFIX_RATIO_BREACH: &str = "DENY_PREFIX_RATIO_BREACH";
pub const DENY_PROSE_COMMENT: &str = "DENY_PROSE_COMMENT";
pub const DENY_WRITE_DOMAIN_CONFLICT: &str = "DENY_WRITE_DOMAIN_CONFLICT";
pub const DENY_MALFORMED_REQUEST: &str = "DENY_MALFORMED_REQUEST";
pub const DENY_LOCK_NOT_HELD: &str = "DENY_LOCK_NOT_HELD";
pub const DENY_SECRET_NOT_FOUND: &str = "DENY_SECRET_NOT_FOUND";
pub const DENY_MEMORY_BUDGET_EXCEEDED: &str = "DENY_MEMORY_BUDGET_EXCEEDED";
pub const DENY_INVALID_PATH: &str = "DENY_INVALID_PATH";
pub const DENY_DRAFT_NOT_FOUND: &str = "DENY_DRAFT_NOT_FOUND";
pub const DENY_DRAFT_EXPIRED: &str = "DENY_DRAFT_EXPIRED";

pub const DEFAULT_LOCK_TTL_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlPlaneOp {
    Evaluate,
    LockAcquire,
    LockRelease,
    LockRenew,
    LockCheck,
    LockList,
    PrefixPin,
    PrefixCheck,
    PrefixStats,
    MemoryPutState,
    MemoryGetState,
    MemoryAppendFact,
    MemoryQueryFacts,
    MemoryStats,
    SecretRegister,
    SecretResolveHandle,
    SecretScrub,
    SecretListAliases,
    FrictionRecord,
    EvolutionSweep,
    EvolutionQueue,
    EvolutionDecide,
    CockpitSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteDomainLock {
    pub owner: String,
    pub paths: Vec<String>,
}

fn default_min_prefix_ratio() -> f64 {
    DEFAULT_MIN_PREFIX_CACHE_RATIO
}

fn default_lock_ttl_ms() -> u64 {
    DEFAULT_LOCK_TTL_MS
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarPolicyConfig {
    pub banned_models: Vec<String>,
    pub expected_prefix_hash: Option<String>,
    pub expected_effort: Option<String>,
    #[serde(default)]
    pub expected_tool_set_hash: Option<String>,
    #[serde(default = "default_min_prefix_ratio")]
    pub min_prefix_cache_ratio: f64,
    pub enforce_zero_prose_comments: bool,
    pub write_locks: Vec<WriteDomainLock>,
    #[serde(default = "default_lock_ttl_ms")]
    pub default_lock_ttl_ms: u64,
}

impl Default for SidecarPolicyConfig {
    fn default() -> Self {
        Self {
            banned_models: vec!["gemini-4-carbon".into(), "carbon".into()],
            expected_prefix_hash: None,
            expected_effort: None,
            expected_tool_set_hash: None,
            min_prefix_cache_ratio: DEFAULT_MIN_PREFIX_CACHE_RATIO,
            enforce_zero_prose_comments: true,
            write_locks: Vec::new(),
            default_lock_ttl_ms: DEFAULT_LOCK_TTL_MS,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SidecarRequest {
    pub direction: Option<String>,
    pub model: Option<String>,
    pub prompt_prefix_hash: Option<String>,
    pub effort: Option<String>,
    pub worker_id: Option<String>,
    pub write_paths: Option<Vec<String>>,
    pub code_payload: Option<String>,
    pub payload: Option<serde_json::Value>,
    pub write_locks: Option<Vec<WriteDomainLock>>,
    #[serde(default)]
    pub op: Option<ControlPlaneOp>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub tool_set_hash: Option<String>,
    #[serde(default)]
    pub lock_ttl_ms: Option<u64>,
    #[serde(default)]
    pub fence_token: Option<u64>,
    #[serde(default)]
    pub memory: Option<MemorySpiRequest>,
    #[serde(default)]
    pub secret: Option<SecretSpiRequest>,
    #[serde(default)]
    pub friction: Option<FrictionEvent>,
    #[serde(default)]
    pub draft_id: Option<String>,
    #[serde(default)]
    pub approve: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarResponse {
    pub decision: String,
    pub reason: Option<String>,
    pub code: Option<String>,
    pub redacted: bool,
    pub redaction_hits: usize,
    pub sanitized_payload: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_result: Option<LockArbitrationResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_status: Option<PrefixGuardStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_result: Option<MemorySpiResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_result: Option<SecretSpiResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction_result: Option<FrictionRecordResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep_report: Option<KillDateSweepReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evolution_queue: Option<EvolutionDraftQueueView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evolution_draft: Option<EvolutionDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cockpit: Option<AnimusCockpitProjection>,
}

impl SidecarResponse {
    pub fn allow(
        redacted: bool,
        redaction_hits: usize,
        sanitized_payload: Option<serde_json::Value>,
    ) -> Self {
        Self {
            decision: "allow".to_string(),
            reason: None,
            code: None,
            redacted,
            redaction_hits,
            sanitized_payload,
            lock_result: None,
            prefix_status: None,
            memory_result: None,
            secret_result: None,
            friction_result: None,
            sweep_report: None,
            evolution_queue: None,
            evolution_draft: None,
            cockpit: None,
        }
    }

    pub fn deny(code: &str, reason: impl Into<String>) -> Self {
        Self {
            decision: "deny".to_string(),
            reason: Some(reason.into()),
            code: Some(code.to_string()),
            redacted: false,
            redaction_hits: 0,
            sanitized_payload: None,
            lock_result: None,
            prefix_status: None,
            memory_result: None,
            secret_result: None,
            friction_result: None,
            sweep_report: None,
            evolution_queue: None,
            evolution_draft: None,
            cockpit: None,
        }
    }

    pub fn with_lock_result(mut self, lock_result: LockArbitrationResult) -> Self {
        self.lock_result = Some(lock_result);
        self
    }

    pub fn with_prefix_status(mut self, prefix_status: PrefixGuardStatus) -> Self {
        self.prefix_status = Some(prefix_status);
        self
    }

    pub fn with_memory_result(mut self, memory_result: MemorySpiResponse) -> Self {
        self.memory_result = Some(memory_result);
        self
    }

    pub fn with_secret_result(mut self, secret_result: SecretSpiResponse) -> Self {
        self.secret_result = Some(secret_result);
        self
    }

    pub fn with_friction_result(mut self, friction_result: FrictionRecordResult) -> Self {
        self.friction_result = Some(friction_result);
        self
    }

    pub fn with_sweep_report(mut self, sweep_report: KillDateSweepReport) -> Self {
        self.sweep_report = Some(sweep_report);
        self
    }

    pub fn with_evolution_queue(mut self, evolution_queue: EvolutionDraftQueueView) -> Self {
        self.evolution_queue = Some(evolution_queue);
        self
    }

    pub fn with_evolution_draft(mut self, evolution_draft: EvolutionDraft) -> Self {
        self.evolution_draft = Some(evolution_draft);
        self
    }

    pub fn with_cockpit(mut self, cockpit: AnimusCockpitProjection) -> Self {
        self.cockpit = Some(cockpit);
        self
    }
}
