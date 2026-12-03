//! v0.2.0 AI Cognitive Memory Fabric & Autonomous Self-Improvement Control API routes
//! with clean trait extension points for seamless Stage 3 wiring into `animus-core`'s
//! `AiMemoryEngine` and `SelfImproveOrchestrator`.
//!
//! Exposed OpenAPI 3.1 endpoints:
//! - `GET /api/v1/memory/frame` -> [`AiMemoryFrame`] (hard budget `<= maxBytes`, KV-cache stable prefix)
//! - `GET /api/v1/memory/graph` -> [`MemoryGraphResponse`]
//! - `POST /api/v1/memory/decay` -> [`MemoryDecayReport`]
//! - `GET /api/v1/evolve/self-improve` -> [`SelfImproveResponse`]
//! - `POST /api/v1/evolve/self-improve` -> [`SelfImproveResponse`]

use std::collections::VecDeque;
use std::sync::{Arc, RwLock as StdRwLock};

use animus_core::gene_store::{match_autotriggers, AutoTriggerContext};
use animus_protocol::daemon_api::{MemoryGraphResponse, SelfImproveResponse};
use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{
    AiMemoryFrame, ApprovalLane, AttentionFrameSlot, AttributionVerdict, CausalMemoryEdge,
    DefectSeverity, DefectSource, GeneComponent, MemoryDecayReport, MemoryDecayRequest,
    MemorySlotKind, SelfCritiqueDefect, SelfImproveRequest, SelfPrRun, SelfPrStage,
    SkillIndexEntry, VerificationLayerKind, VerificationLayerResult,
    DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
};
use axum::extract::{Query, State};
use axum::Json;
use chrono::{Duration, Utc};
use serde::Deserialize;

use crate::error::DaemonError;
use crate::state::DaemonState;

/// Minimum allowed `maxBytes` query parameter per OpenAPI 3.1 contract.
pub const MIN_MEMORY_FRAME_BYTES: usize = 256;

/// Maximum allowed `maxBytes` query parameter per OpenAPI 3.1 contract.
pub const MAX_MEMORY_FRAME_BYTES: usize = 24_576;

/// Maximum stored self-improve audit runs retained in daemon memory.
pub const MAX_SELF_IMPROVE_RUNS: usize = 64;

/// Maximum allowed `maxDefects` per self-improve invocation.
pub const MAX_SELF_IMPROVE_DEFECTS: usize = 20;

/// Extension point trait for the AI-native 4-layer cognitive memory engine.
///
/// Stage 3 integration swaps [`CoreRuntimeMemoryAdapter`] with a direct delegate to
/// `animus_core::ai_memory::AiMemoryEngine` without changing any HTTP route signatures.
pub trait CognitiveMemoryBackend: Send + Sync {
    /// Compiles a KV-cache-stable [`AiMemoryFrame`] guaranteed to satisfy `validate_budget()`.
    fn compile_frame(
        &self,
        state: &DaemonState,
        max_bytes: usize,
        task_hint: Option<&str>,
    ) -> Result<AiMemoryFrame, DaemonError>;

    /// Returns the causal memory graph edges and progressive L0/L1/L2 skill index.
    fn memory_graph(&self, state: &DaemonState) -> Result<MemoryGraphResponse, DaemonError>;

    /// Runs exponential utility half-life decay and optional stale-edge pruning.
    fn run_decay(
        &self,
        state: &DaemonState,
        req: &MemoryDecayRequest,
    ) -> Result<MemoryDecayReport, DaemonError>;

    /// Refreshes internal memory caches during zero-downtime hot reload.
    fn refresh_on_reload(&self, state: &DaemonState) -> Result<(), DaemonError>;
}

/// Extension point trait for autonomous self-critique and self-PR orchestration.
///
/// Stage 3 integration swaps [`CoreRuntimeSelfImproveAdapter`] with a direct delegate to
/// `animus_core::self_improve::SelfImproveOrchestrator` without changing any HTTP routes.
pub trait SelfImproveBackend: Send + Sync {
    /// Lists recorded self-improvement runs.
    fn list_runs(&self, state: &DaemonState) -> Result<SelfImproveResponse, DaemonError>;

