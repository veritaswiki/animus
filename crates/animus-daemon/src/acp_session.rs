mod lifecycle;
mod stream;

#[cfg(test)]
mod acp_session_test;

use std::sync::Arc;
use std::time::Instant;

use animus_acp::{AcpContentBlock, AcpError, SessionNewRequest};
use animus_protocol::AcpProviderKind;

pub use crate::acp_external::{
    execute_external_provider_prompt, execute_external_provider_turn,
    execute_external_provider_turn_with_options, execute_session_prompt_turn,
    execute_session_prompt_turn_with_options, ExternalTurnOutcome,
};
use crate::error::DaemonError;
use crate::state::DaemonState;

pub use lifecycle::{
    AgentLifecycle, ReapedSessionRecord, SessionAcpBinding, SessionLifecyclePolicy,
    SessionReapReason, DEFAULT_EPHEMERAL_TTL_SECS, MAX_EPHEMERAL_TTL_SECS,
};
pub use stream::{
    LiveAcpTurnOutcome, FORWARD_JOIN_TIMEOUT, MAX_ACP_RESPONSE_BYTES, MAX_POST_STOP_DRAIN_UPDATES,
};

pub async fn get_or_create_session_binding(
    state: &Arc<DaemonState>,
    session_id: &str,
    cwd: &str,
) -> Result<Arc<SessionAcpBinding>, DaemonError> {
    get_or_create_session_binding_with_lifecycle(
        state,
        session_id,
        cwd,
        SessionLifecyclePolicy::resident(),
    )
    .await
}

pub async fn get_or_create_session_binding_with_lifecycle(
    state: &Arc<DaemonState>,
    session_id: &str,
    cwd: &str,
    policy: SessionLifecyclePolicy,
) -> Result<Arc<SessionAcpBinding>, DaemonError> {
    let now = Instant::now();
    let existing = state.acp_bindings.read().await.get(session_id).cloned();
    if let Some(existing) = existing {
        if existing.evaluate_reap_reason(now).is_none() {
            existing.touch_activity(now);
            return Ok(existing);
        }
        state.close_session_acp_binding(session_id).await;
    }

    let pool = state.acp_pool.as_ref().ok_or_else(|| {
        DaemonError::ServiceUnavailable("Antigravity ACP warm pool is not configured".to_string())
    })?;

    let client = Arc::new(pool.acquire().await?);
    let mcp_url = format!("http://{}/mcp", state.bind_addr);
    let acp_sess = client
        .session_new(&SessionNewRequest::new(cwd, mcp_url))
        .await?;

    let binding = Arc::new(SessionAcpBinding::new(
        client,
        acp_sess.session_id.clone(),
        cwd.to_string(),
        AcpProviderKind::Antigravity,
        policy,
    ));

    let win_now = Instant::now();
    let existing_winner = {
        let mut bindings = state.acp_bindings.write().await;
        bindings.retain(|_, b| b.evaluate_reap_reason(win_now).is_none());
        if let Some(existing) = bindings.get(session_id) {
            Some(Arc::clone(existing))
        } else {
            bindings.insert(session_id.to_string(), Arc::clone(&binding));
            None
        }
    };
    if let Some(winner) = existing_winner {
        let _ = binding.client.close().await;
        winner.touch_activity(win_now);
        return Ok(winner);
    }
    state
        .acp_to_animus_session
        .write()
        .await
        .insert(acp_sess.session_id.clone(), session_id.to_string());
    if let Some(sess) = state.sessions.write().await.get_mut(session_id) {
        sess.acp_session_id = Some(acp_sess.session_id);
    }

    Ok(binding)
}

pub async fn mark_session_binding_terminal(state: &Arc<DaemonState>, session_id: &str) -> bool {
    let bindings = state.acp_bindings.read().await;
    let Some(binding) = bindings.get(session_id) else {
        return false;
    };
    binding.mark_terminal();
    true
}

pub async fn reap_ephemeral_session(state: &Arc<DaemonState>, session_id: &str) {
    let _ = mark_session_binding_terminal(state, session_id).await;
    state.close_session_acp_binding(session_id).await;
    state.sessions.write().await.remove(session_id);
    state
        .session_permission_policies
        .write()
        .await
        .remove(session_id);
}

pub async fn sweep_acp_session_bindings(state: &Arc<DaemonState>) -> Vec<ReapedSessionRecord> {
    sweep_acp_session_bindings_at(state, Instant::now()).await
}

pub async fn sweep_acp_session_bindings_at(
    state: &Arc<DaemonState>,
    now: Instant,
) -> Vec<ReapedSessionRecord> {
    let mut candidates: Vec<ReapedSessionRecord> = {
        let bindings = state.acp_bindings.read().await;
        bindings
            .iter()
            .filter_map(|(session_id, binding)| {
                binding
                    .evaluate_reap_reason(now)
                    .map(|reason| ReapedSessionRecord {
                        session_id: session_id.clone(),
                        acp_session_id: binding.acp_session_id.clone(),
                        lifecycle: binding.lifecycle,
                        reason,
                    })
            })
            .collect()
    };
    candidates.sort_by(|a, b| a.session_id.cmp(&b.session_id));

    for rec in &candidates {
        state.close_session_acp_binding(&rec.session_id).await;
        if let Some(sess) = state.sessions.write().await.get_mut(&rec.session_id) {
            if sess.acp_session_id.as_deref() == Some(rec.acp_session_id.as_str()) {
                sess.acp_session_id = None;
            }
        }
    }

    candidates
}

pub async fn execute_live_acp_turn(
    state: &Arc<DaemonState>,
    session_id: &str,
    turn: u32,
    cwd: &str,
    prompt_text: &str,
) -> Result<LiveAcpTurnOutcome, DaemonError> {
    let binding = get_or_create_session_binding(state, session_id, cwd).await?;
    let turn_guard = binding.turn_lock.lock().await;

    let (forward_handle, stop_tx, mut forward_guard) = stream::spawn_update_forwarder(
        Arc::clone(state),
        &binding.client,
        session_id.to_string(),
        binding.acp_session_id.clone(),
        turn,
    );

    let prompt_res = binding
        .client
        .session_prompt(
            &binding.acp_session_id,
            vec![AcpContentBlock::text(prompt_text)],
        )
        .await;

    let _ = stop_tx.send(());
    let response_text =
        stream::join_update_forwarder(session_id, forward_handle, &mut forward_guard).await;

    let (should_close, result) = match prompt_res {
        Ok(outcome) => {
            let now = Instant::now();
            binding.record_turn_completed(now);
            let reap = binding.lifecycle == AgentLifecycle::Ephemeral
                && (outcome.result.stop_reason.eq_ignore_ascii_case("cancelled")
                    || binding.evaluate_reap_reason(now).is_some());
            (
                reap,
                Ok(LiveAcpTurnOutcome {
                    acp_session_id: binding.acp_session_id.clone(),
                    stop_reason: outcome.result.stop_reason,
                    response_text,
                }),
            )
        }
        Err(err) => {
            let close = matches!(err, AcpError::Closed | AcpError::Transport(_))
                || !binding.client.is_alive()
                || binding.lifecycle == AgentLifecycle::Ephemeral;
            (close, Err(DaemonError::Acp(err)))
        }
    };
    if should_close {
        if binding.lifecycle == AgentLifecycle::Ephemeral {
            binding.mark_terminal();
        }
        drop(turn_guard);
        state.close_session_acp_binding(session_id).await;
    }
    result
}
