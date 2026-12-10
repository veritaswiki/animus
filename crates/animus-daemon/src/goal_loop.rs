#[cfg(test)]
#[path = "goal_loop/goal_loop_test.rs"]
mod goal_loop_test;
mod runner;
mod verify;

use std::sync::Arc;
use std::time::Instant;

use animus_protocol::{AcpPermissionPolicy, AcpProviderKind, GoalRunRequest, GoalRunResult};
use axum::extract::{Path, State};
use axum::Json;
use chrono::Utc;
use tokio::sync::watch;
use uuid::Uuid;

use crate::acp_session::{
    get_or_create_session_binding_with_lifecycle, reap_ephemeral_session,
    sweep_acp_session_bindings, AgentLifecycle, SessionLifecyclePolicy,
};
use crate::error::DaemonError;
use crate::openai_compat::OpenAiCompatTurnOptions;
use crate::state::DaemonState;

use runner::{record_goal_causal_memory, run_goal_turns};

pub const MAX_GOAL_TURNS: u32 = 50;
pub const MAX_CONCURRENT_ACTIVE_GOALS: usize = 8;

pub(super) fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

async fn finish_goal_cleanup(
    state: Arc<DaemonState>,
    sid: String,
    clear_cancel: bool,
    restore_policy: Option<Option<AcpPermissionPolicy>>,
    reap_ephemeral: bool,
) {
    if clear_cancel {
        state.active_goal_cancels.write().await.remove(&sid);
    }
    if let Some(prev) = restore_policy {
        let _ = state.replace_session_permission_policy(&sid, prev).await;
    }
    if reap_ephemeral {
        reap_ephemeral_session(&state, &sid).await;
    }
}

struct GoalCleanupGuard {
    state: Arc<DaemonState>,
    session_id: String,
    restore_policy: Option<Option<AcpPermissionPolicy>>,
    reap_ephemeral: bool,
    active: bool,
}

impl GoalCleanupGuard {
    fn new(state: Arc<DaemonState>, session_id: String) -> Self {
        Self {
            state,
            session_id,
            restore_policy: None,
            reap_ephemeral: false,
            active: true,
        }
    }

    async fn cleanup(mut self) {
        self.active = false;
        finish_goal_cleanup(
            Arc::clone(&self.state),
            self.session_id.clone(),
            true,
            self.restore_policy.take(),
            self.reap_ephemeral,
        )
        .await;
    }
}

impl Drop for GoalCleanupGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let clear_cancel = self
            .state
            .active_goal_cancels
            .try_write()
            .map(|mut c| c.remove(&self.session_id))
            .is_err();
        let pending_policy = self.restore_policy.take().and_then(|prev| {
            let Ok(mut policies) = self.state.session_permission_policies.try_write() else {
                return Some(prev);
            };
            if let Some(p) = prev {
                policies.insert(self.session_id.clone(), p);
            } else {
                policies.remove(&self.session_id);
            }
            None
        });
        if clear_cancel || pending_policy.is_some() || self.reap_ephemeral {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(finish_goal_cleanup(
                    Arc::clone(&self.state),
                    self.session_id.clone(),
                    clear_cancel,
                    pending_policy,
                    self.reap_ephemeral,
                ));
            }
        }
    }
}

pub async fn post_session_goal(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(req): Json<GoalRunRequest>,
) -> Result<Json<GoalRunResult>, DaemonError> {
    Ok(Json(execute_autonomous_goal(&state, &id, req).await?))
}

pub async fn execute_autonomous_goal(
    state: &Arc<DaemonState>,
    session_id: &str,
    req: GoalRunRequest,
) -> Result<GoalRunResult, DaemonError> {
    execute_autonomous_goal_with_lifecycle(
        state,
        session_id,
        req,
        SessionLifecyclePolicy::resident(),
        MAX_CONCURRENT_ACTIVE_GOALS,
    )
    .await
}

pub async fn execute_autonomous_goal_with_lifecycle(
    state: &Arc<DaemonState>,
    session_id: &str,
    req: GoalRunRequest,
    policy: SessionLifecyclePolicy,
    max_concurrent_goals: usize,
) -> Result<GoalRunResult, DaemonError> {
    let goal_text = req.goal.trim();
    if goal_text.is_empty() {
        return Err(DaemonError::BadRequest("goal cannot be empty".to_string()));
    }
    if req.max_turns == 0 || req.max_turns > MAX_GOAL_TURNS {
        return Err(DaemonError::BadRequest(format!(
            "maxTurns must be between 1 and {MAX_GOAL_TURNS}, got {}",
            req.max_turns
        )));
    }

    let _ = sweep_acp_session_bindings(state).await;
    let cap = max_concurrent_goals.max(1);
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    {
        let mut cancels = state.active_goal_cancels.write().await;
        if cancels.contains_key(session_id) {
            return Err(DaemonError::Conflict(format!(
                "an autonomous goal is already running on session '{session_id}'"
            )));
        }
        if cancels.len() >= cap {
            return Err(DaemonError::ServiceUnavailable(format!(
                "active autonomous goal concurrency limit reached ({cap})"
            )));
        }
        cancels.insert(session_id.to_string(), cancel_tx);
    }
    let mut cleanup_guard = GoalCleanupGuard::new(Arc::clone(state), session_id.to_string());

    let session_lookup = {
        let mut sessions = state.sessions.write().await;
        sessions.get_mut(session_id).map(|sess| {
            if let Some(t) = req.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                sess.cwd = t.to_string();
            }
            if let Some(p) = req.provider {
                sess.provider = p;
            }
            sess.updated_at = Utc::now();
            (sess.cwd.clone(), sess.provider)
        })
    };
    let Some((cwd, provider)) = session_lookup else {
        cleanup_guard.cleanup().await;
        return Err(DaemonError::NotFound(format!(
            "session '{session_id}' not found"
        )));
    };

    let existing_eph = state
        .acp_bindings
        .read()
        .await
        .get(session_id)
        .is_some_and(|b| b.lifecycle == AgentLifecycle::Ephemeral);
    if policy.lifecycle == AgentLifecycle::Ephemeral || existing_eph {
        cleanup_guard.reap_ephemeral = true;
        if provider == AcpProviderKind::Antigravity && state.acp_pool.is_some() {
            if let Err(err) =
                get_or_create_session_binding_with_lifecycle(state, session_id, &cwd, policy).await
            {
                cleanup_guard.cleanup().await;
                return Err(err);
            }
        }
    }

    let max_turns = policy
        .max_turns
        .map_or(req.max_turns, |c| req.max_turns.min(c.max(1)));
    let goal_id = format!("goal-{}", Uuid::new_v4().simple());
    let started = Instant::now();
    let verify_cmd = req
        .verify_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(p) = req.permission_policy {
        let prev = state
            .replace_session_permission_policy(session_id, Some(p))
            .await;
        cleanup_guard.restore_policy = Some(prev);
    }
    let opts = OpenAiCompatTurnOptions {
        model_tier: req.model_tier,
        model: req.model,
        reasoning_effort: req.reasoning_effort,
        permission_policy: req.permission_policy,
    };

    let outcome = run_goal_turns(
        state,
        session_id,
        &goal_id,
        goal_text,
        &cwd,
        provider,
        verify_cmd.as_deref(),
        max_turns,
        &opts,
        &mut cancel_rx,
    )
    .await;
    cleanup_guard.cleanup().await;

    let mut result = outcome?;
    result.duration_ms = elapsed_ms(started);
    if result.status == "completed" {
        record_goal_causal_memory(state, goal_text, verify_cmd.as_deref(), &result).await;
    }
    Ok(result)
}