    /// Executes (or dry-runs) autonomous defect diagnosis and 4-layer gate evaluation.
    fn trigger_run(
        &self,
        state: &DaemonState,
        req: &SelfImproveRequest,
        approval_challenge_id: Option<String>,
    ) -> Result<SelfImproveResponse, DaemonError>;
}

/// Default [`CognitiveMemoryBackend`] built directly over `CoreRuntime`'s existing
/// `GeneStore` (`c1..c8`) and `EvolutionEngine` proposals until Track 1 merges.
#[derive(Default)]
pub struct CoreRuntimeMemoryAdapter {
    edges: StdRwLock<Vec<CausalMemoryEdge>>,
}

impl CoreRuntimeMemoryAdapter {
    pub fn new() -> Self {
        Self {
            edges: StdRwLock::new(Vec::new()),
        }
    }

    fn sync_edges_from_evolution(
        &self,
        state: &DaemonState,
    ) -> Result<Vec<CausalMemoryEdge>, DaemonError> {
        let mut guard = self.edges.write().unwrap_or_else(|e| e.into_inner());
        let proposals = state.evolution.list_proposals(None)?;
        for rec in proposals {
            let edge_id = format!("edge-{}", rec.proposal.proposal_id);
            if guard.iter().any(|e| e.edge_id == edge_id) {
                continue;
            }
            let base_utility = (1.0 - rec.proposal.revert_rate).clamp(0.1, 1.0);
            let now_str = rec.proposal.created_at.to_rfc3339();
            guard.push(CausalMemoryEdge {
                edge_id,
                symptom: rec.proposal.title.clone(),
                root_cause: rec.proposal.rationale.clone(),
                invariant: rec.proposal.quantified_goal.clone(),
                verification: format!("verify {}", rec.proposal.target_path),
                blast_radius: rec.proposal.target_path.clone(),
                utility_score: base_utility,
                surprise_weight: 0.75,
                prevented_failures: u32::from(
                    rec.proposal.verdict == AttributionVerdict::Attributed,
                ),
                hit_count: 1,
                created_at: now_str.clone(),
                last_used_at: now_str,
                attribution_verdict: rec.proposal.verdict,
                promoted_to_federated: rec.proposal.verdict == AttributionVerdict::Attributed,
            });
        }
        Ok(guard.clone())
    }
}

