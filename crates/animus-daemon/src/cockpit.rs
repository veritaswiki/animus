use std::collections::VecDeque;
use std::sync::Arc;

use animus_protocol::security::sha256_hex;
use animus_protocol::sidecar::{
    AnimusCockpitProjection, CockpitExtensionManifest, EvolutionDraftQueueView, FlywheelHealth,
    FlywheelStatus, FrictionEvent, FrictionEvolutionEngine, FrictionRecordResult,
    GuardrailReceiptEntry, KillDateSweepReport, PrefixCacheGauge, PrefixGaugeState,
    PrefixStabilityGuard, WriteDomainArbiter, WriteDomainLockStatus, COCKPIT_SCHEMA_VERSION,
    DEFAULT_MIN_PREFIX_CACHE_RATIO, MAX_COCKPIT_RECEIPTS,
};
use axum::extract::State;
use axum::Json;
use chrono::Utc;

use crate::error::DaemonError;
use crate::state::{ApprovalStatus, DaemonState};

fn now_ms() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

#[derive(Debug, Clone)]
pub struct CockpitRuntime {
    pub arbiter: WriteDomainArbiter,
    pub prefix_guard: PrefixStabilityGuard,
    pub evolution: FrictionEvolutionEngine,
    receipts: VecDeque<GuardrailReceiptEntry>,
    total_evaluations: u64,
    allowed_count: u64,
    denied_count: u64,
    lock_conflicts: u64,
    receipt_seq: u64,
}

impl Default for CockpitRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl CockpitRuntime {
    pub fn new() -> Self {
        Self {
            arbiter: WriteDomainArbiter::new(),
            prefix_guard: PrefixStabilityGuard::new(),
            evolution: FrictionEvolutionEngine::new(),
            receipts: VecDeque::with_capacity(MAX_COCKPIT_RECEIPTS),
            total_evaluations: 0,
            allowed_count: 0,
            denied_count: 0,
            lock_conflicts: 0,
            receipt_seq: 0,
        }
    }

    pub fn record_receipt(
        &mut self,
        op: &str,
        decision: &str,
        code: Option<&str>,
        target: Option<&str>,
        signed: bool,
        ts_ms: u64,
    ) {
        self.total_evaluations = self.total_evaluations.saturating_add(1);
        if decision == "allow" {
            self.allowed_count = self.allowed_count.saturating_add(1);
        } else {
            self.denied_count = self.denied_count.saturating_add(1);
        }
        self.receipt_seq = self.receipt_seq.saturating_add(1);
        let digest = sha256_hex(
            format!(
                "{}:{}:{}:{}:{}",
                self.receipt_seq,
                op,
                decision,
                code.unwrap_or(""),
                ts_ms
            )
            .as_bytes(),
        );
        if self.receipts.len() >= MAX_COCKPIT_RECEIPTS {
            self.receipts.pop_front();
        }
        self.receipts.push_back(GuardrailReceiptEntry {
            receipt_id: format!("rcpt-{}-{}", ts_ms, self.receipt_seq),
            timestamp_ms: ts_ms,
            op: op.to_string(),
            decision: decision.to_string(),
            code: code.map(ToOwned::to_owned),
            target: target.map(ToOwned::to_owned),
            digest_sha256: Some(digest),
            signed,
        });
    }

    pub fn record_friction(&mut self, event: FrictionEvent, ts_ms: u64) -> FrictionRecordResult {
        let target = event.target_path.clone();
        let res = self.evolution.record_friction(event, ts_ms);
        let decision = if res.promoted { "promoted" } else { "allow" };
        self.record_receipt(
            "friction_record",
            decision,
            None,
            target.as_deref(),
            false,
            ts_ms,
        );
        res
    }

    pub fn sweep_kill_dates(&mut self, ts_ms: u64) -> KillDateSweepReport {
        self.evolution.sweep_kill_dates(ts_ms)
    }

    pub fn project(
        &mut self,
        ts_ms: u64,
        active_sessions: usize,
        pending_approvals: usize,
    ) -> AnimusCockpitProjection {
        let active_locks = self.arbiter.active_locks(ts_ms);
        let prefix_cache_gauge = PrefixCacheGauge::from_statuses(
            self.prefix_guard
                .all_statuses(DEFAULT_MIN_PREFIX_CACHE_RATIO),
            DEFAULT_MIN_PREFIX_CACHE_RATIO,
        );
        let health = if prefix_cache_gauge.state == PrefixGaugeState::Breach {
            FlywheelHealth::Degraded
        } else {
            FlywheelHealth::Healthy
        };
        let evolution_draft_queue = EvolutionDraftQueueView::from_drafts(self.evolution.drafts());
        AnimusCockpitProjection {
            schema_version: COCKPIT_SCHEMA_VERSION,
            generated_at_ms: ts_ms,
            extension_manifest: CockpitExtensionManifest::default(),
            flywheel: FlywheelStatus {
                health,
                total_evaluations: self.total_evaluations,
                allowed_count: self.allowed_count,
                denied_count: self.denied_count,
                friction_events: self.evolution.total_friction_events(),
                auto_promoted_drafts: self.evolution.promoted_count(),
                active_sessions,
                pending_approvals: pending_approvals
                    .saturating_add(evolution_draft_queue.queued_count),
                last_sweep_at_ms: self.evolution.last_sweep_at_ms(),
            },
            write_domain_locks: WriteDomainLockStatus {
                active_count: active_locks.len(),
                conflict_count: self.lock_conflicts,
                active_locks,
            },
            prefix_cache_gauge,
            guardrail_receipts: self.receipts.iter().cloned().collect(),
            evolution_draft_queue,
        }
    }
}

pub async fn get_cockpit(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<AnimusCockpitProjection>, DaemonError> {
    let active_sessions = state.sessions.read().await.len();
    let now = Utc::now();
    let pending_approvals = state
        .approvals
        .read()
        .await
        .values()
        .filter(|a| a.status == ApprovalStatus::Pending && now <= a.challenge.expires_at)
        .count();
    let mut cockpit = state.cockpit.lock().await;
    Ok(Json(cockpit.project(
        now_ms(),
        active_sessions,
        pending_approvals,
    )))
}

pub async fn post_cockpit_friction(
    State(state): State<Arc<DaemonState>>,
    Json(event): Json<FrictionEvent>,
) -> Result<Json<FrictionRecordResult>, DaemonError> {
    if event.summary.trim().is_empty() {
        return Err(DaemonError::BadRequest(
            "friction summary must not be empty".to_string(),
        ));
    }
    let ts_ms = now_ms();
    let res = {
        let mut cockpit = state.cockpit.lock().await;
        cockpit.record_friction(event, ts_ms)
    };
    if res.promoted {
        if let Some(ref draft) = res.draft {
            let evo = state.evolution.clone();
            let draft_clone = draft.clone();
            let _ =
                tokio::task::spawn_blocking(move || evo.promote_friction_draft(&draft_clone)).await;
        }
    }
    Ok(Json(res))
}

pub async fn post_cockpit_sweep(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<KillDateSweepReport>, DaemonError> {
    let ts_ms = now_ms();
    let report = {
        let mut cockpit = state.cockpit.lock().await;
        cockpit.sweep_kill_dates(ts_ms)
    };
    let evo = state.evolution.clone();
    let now = Utc::now();
    let _ = tokio::task::spawn_blocking(move || evo.polish_and_prune(now)).await;
    Ok(Json(report))
}
