use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::harness::{ApprovalLane, GeneComponent};
use crate::security::sha256_hex;

pub const DEFAULT_FRICTION_PROMOTION_THRESHOLD: u32 = 2;
pub const DEFAULT_DRAFT_KILL_DATE_TTL_MS: u64 = 1_209_600_000;
pub const MAX_FRICTION_BUCKETS: usize = 512;
pub const MAX_EVOLUTION_DRAFTS: usize = 256;
pub const MAX_EVIDENCE_HASHES_PER_DRAFT: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrictionKind {
    GateFailure,
    PrefixDrift,
    WriteDomainConflict,
    PolicyDeny,
    ToolError,
    Rollback,
    Custom,
}

impl FrictionKind {
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::GateFailure => "gate_failure",
            Self::PrefixDrift => "prefix_drift",
            Self::WriteDomainConflict => "write_domain_conflict",
            Self::PolicyDeny => "policy_deny",
            Self::ToolError => "tool_error",
            Self::Rollback => "rollback",
            Self::Custom => "custom",
        }
    }

    pub const fn default_draft_kind(self) -> DraftKind {
        match self {
            Self::PrefixDrift => DraftKind::PrefixPolicy,
            Self::WriteDomainConflict => DraftKind::WriteDomainRule,
            Self::PolicyDeny => DraftKind::PolicyEnvelopePatch,
            Self::Rollback => DraftKind::KillDatePrune,
            Self::GateFailure | Self::ToolError | Self::Custom => DraftKind::GuardrailRule,
        }
    }

    pub const fn default_component(self) -> GeneComponent {
        match self {
            Self::PrefixDrift | Self::WriteDomainConflict => GeneComponent::C7,
            Self::GateFailure
            | Self::PolicyDeny
            | Self::ToolError
            | Self::Rollback
            | Self::Custom => GeneComponent::C8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrictionEvent {
    #[serde(
        default,
        alias = "friction_key",
        skip_serializing_if = "Option::is_none"
    )]
    pub friction_key: Option<String>,
    pub kind: FrictionKind,
    #[serde(default, alias = "source_component")]
    pub source_component: String,
    pub summary: String,
    #[serde(
        default,
        alias = "target_path",
        skip_serializing_if = "Option::is_none"
    )]
    pub target_path: Option<String>,
    #[serde(
        default,
        alias = "evidence_hash",
        skip_serializing_if = "Option::is_none"
    )]
    pub evidence_hash: Option<String>,
    #[serde(
        default,
        alias = "observed_at_ms",
        skip_serializing_if = "Option::is_none"
    )]
    pub observed_at_ms: Option<u64>,
    #[serde(default, alias = "session_id", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, alias = "worker_id", skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftKind {
    GuardrailRule,
    PolicyEnvelopePatch,
    PrefixPolicy,
    WriteDomainRule,
    KillDatePrune,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
    Queued,
    Promoted,
    Rejected,
    Expired,
    Pruned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvolutionDraft {
    pub draft_id: String,
    pub friction_key: String,
    pub occurrence_count: u32,
    pub kind: DraftKind,
    pub component: GeneComponent,
    pub lane: ApprovalLane,
    pub title: String,
    pub rationale: String,
    pub target_path: String,
    pub deterministic_rule: String,
    pub rule_sha256: String,
    pub created_at_ms: u64,
    pub kill_date_ms: u64,
    pub status: DraftStatus,
    pub experimental: bool,
    #[serde(default)]
    pub evidence_hashes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrictionRecordResult {
    pub friction_key: String,
    pub occurrence_count: u32,
    pub promoted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<EvolutionDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KillDateSweepReport {
    pub swept_at_ms: u64,
    #[serde(default)]
    pub expired_draft_ids: Vec<String>,
    #[serde(default)]
    pub pruned_draft_ids: Vec<String>,
    #[serde(default)]
    pub retained_draft_ids: Vec<String>,
    pub active_draft_count: usize,
}

#[derive(Debug, Clone)]
struct FrictionBucket {
    count: u32,
    evidence_hashes: Vec<String>,
    active_draft_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FrictionEvolutionEngine {
    promotion_threshold: u32,
    kill_date_ttl_ms: u64,
    buckets: BTreeMap<String, FrictionBucket>,
    bucket_order: VecDeque<String>,
    drafts: BTreeMap<String, EvolutionDraft>,
    draft_order: VecDeque<String>,
    next_seq: u64,
    total_friction_events: u64,
    promoted_count: u64,
    last_sweep_at_ms: Option<u64>,
}

impl Default for FrictionEvolutionEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl FrictionEvolutionEngine {
    pub fn new() -> Self {
        Self::with_config(
            DEFAULT_FRICTION_PROMOTION_THRESHOLD,
            DEFAULT_DRAFT_KILL_DATE_TTL_MS,
        )
    }

    pub fn with_config(promotion_threshold: u32, kill_date_ttl_ms: u64) -> Self {
        Self {
            promotion_threshold: promotion_threshold.max(2),
            kill_date_ttl_ms: kill_date_ttl_ms.max(1),
            buckets: BTreeMap::new(),
            bucket_order: VecDeque::new(),
            drafts: BTreeMap::new(),
            draft_order: VecDeque::new(),
            next_seq: 0,
            total_friction_events: 0,
            promoted_count: 0,
            last_sweep_at_ms: None,
        }
    }

    pub fn record_friction(&mut self, event: FrictionEvent, now_ms: u64) -> FrictionRecordResult {
        let ts = event.observed_at_ms.unwrap_or(now_ms);
        let key = normalize_friction_key(&event);
        let evidence = event
            .evidence_hash
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                sha256_hex(format!("{key}:{}:{ts}", event.summary.trim()).as_bytes())
            });

        self.total_friction_events = self.total_friction_events.saturating_add(1);
        self.evict_bucket_if_needed(&key);
        let is_new = !self.buckets.contains_key(&key);
        let bucket = self
            .buckets
            .entry(key.clone())
            .or_insert_with(|| FrictionBucket {
                count: 0,
                evidence_hashes: Vec::new(),
                active_draft_id: None,
            });
        if is_new {
            self.bucket_order.push_back(key.clone());
        }
        bucket.count = bucket.count.saturating_add(1);
        push_bounded_unique(&mut bucket.evidence_hashes, evidence.clone());
        let count = bucket.count;
        let existing_id = bucket.active_draft_id.clone();

        if let Some(ref did) = existing_id {
            if let Some(draft) = self.drafts.get_mut(did) {
                if matches!(draft.status, DraftStatus::Queued | DraftStatus::Promoted) {
                    draft.occurrence_count = count;
                    push_bounded_unique(&mut draft.evidence_hashes, evidence);
                    return FrictionRecordResult {
                        friction_key: key,
                        occurrence_count: count,
                        promoted: false,
                        draft: Some(draft.clone()),
                    };
                }
            }
        }

        if count < self.promotion_threshold {
            return FrictionRecordResult {
                friction_key: key,
                occurrence_count: count,
                promoted: false,
                draft: None,
            };
        }

        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        let evidence_hashes = self
            .buckets
            .get(&key)
            .map(|b| b.evidence_hashes.clone())
            .unwrap_or_else(|| vec![evidence]);
        let draft = build_deterministic_draft(
            &key,
            &event,
            count,
            seq,
            ts,
            self.kill_date_ttl_ms,
            evidence_hashes,
        );
        let draft_id = draft.draft_id.clone();
        self.evict_draft_if_needed(&draft_id);
        self.drafts.insert(draft_id.clone(), draft.clone());
        self.draft_order.push_back(draft_id.clone());
        if let Some(b) = self.buckets.get_mut(&key) {
            b.active_draft_id = Some(draft_id);
        }
        self.promoted_count = self.promoted_count.saturating_add(1);

        FrictionRecordResult {
            friction_key: key,
            occurrence_count: count,
            promoted: true,
            draft: Some(draft),
        }
    }

    pub fn sweep_kill_dates(&mut self, now_ms: u64) -> KillDateSweepReport {
        self.last_sweep_at_ms = Some(now_ms);
        let mut expired_draft_ids = Vec::new();
        let mut pruned_draft_ids = Vec::new();
        let mut retained_draft_ids = Vec::new();

        for draft in self.drafts.values_mut() {
            if matches!(
                draft.status,
                DraftStatus::Pruned | DraftStatus::Rejected | DraftStatus::Expired
            ) {
                continue;
            }
            if draft.experimental && now_ms >= draft.kill_date_ms {
                draft.status = DraftStatus::Pruned;
                expired_draft_ids.push(draft.draft_id.clone());
                pruned_draft_ids.push(draft.draft_id.clone());
            } else {
                retained_draft_ids.push(draft.draft_id.clone());
            }
        }

        let active_draft_count = retained_draft_ids.len();
        KillDateSweepReport {
            swept_at_ms: now_ms,
            expired_draft_ids,
            pruned_draft_ids,
            retained_draft_ids,
            active_draft_count,
        }
    }

    pub fn decide_draft(
        &mut self,
        draft_id: &str,
        approve: bool,
        now_ms: u64,
    ) -> Result<EvolutionDraft, String> {
        let Some(draft) = self.drafts.get_mut(draft_id.trim()) else {
            return Err(format!("evolution draft '{}' not found", draft_id.trim()));
        };
        if draft.status != DraftStatus::Queued {
            return Err(format!(
                "evolution draft '{}' is not queued",
                draft.draft_id
            ));
        }
        if draft.experimental && now_ms >= draft.kill_date_ms {
            draft.status = DraftStatus::Pruned;
            return Err(format!(
                "evolution draft '{}' exceeded kill_date_ms {}",
                draft.draft_id, draft.kill_date_ms
            ));
        }
        if approve {
            draft.status = DraftStatus::Promoted;
            draft.experimental = false;
        } else {
            draft.status = DraftStatus::Rejected;
        }
        Ok(draft.clone())
    }

    pub fn drafts(&self) -> Vec<EvolutionDraft> {
        self.drafts.values().cloned().collect()
    }

    pub const fn total_friction_events(&self) -> u64 {
        self.total_friction_events
    }

    pub const fn promoted_count(&self) -> u64 {
        self.promoted_count
    }

    pub const fn last_sweep_at_ms(&self) -> Option<u64> {
        self.last_sweep_at_ms
    }

    fn evict_bucket_if_needed(&mut self, incoming: &str) {
        if self.buckets.contains_key(incoming) {
            return;
        }
        while self.buckets.len() >= MAX_FRICTION_BUCKETS {
            match self.bucket_order.pop_front() {
                Some(old) => {
                    self.buckets.remove(&old);
                }
                None => break,
            }
        }
    }

    fn evict_draft_if_needed(&mut self, incoming: &str) {
        if self.drafts.contains_key(incoming) {
            return;
        }
        while self.drafts.len() >= MAX_EVOLUTION_DRAFTS {
            match self.draft_order.pop_front() {
                Some(old) => {
                    self.drafts.remove(&old);
                }
                None => break,
            }
        }
    }
}

fn push_bounded_unique(list: &mut Vec<String>, item: String) {
    if list.iter().any(|existing| existing == &item) {
        return;
    }
    if list.len() >= MAX_EVIDENCE_HASHES_PER_DRAFT {
        list.remove(0);
    }
    list.push(item);
}

fn normalize_friction_key(event: &FrictionEvent) -> String {
    if let Some(raw) = event
        .friction_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return raw.to_ascii_lowercase();
    }
    let src = event.source_component.trim().to_ascii_lowercase();
    let target = event
        .target_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("global")
        .to_ascii_lowercase();
    let summary_digest = sha256_hex(event.summary.trim().to_ascii_lowercase().as_bytes());
    let short_sum = summary_digest.get(..12).unwrap_or(summary_digest.as_str());
    format!("{}:{src}:{target}:{short_sum}", event.kind.as_tag())
}