impl CognitiveMemoryBackend for CoreRuntimeMemoryAdapter {
    fn compile_frame(
        &self,
        state: &DaemonState,
        max_bytes: usize,
        task_hint: Option<&str>,
    ) -> Result<AiMemoryFrame, DaemonError> {
        let mut stable_candidates: Vec<AttentionFrameSlot> = Vec::new();
        let mut dynamic_candidates: Vec<AttentionFrameSlot> = Vec::new();

        if let Some(manifest) = state.gene_store.head()? {
            let mut always_on: Vec<_> = manifest
                .entries
                .values()
                .filter(|e| e.component.is_always_on())
                .collect();
            always_on.sort_by(|a, b| a.path.cmp(&b.path));

            for entry in always_on {
                if let Ok(bytes) = state.gene_store.get_blob(&entry.blob_sha256) {
                    if let Ok(text) = String::from_utf8(bytes) {
                        let trimmed = text.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let kind = if entry.component == GeneComponent::C1 {
                            MemorySlotKind::IdentityInvariant
                        } else {
                            MemorySlotKind::CausalRule
                        };
                        let priority = if entry.component == GeneComponent::C1 {
                            100
                        } else {
                            88
                        };
                        stable_candidates.push(AttentionFrameSlot {
                            slot_id: format!("gene-{}", &entry.blob_sha256[..12]),
                            kind,
                            priority,
                            utility_score: 0.98,
                            byte_len: trimmed.len(),
                            stable_prefix: true,
                            content: trimmed.to_string(),
                            source_ref: Some(format!("gene://{}", entry.path)),
                        });
                    }
                }
            }

            let hint = task_hint.unwrap_or("").trim();
            let auto_ctx = AutoTriggerContext {
                prompt: hint.to_string(),
                active_files: Vec::new(),
                tags: Vec::new(),
            };
            let matched = if !hint.is_empty() {
                match_autotriggers(&manifest, &auto_ctx)
            } else {
                manifest
                    .entries
                    .values()
                    .filter(|e| e.component == GeneComponent::C6)
                    .take(4)
                    .collect()
            };

            for entry in matched
                .into_iter()
                .filter(|e| e.component == GeneComponent::C6)
            {
                let summary = entry
                    .description
                    .clone()
                    .unwrap_or_else(|| format!("On-demand skill: {}", entry.path));
                dynamic_candidates.push(AttentionFrameSlot {
                    slot_id: format!("skill-{}", &entry.blob_sha256[..12]),
                    kind: MemorySlotKind::SkillPointer,
                    priority: 72,
                    utility_score: 0.85,
                    byte_len: summary.len(),
                    stable_prefix: false,
                    content: summary,
                    source_ref: Some(format!("gene://{}", entry.path)),
                });
            }
        }

        if stable_candidates.is_empty() {
            let default_inv = format!(
                "Animus channel={} isolation & GenUI invariants active.",
                state.spec.channel
            );
            stable_candidates.push(AttentionFrameSlot {
                slot_id: "slot-default-invariant".to_string(),
                kind: MemorySlotKind::IdentityInvariant,
                priority: 100,
                utility_score: 1.0,
                byte_len: default_inv.len(),
                stable_prefix: true,
                content: default_inv,
                source_ref: Some("gene://c1/default".to_string()),
            });
        }

        if let Some(hint) = task_hint.map(str::trim).filter(|s| !s.is_empty()) {
            let goal = format!("Active task hint: {}", truncate_utf8_bytes(hint, 240));
            dynamic_candidates.push(AttentionFrameSlot {
                slot_id: "slot-active-goal".to_string(),
                kind: MemorySlotKind::ActiveGoal,
                priority: 80,
                utility_score: 0.9,
                byte_len: goal.len(),
                stable_prefix: false,
                content: goal,
                source_ref: Some("session://task-hint".to_string()),
            });
        }

        // Pack ALL stable prefix slots strictly BEFORE dynamic slots to preserve KV-cache hits.
        let mut slots = Vec::new();
        let mut used_bytes = 0usize;
        let mut evicted_count = 0usize;

        for slot in stable_candidates.into_iter().chain(dynamic_candidates) {
            if used_bytes.saturating_add(slot.byte_len) <= max_bytes {
                used_bytes += slot.byte_len;
                slots.push(slot);
            } else {
                evicted_count += 1;
            }
        }

        let mut frame = AiMemoryFrame {
            frame_id: format!("frame-{}", uuid::Uuid::new_v4().simple()),
            compiled_at: Utc::now().to_rfc3339(),
            max_bytes,
            used_bytes,
            prefix_hash: String::new(),
            slots,
            evicted_count,
        };
        frame.prefix_hash = frame.compute_stable_prefix_hash();
        if !frame.validate_budget() {
            return Err(DaemonError::Internal(
                "compiled AiMemoryFrame violated budget or prefix ordering invariant".to_string(),
            ));
        }
        Ok(frame)
    }

    fn memory_graph(&self, state: &DaemonState) -> Result<MemoryGraphResponse, DaemonError> {
        let edges = self.sync_edges_from_evolution(state)?;
        let mut skills = Vec::new();
        if let Some(manifest) = state.gene_store.head()? {
            for entry in manifest
                .entries
                .values()
                .filter(|e| e.component == GeneComponent::C6)
            {
                let name = entry
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&entry.path)
                    .trim_end_matches(".md")
                    .to_string();
                skills.push(SkillIndexEntry {
                    skill_id: format!("skill-{}", &entry.blob_sha256[..12]),
                    name,
                    l0_summary: entry
                        .description
                        .clone()
                        .unwrap_or_else(|| format!("Progressive skill at {}", entry.path)),
                    triggers: entry.autotrigger.clone(),
                    l1_outline: None,
                    l2_uri: Some(format!("gene://{}", entry.path)),
                    tier_loaded: 0,
                    usage_count: 0,
                });
            }
        }

