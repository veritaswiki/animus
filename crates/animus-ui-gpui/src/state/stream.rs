//! Incremental SSE `DaemonStreamEvent` application onto `WorkbenchState`.

use animus_protocol::{
    AcpProviderKind, ApprovalChallenge, ContextMeter, DaemonStreamEvent, ToolActivityStep,
};
use chrono::{Duration, Utc};
use sha2::{Digest, Sha256};

use crate::client::{
    ApprovalRecordDto, ApprovalStatusDto, SessionMessageDto, SessionRecordDto, SseEventEnvelope,
};

use super::queues::ToastSeverity;
use super::types::ConnectionState;
use super::workbench::WorkbenchState;

impl WorkbenchState {
    /// Advances `last_event_seq` and applies a live `DaemonStreamEvent` without blocking.
    pub fn apply_stream_event(&mut self, envelope: &SseEventEnvelope) {
        if let (
            ConnectionState::Connected {
                ref mut last_event_seq,
                ..
            },
            Some(seq),
        ) = (&mut self.connection, envelope.seq)
        {
            *last_event_seq = (*last_event_seq).max(seq);
        }

        match &envelope.event {
            DaemonStreamEvent::SessionStarted {
                session_id,
                channel,
                genui_mode,
            } => {
                if !self
                    .snapshot
                    .sessions
                    .iter()
                    .any(|s| s.session_id == *session_id)
                {
                    let now = Utc::now();
                    self.snapshot.sessions.push(SessionRecordDto {
                        session_id: session_id.clone(),
                        acp_session_id: None,
                        title: None,
                        provider: AcpProviderKind::default(),
                        channel: *channel,
                        cwd: String::new(),
                        genui_mode: *genui_mode,
                        turn: 0,
                        ui_emitted: false,
                        meter: ContextMeter {
                            session_id: session_id.clone(),
                            turn: 0,
                            input_tokens: 0,
                            output_tokens: 0,
                            cache_read_tokens: 0,
                            context_window_tokens: 0,
                            rollover_recommended: false,
                        },
                        consecutive_low_cache_turns: 0,
                        rolled_over_from: None,
                        handoff_summary: None,
                        messages: Vec::new(),
                        created_at: now,
                        updated_at: now,
                    });
                    self.snapshot.metrics.active_sessions = self.snapshot.sessions.len();
                    self.snapshot.health.active_sessions = self.snapshot.sessions.len();
                }
                if self.selected_session_id.is_none() {
                    self.selected_session_id = Some(session_id.clone());
                }
            }
            DaemonStreamEvent::TextDelta {
                session_id,
                turn,
                delta,
            } => {
                if let Some(sess) = self
                    .snapshot
                    .sessions
                    .iter_mut()
                    .find(|s| s.session_id == *session_id)
                {
                    sess.turn = sess.turn.max(*turn);
                    sess.updated_at = Utc::now();
                    if let Some(last) = sess
                        .messages
                        .last_mut()
                        .filter(|m| m.role == "assistant" && m.turn == *turn)
                    {
                        last.text.push_str(delta);
                        last.timestamp = Utc::now();
                    } else {
                        sess.messages.push(SessionMessageDto {
                            turn: *turn,
                            role: "assistant".to_string(),
                            text: delta.clone(),
                            artifact_ref: None,
                            timestamp: Utc::now(),
                        });
                    }
                }
            }
            DaemonStreamEvent::ToolCallStarted {
                session_id,
                tool_call_id,
                tool_name,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                if let Some(step) = stream
                    .tool_steps
                    .iter_mut()
                    .find(|s| s.step_id == *tool_call_id)
                {
                    step.title = tool_name.clone();
                    step.status = "running".to_string();
                } else {
                    stream.tool_steps.push(ToolActivityStep {
                        step_id: tool_call_id.clone(),
                        category: "exec".to_string(),
                        title: tool_name.clone(),
                        target: None,
                        status: "running".to_string(),
                        exit_code: None,
                        diff_summary: None,
                        duration_ms: 0,
                    });
                }
            }
            DaemonStreamEvent::ToolCallCompleted {
                session_id,
                tool_call_id,
                ok,
                summary,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                if let Some(step) = stream
                    .tool_steps
                    .iter_mut()
                    .find(|s| s.step_id == *tool_call_id)
                {
                    step.status = if *ok {
                        "completed".to_string()
                    } else {
                        "failed".to_string()
                    };
                    step.diff_summary = summary.clone();
                }
            }
            DaemonStreamEvent::GenUiCard { card, .. } => {
                self.snapshot.cards.push(card.clone());
            }
            DaemonStreamEvent::GenUiWidget { .. } => {}
            DaemonStreamEvent::ContextMeterUpdated { meter } => {
                if let Some(sess) = self
                    .snapshot
                    .sessions
                    .iter_mut()
                    .find(|s| s.session_id == meter.session_id)
                {
                    sess.meter = meter.clone();
                    sess.turn = sess.turn.max(meter.turn);
                    sess.updated_at = Utc::now();
                }
            }
            DaemonStreamEvent::ApprovalRequested { proposal } => {
                if !self
                    .snapshot
                    .approvals
                    .iter()
                    .any(|a| a.challenge.approval_id == proposal.proposal_id)
                {
                    let diff_sha256 = proposal.candidate_cas_hash.clone().unwrap_or_else(|| {
                        let digest = Sha256::digest(proposal.unified_diff.as_bytes());
                        format!("{digest:x}")
                    });
                    let challenge = ApprovalChallenge {
                        approval_id: proposal.proposal_id.clone(),
                        task_id: proposal.target_path.clone(),
                        lane: proposal.lane,
                        channel: self.connection.channel(),
                        action: format!("evolve.{:?}", proposal.component),
                        summary: proposal.title.clone(),
                        diff_sha256,
                        diff_preview: Some(proposal.unified_diff.clone()),
                        expires_at: proposal.created_at + Duration::hours(1),
                        nonce: proposal.parent_cas_hash.clone(),
                    };
                    self.snapshot.approvals.push(ApprovalRecordDto {
                        challenge,
                        status: ApprovalStatusDto::Pending,
                        decided_by: None,
                        decided_at: None,
                        reason: Some(proposal.rationale.clone()),
                    });
                    let pending = self.pending_approvals_count();
                    self.snapshot.metrics.pending_approvals = pending;
                    self.snapshot.health.pending_approvals = pending;
                }
                if self.selected_approval_id.is_none() {
                    self.selected_approval_id = Some(proposal.proposal_id.clone());
                }
            }
            DaemonStreamEvent::UnitReworkIssued { ticket } => {
                if let Some(node) = self
                    .snapshot
                    .dag_nodes
                    .iter_mut()
                    .find(|n| n.node_id == ticket.unit_id)
                {
                    node.rework_tickets.push(ticket.clone());
                    node.attempts = node.attempts.max(ticket.round);
                }
            }
            DaemonStreamEvent::DagNodeUpdated {
                dag_id,
                node_id,
                state,
            } => {
                if self.snapshot.dag_id.is_empty() {
                    self.snapshot.dag_id = dag_id.clone();
                }
                if let Some(node) = self
                    .snapshot
                    .dag_nodes
                    .iter_mut()
                    .find(|n| n.node_id == *node_id)
                {
                    node.state = *state;
                }
            }
            DaemonStreamEvent::SessionRollover {
                old_session_id,
                new_session_id,
                handoff_summary,
            } => {
                if self.selected_session_id.as_deref() == Some(old_session_id.as_str()) {
                    self.selected_session_id = Some(new_session_id.clone());
                }
                if let Some(sess) = self
                    .snapshot
                    .sessions
                    .iter_mut()
                    .find(|s| s.session_id == *new_session_id)
                {
                    sess.rolled_over_from = Some(old_session_id.clone());
                    sess.handoff_summary = Some(handoff_summary.clone());
                }
            }
            DaemonStreamEvent::Error {
                session_id,
                code,
                message,
            } => {
                let text = match session_id {
                    Some(sid) => format!("[{sid}] {code}: {message}"),
                    None => format!("{code}: {message}"),
                };
                self.toasts.push(ToastSeverity::Error, text);
            }
            DaemonStreamEvent::ThinkingDelta {
                session_id,
                phase_label,
                delta,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                if let Some(phase) = phase_label {
                    stream.thinking_phase = Some(phase.clone());
                }
                stream.thinking_text.push_str(delta);
            }
            DaemonStreamEvent::ThinkingSummary {
                session_id,
                summary,
                ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                stream.thinking_summary = Some(summary.clone());
                stream.thinking_collapsed = true;
            }
            DaemonStreamEvent::ToolActivityGroup {
                session_id, steps, ..
            } => {
                let stream = self
                    .snapshot
                    .session_streams
                    .entry(session_id.clone())
                    .or_default();
                stream.tool_steps = steps.clone();
            }
        }
    }
}