fn build_deterministic_draft(
    friction_key: &str,
    event: &FrictionEvent,
    occurrence_count: u32,
    seq: u64,
    now_ms: u64,
    kill_date_ttl_ms: u64,
    evidence_hashes: Vec<String>,
) -> EvolutionDraft {
    let kind = event.kind.default_draft_kind();
    let component = event.kind.default_component();
    let target_path = event
        .target_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("policies/{}.toml", event.kind.as_tag()));
    let key_hash = sha256_hex(friction_key.as_bytes());
    let short_key = key_hash.get(..10).unwrap_or(key_hash.as_str());
    let draft_id = format!("evo-draft-{short_key}-{seq}");
    let kill_date_ms = now_ms.saturating_add(kill_date_ttl_ms);
    let summary_clean = event.summary.trim();
    let title = format!(
        "Auto-guardrail ({}) for {}",
        event.kind.as_tag(),
        target_path
    );
    let rationale = format!(
        "Auto-promoted after {occurrence_count} repeated '{}' friction events: {summary_clean}",
        event.kind.as_tag()
    );
    let deterministic_rule = format!(
        "rule_id = \"{draft_id}\"\nfriction_key = \"{friction_key}\"\nkind = \"{}\"\ntarget_path = \"{target_path}\"\nenforce = \"fail_closed\"\nkill_date_ms = {kill_date_ms}\n",
        event.kind.as_tag()
    );
    let rule_sha256 = sha256_hex(deterministic_rule.as_bytes());

    EvolutionDraft {
        draft_id,
        friction_key: friction_key.to_string(),
        occurrence_count,
        kind,
        component,
        lane: ApprovalLane::Guarded,
        title,
        rationale,
        target_path,
        deterministic_rule,
        rule_sha256,
        created_at_ms: now_ms,
        kill_date_ms,
        status: DraftStatus::Queued,
        experimental: true,
        evidence_hashes,
    }
}