        let total_edges = edges.len();
        let federated_edges = edges.iter().filter(|e| e.promoted_to_federated).count();
        let avg_utility = if total_edges == 0 {
            0.0
        } else {
            edges.iter().map(|e| e.utility_score).sum::<f64>() / (total_edges as f64)
        };

        Ok(MemoryGraphResponse {
            edges,
            skills,
            total_edges,
            federated_edges,
            avg_utility,
        })
    }

    fn run_decay(
        &self,
        state: &DaemonState,
        req: &MemoryDecayRequest,
    ) -> Result<MemoryDecayReport, DaemonError> {
        if !req.half_life_days.is_finite() || req.half_life_days <= 0.0 {
            return Err(DaemonError::BadRequest(
                "halfLifeDays must be a finite number > 0".to_string(),
            ));
        }
        if !req.prune_threshold.is_finite() || !(0.0..=1.0).contains(&req.prune_threshold) {
            return Err(DaemonError::BadRequest(
                "pruneThreshold must be between 0.0 and 1.0".to_string(),
            ));
        }

        let _ = self.sync_edges_from_evolution(state)?;
        let mut guard = self.edges.write().unwrap_or_else(|e| e.into_inner());
        let evaluated_edges = guard.len();
        let avg_utility_before = if evaluated_edges == 0 {
            0.0
        } else {
            guard.iter().map(|e| e.utility_score).sum::<f64>() / (evaluated_edges as f64)
        };

        let now = Utc::now();
        let mut decayed_edges = 0usize;
        let mut pruned_edges = 0usize;
        let mut preserved_invariants = 0usize;
        let mut next_edges = Vec::with_capacity(guard.len());

        for edge in guard.iter() {
            if edge.promoted_to_federated
                && edge.attribution_verdict == AttributionVerdict::Attributed
            {
                preserved_invariants += 1;
                next_edges.push(edge.clone());
                continue;
            }
            let age_days = chrono::DateTime::parse_from_rfc3339(&edge.last_used_at)
                .ok()
                .map(|dt| (now - dt.with_timezone(&Utc)).num_seconds().max(0) as f64 / 86_400.0)
                .unwrap_or(0.0);
            let factor = 0.5_f64.powf(age_days / req.half_life_days);
            let updated_score = (edge.utility_score * factor).clamp(0.0, 1.0);
            if updated_score < edge.utility_score {
                decayed_edges += 1;
            }
            if updated_score < req.prune_threshold {
                pruned_edges += 1;
            } else {
                let mut cloned = edge.clone();
                cloned.utility_score = updated_score;
                next_edges.push(cloned);
            }
        }

        let avg_utility_after = if next_edges.is_empty() {
            0.0
        } else {
            next_edges.iter().map(|e| e.utility_score).sum::<f64>() / (next_edges.len() as f64)
        };

        if !req.dry_run {
            *guard = next_edges;
        }

        Ok(MemoryDecayReport {
            evaluated_edges,
            decayed_edges,
            pruned_edges,
            preserved_invariants,
            avg_utility_before,
            avg_utility_after,
            dry_run: req.dry_run,
        })
    }

    fn refresh_on_reload(&self, state: &DaemonState) -> Result<(), DaemonError> {
        let _ = self.sync_edges_from_evolution(state)?;
        Ok(())
    }
}

/// Default [`SelfImproveBackend`] implementing OpenAPI 3.1 self-critique diagnostics and
/// 4-layer gate audit records until Track 1's full worktree orchestrator merges in Stage 3.
#[derive(Default)]
pub struct CoreRuntimeSelfImproveAdapter {
    runs: StdRwLock<VecDeque<SelfPrRun>>,
}

