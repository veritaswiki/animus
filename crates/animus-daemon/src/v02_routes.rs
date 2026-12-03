//! v0.2.0 AI Cognitive Memory Fabric & Autonomous Self-Improvement Control API routes,
//! wired directly to `animus-core`'s canonical [`animus_core::CoreRuntime`] engines:
//! - 4-layer cognitive memory fabric (`CausalGraphStore` + `SkillIndexStore` `0600` persistence,
//!   KV-cache-stable `AiMemoryFrame` compiler, exponential decay & invariant pruning)
//! - Autonomous `SelfImproveOrchestrator` (`0600` `SelfPrRunStore`, `SelfCritiqueScanner`,
//!   4-layer verification gates, and permanent fail-closed `ui_visual_gate`)
//!
//! Exposed OpenAPI 3.1 endpoints:
//! - `GET /api/v1/memory/frame` -> [`AiMemoryFrame`] (hard budget `<= maxBytes`, KV-cache stable prefix)
//! - `GET /api/v1/memory/graph` -> [`MemoryGraphResponse`]
//! - `POST /api/v1/memory/decay` -> [`MemoryDecayReport`]
//! - `GET /api/v1/evolve/self-improve` -> [`SelfImproveResponse`]
//! - `POST /api/v1/evolve/self-improve` -> [`SelfImproveResponse`]

use std::sync::Arc;

use animus_core::profile::evolution_dir_for;
use animus_core::self_improve::{SelfCritiqueInput, SelfPrRunStore};
use animus_protocol::daemon_api::{MemoryGraphResponse, SelfImproveResponse};
use animus_protocol::{
    AiMemoryFrame, ApprovalLane, MemoryDecayReport, MemoryDecayRequest, SelfImproveRequest,
    SelfPrStage, DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
};
use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;

use crate::error::DaemonError;
use crate::state::DaemonState;

/// Minimum allowed `maxBytes` query parameter per OpenAPI 3.1 contract.
pub const MIN_MEMORY_FRAME_BYTES: usize = 256;

/// Maximum allowed `maxBytes` query parameter per OpenAPI 3.1 contract.
pub const MAX_MEMORY_FRAME_BYTES: usize = 24_576;

/// Maximum allowed `maxDefects` per self-improve invocation.
pub const MAX_SELF_IMPROVE_DEFECTS: usize = 20;

/// Query parameters for `GET /api/v1/memory/frame`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryFrameQuery {
    #[serde(default, alias = "max_bytes")]
    pub max_bytes: Option<usize>,
    #[serde(default, alias = "task_hint")]
    pub task_hint: Option<String>,
    #[serde(default, alias = "active_goal")]
    pub active_goal: Option<String>,
}

/// `GET /api/v1/memory/frame` — compiles a KV-cache-stable [`AiMemoryFrame`] via
/// `CoreRuntime::compile_ai_memory_frame` enforcing hard byte budget and stable prefix ordering.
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

    let _mem_guard = state.memory_store_lock.lock().await;
    let runtime = state.live_core_runtime();
    let frame = runtime.compile_ai_memory_frame(
        Some(max_bytes),
        query.active_goal.as_deref(),
        query.task_hint.as_deref(),
    )?;
    if !frame.validate_budget() {
        return Err(DaemonError::Internal(
            "compiled AiMemoryFrame violated budget or prefix ordering invariant".to_string(),
        ));
    }
    Ok(Json(frame))
}

/// `GET /api/v1/memory/graph` — returns persisted Layer 2 causal edges and Layer 3 progressive
/// L0/L1/L2 skills directly from `CoreRuntime::memory_graph_snapshot`.
pub async fn get_memory_graph(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<MemoryGraphResponse>, DaemonError> {
    let _mem_guard = state.memory_store_lock.lock().await;
    let graph = state.live_core_runtime().memory_graph_snapshot()?;
    Ok(Json(graph))
}

/// `POST /api/v1/memory/decay` — executes Layer 2 exponential utility half-life decay and
/// stale/confounded edge pruning directly via `CoreRuntime::decay_ai_memory`.
pub async fn post_memory_decay(
    State(state): State<Arc<DaemonState>>,
    body: Option<Json<MemoryDecayRequest>>,
) -> Result<Json<MemoryDecayReport>, DaemonError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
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

    let _mem_guard = state.memory_store_lock.lock().await;
    let report = state.live_core_runtime().decay_ai_memory(&req)?;
    Ok(Json(report))
}

/// `GET /api/v1/evolve/self-improve` — lists persisted `0600` autonomous self-PR runs directly
/// from `CoreRuntime::list_self_improve_runs`.
pub async fn get_self_improve(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<SelfImproveResponse>, DaemonError> {
    let runs = state.live_core_runtime().list_self_improve_runs()?;
    let diagnosed_defects = runs.len();
    let dry_run = runs.first().map(|r| r.dry_run).unwrap_or(true);
    Ok(Json(SelfImproveResponse {
        runs,
        diagnosed_defects,
        dry_run,
    }))
}

/// `POST /api/v1/evolve/self-improve` — executes autonomous defect diagnosis, isolated worktree
/// patching, 4-layer verification gates, and permanent fail-closed UI visual audit gate via
/// `CoreRuntime`'s `SelfImproveOrchestrator`.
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

    let _si_guard = state.self_improve_store_lock.lock().await;
    let scan_input = SelfCritiqueInput::default();
    let orchestrator = state.self_improve_orchestrator();
    let mut resp = orchestrator.execute(&req, &scan_input).await?;

    // Bind real Guarded HITL approval challenges to runs that passed all gates (including UI visual gate).
    if !req.dry_run && lane == ApprovalLane::Guarded {
        let evo_dir = evolution_dir_for(&state.spec);
        for run in &mut resp.runs {
            if run.stage != SelfPrStage::AwaitingApproval {
                continue;
            }
            let diff_payload = run
                .diff_sha256
                .as_deref()
                .unwrap_or(&run.defect.evidence_hash);
            let record = state
                .create_approval(
                    run.run_id.clone(),
                    ApprovalLane::Guarded,
                    "evolution.self_improve".to_string(),
                    format!(
                        "Autonomous self-improve run {} (provider={}, autoOpenPr={}): {}",
                        run.run_id, req.provider, req.auto_open_pr, run.defect.title
                    ),
                    diff_payload,
                    600,
                )
                .await?;
            run.approval_challenge_id = Some(record.challenge.approval_id);
            // Re-open store immediately before writing so snapshots are never held across `.await`.
            let mut store = SelfPrRunStore::open(&evo_dir)?;
            store.upsert_run(run.clone())?;
        }
    }

    Ok(Json(resp))
}