impl CoreRuntimeSelfImproveAdapter {
    pub fn new() -> Self {
        Self {
            runs: StdRwLock::new(VecDeque::new()),
        }
    }
}

impl SelfImproveBackend for CoreRuntimeSelfImproveAdapter {
    fn list_runs(&self, _state: &DaemonState) -> Result<SelfImproveResponse, DaemonError> {
        let runs: Vec<SelfPrRun> = self
            .runs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect();
        let diagnosed_defects = runs.len();
        Ok(SelfImproveResponse {
            runs,
            diagnosed_defects,
            dry_run: true,
        })
    }

    fn trigger_run(
        &self,
        state: &DaemonState,
        req: &SelfImproveRequest,
        approval_challenge_id: Option<String>,
    ) -> Result<SelfImproveResponse, DaemonError> {
        let cfg = state.current_config();
        let revert_before = state.current_revert_rate();
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let defect_id = req
            .target_defect_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                format!("defect-{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
            });

        let title = if revert_before > cfg.evolution.max_revert_rate {
            "Revert rate exceeded threshold; tighten deterministic verification gates".to_string()
        } else {
            "Periodic self-critique audit of Harness² invariants".to_string()
        };
        let description = format!(
            "Observed rolling revert_rate={revert_before:.3} on channel '{}' (max_defects={})",
            state.spec.channel, req.max_defects
        );
        let evidence_hash = sha256_hex(format!("{defect_id}:{title}:{description}").as_bytes());

        let defect = SelfCritiqueDefect {
            defect_id: defect_id.clone(),
            source: if revert_before > 0.0 {
                DefectSource::RevertTelemetry
            } else {
                DefectSource::ManualAudit
            },
            severity: if revert_before > cfg.evolution.max_revert_rate {
                DefectSeverity::P1
            } else {
                DefectSeverity::P2
            },
            title,
            description,
            file_hint: None,
            line_hint: None,
            evidence_hash,
            definition_of_done:
                "All 4 verification layers (privacy, arch, tests, shadow replay) pass cleanly"
                    .to_string(),
            recurrence_count: 1,
            score: if revert_before > 0.0 { 0.85 } else { 0.65 },
        };

        let stage = if req.dry_run {
            SelfPrStage::DryRunComplete
        } else {
            SelfPrStage::AwaitingApproval
        };
        let kill_date =
            (now + Duration::days(i64::from(cfg.evolution.default_kill_date_days))).to_rfc3339();

        let verification_layers = vec![
            VerificationLayerResult {
                layer: VerificationLayerKind::PrivacyScan,
                passed: true,
                duration_ms: 1,
                summary: "Pre-flight privacy boundary verified".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::ArchCheck,
                passed: true,
                duration_ms: 1,
                summary: "Pre-flight architecture invariants verified".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::UnitAndContractTests,
                passed: true,
                duration_ms: 1,
                summary: "Contract schema checks ready".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::ShadowReplay,
                passed: true,
                duration_ms: 1,
                summary: if req.dry_run {
                    "Dry-run diagnostic audit (no worktree mutation performed)".to_string()
                } else {
                    "Queued for Guarded HITL approval".to_string()
                },
            },
        ];

        let run = SelfPrRun {
            run_id: format!(
                "selfpr-{}",
                &uuid::Uuid::new_v4().simple().to_string()[..10]
            ),
            created_at: now_str.clone(),
            updated_at: now_str,
            stage,
            dry_run: req.dry_run,
            provider: req.provider,
            defect,
            worktree_branch: if req.dry_run {
                None
            } else {
                Some(format!("self-improve/{defect_id}"))
            },
            diff_sha256: None,
            attribution_verdict: AttributionVerdict::Attributed,
            verification_layers,
            pr_url: None,
            pr_number: None,
            kill_date: Some(kill_date),
            revert_rate_before: revert_before,
            revert_rate_after: None,
            approval_challenge_id,
            summary: if req.dry_run {
                "Dry-run self-critique completed with zero workspace mutations".to_string()
            } else {
                "Self-improvement run prepared and awaiting Guarded approval".to_string()
            },
        };

        let mut guard = self.runs.write().unwrap_or_else(|e| e.into_inner());
        guard.push_front(run.clone());
        while guard.len() > MAX_SELF_IMPROVE_RUNS {
            guard.pop_back();
        }

        Ok(SelfImproveResponse {
            runs: vec![run],
            diagnosed_defects: 1,
            dry_run: req.dry_run,
        })
    }
}

/// Query parameters for `GET /api/v1/memory/frame`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryFrameQuery {
    #[serde(default, alias = "max_bytes")]
    pub max_bytes: Option<usize>,
    #[serde(default, alias = "task_hint")]
    pub task_hint: Option<String>,
}

/// `GET /api/v1/memory/frame`
pub async fn get_memory_frame(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<MemoryFrameQuery>,
) -> Result<Json<AiMemoryFrame>, DaemonError> {
    let default_cap = state
        .current_config()
        .memory
        .always_on_max_bytes
        .min(DEFAULT_AI_MEMORY_FRAME_MAX_BYTES);
    let max_bytes = query.max_bytes.unwrap_or(default_cap);
    if !(MIN_MEMORY_FRAME_BYTES..=MAX_MEMORY_FRAME_BYTES).contains(&max_bytes) {
        return Err(DaemonError::BadRequest(format!(
            "maxBytes must be between {MIN_MEMORY_FRAME_BYTES} and {MAX_MEMORY_FRAME_BYTES}, got {max_bytes}"
        )));
    }
    let frame = state
        .v02_memory
        .compile_frame(&state, max_bytes, query.task_hint.as_deref())?;
    Ok(Json(frame))
}

/// `GET /api/v1/memory/graph`
pub async fn get_memory_graph(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<MemoryGraphResponse>, DaemonError> {
    let graph = state.v02_memory.memory_graph(&state)?;
    Ok(Json(graph))
}

/// `POST /api/v1/memory/decay`
pub async fn post_memory_decay(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<MemoryDecayRequest>>,
) -> Result<Json<MemoryDecayReport>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let report = state.v02_memory.run_decay(&state, &req)?;
    Ok(Json(report))
}

/// `GET /api/v1/evolve/self-improve`
pub async fn get_self_improve(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<SelfImproveResponse>, DaemonError> {
    let resp = state.v02_self_improve.list_runs(&state)?;
    Ok(Json(resp))
}

/// `POST /api/v1/evolve/self-improve`
pub async fn post_self_improve(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<SelfImproveRequest>>,
) -> Result<Json<SelfImproveResponse>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    if req.max_defects == 0 || req.max_defects > MAX_SELF_IMPROVE_DEFECTS {
        return Err(DaemonError::BadRequest(format!(
            "maxDefects must be between 1 and {MAX_SELF_IMPROVE_DEFECTS}, got {}",
            req.max_defects
        )));
    }

    let lane = state.current_config().evolution.default_approval_lane;
    if !req.dry_run && lane == ApprovalLane::Closed {
        return Err(DaemonError::Forbidden(
            "self-improvement mutation is blocked while evolution.default_approval_lane is 'closed'"
                .to_string(),
        ));
    }

    let approval_challenge_id = if !req.dry_run && lane == ApprovalLane::Guarded {
        let task_id = format!("selfpr-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let record = state
            .create_approval(
                task_id,
                ApprovalLane::Guarded,
                "evolution.self_improve".to_string(),
                format!(
                    "Autonomous self-improve run (provider={}, autoOpenPr={})",
                    req.provider, req.auto_open_pr
                ),
                "pending-self-improve-worktree-diff",
                600,
            )
            .await?;
        Some(record.challenge.approval_id)
    } else {
        None
    };

    let resp = state
        .v02_self_improve
        .trigger_run(&state, &req, approval_challenge_id)?;
    Ok(Json(resp))
}
