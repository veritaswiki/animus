//! Session lifecycle, bounded per-session history, append-only `journal.jsonl`, and persistent
//! FreeHand `context_rollover` handoff bridging via [`animus_core::CoreRuntime`].

use std::path::PathBuf;

use animus_core::context::{
    perform_context_rollover, JournalAuthor, JournalEntry, JournalEntryKind, RolloverHandoff,
    WorkingContext,
};
use animus_core::fs_util::{canonical_or_lexical, sanitize_identifier};
use animus_protocol::security::truncate_utf8_bytes;
use animus_protocol::{
    AcpProviderKind, Channel, ContextMeter, DaemonStreamEvent, GenUiMode, RolloverReason,
    UiArtifactRef,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DaemonError;

use super::{DaemonState, MAX_IN_MEMORY_SESSIONS, MAX_MESSAGES_PER_SESSION};

/// Outcome of a persistent context rollover backed by [`animus_core::CoreRuntime`].
#[derive(Debug, Clone)]
pub struct DaemonRolloverOutcome {
    pub old_session_id: String,
    pub new_session: SessionState,
    pub handoff_summary: String,
    pub handoff: RolloverHandoff,
}

/// Message record kept in daemon session history (NEVER contains raw Tier 2 HTML).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMessage {
    pub turn: u32,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<UiArtifactRef>,
    pub timestamp: DateTime<Utc>,
}

/// Live per-session state tracked by `animus-daemon`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub provider: AcpProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub channel: Channel,
    pub cwd: String,
    #[serde(skip)]
    pub cwd_explicit: bool,
    pub genui_mode: GenUiMode,
    pub turn: u32,
    pub ui_emitted: bool,
    pub meter: ContextMeter,
    #[serde(default)]
    pub consecutive_low_cache_turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_over_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_summary: Option<String>,
    pub messages: Vec<SessionMessage>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl DaemonState {
    /// Appends a message to `sess.messages`, evicting oldest entries beyond [`MAX_MESSAGES_PER_SESSION`].
    pub fn push_session_message(sess: &mut SessionState, msg: SessionMessage) {
        sess.messages.push(msg);
        if sess.messages.len() > MAX_MESSAGES_PER_SESSION {
            let excess = sess.messages.len() - MAX_MESSAGES_PER_SESSION;
            sess.messages.drain(0..excess);
        }
    }

    /// Best-effort append to the channel-isolated append-only `journal.jsonl` for `session_id`.
    pub fn append_journal_entry(
        &self,
        session_id: &str,
        turn: u32,
        author: JournalAuthor,
        kind: JournalEntryKind,
        summary: String,
        artifact_refs: Vec<UiArtifactRef>,
    ) {
        let now = Utc::now();
        let entry = JournalEntry {
            entry_id: format!("jr-{}", uuid::Uuid::new_v4().simple()),
            session_id: session_id.to_string(),
            turn,
            author,
            kind,
            summary,
            artifact_refs,
            timestamp: now,
        };
        if let Err(err) = self
            .trace_store
            .journal_for(session_id)
            .and_then(|journal| journal.append(&entry))
        {
            tracing::warn!(
                session_id = %session_id,
                error = %err,
                "failed to append human journal entry"
            );
        }
    }

    /// Creates and registers a new session, emitting [`DaemonStreamEvent::SessionStarted`].
    pub async fn create_session(
        &self,
        session_id: Option<String>,
        genui_mode: Option<GenUiMode>,
        cwd: Option<String>,
        rolled_over_from: Option<String>,
        handoff_summary: Option<String>,
    ) -> SessionState {
        self.create_session_with_provider(
            session_id,
            genui_mode,
            cwd,
            rolled_over_from,
            handoff_summary,
            None,
        )
        .await
    }

    /// Creates and registers a new session bound to an explicit or default [`AcpProviderKind`].
    pub async fn create_session_with_provider(
        &self,
        session_id: Option<String>,
        genui_mode: Option<GenUiMode>,
        cwd: Option<String>,
        rolled_over_from: Option<String>,
        handoff_summary: Option<String>,
        provider: Option<AcpProviderKind>,
    ) -> SessionState {
        self.create_session_full(
            session_id,
            genui_mode,
            cwd,
            rolled_over_from,
            handoff_summary,
            provider,
            None,
        )
        .await
    }

    /// Creates and registers a new session with optional explicit provider and title.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_session_full(
        &self,
        session_id: Option<String>,
        genui_mode: Option<GenUiMode>,
        cwd: Option<String>,
        rolled_over_from: Option<String>,
        handoff_summary: Option<String>,
        provider: Option<AcpProviderKind>,
        title: Option<String>,
    ) -> SessionState {
        let cfg = self.current_config();
        let id = session_id.unwrap_or_else(|| format!("sess-{}", uuid::Uuid::new_v4().simple()));
        let mode = genui_mode.unwrap_or(cfg.genui.mode);
        let active_provider = provider.unwrap_or(cfg.acp.default_provider);
        let clean_title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let (resolved_cwd, cwd_explicit) = self.resolve_session_cwd(cwd);
        let now = Utc::now();
        let meter = ContextMeter {
            session_id: id.clone(),
            turn: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            context_window_tokens: 1_000_000,
            rollover_recommended: false,
        };
        let state = SessionState {
            session_id: id.clone(),
            acp_session_id: None,
            title: clean_title,
            provider: active_provider,
            model_tier: None,
            model: None,
            channel: self.spec.channel,
            cwd: resolved_cwd,
            cwd_explicit,
            genui_mode: mode,
            turn: 0,
            ui_emitted: false,
            meter,
            consecutive_low_cache_turns: 0,
            rolled_over_from,
            handoff_summary,
            messages: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        {
            let mut sessions = self.sessions.write().await;
            sessions.insert(id.clone(), state.clone());
            while sessions.len() > MAX_IN_MEMORY_SESSIONS {
                let evict_key = sessions
                    .iter()
                    .filter(|(k, _)| k.as_str() != id.as_str())
                    .min_by_key(|(_, s)| s.updated_at)
                    .map(|(k, _)| k.clone());
                match evict_key {
                    Some(key) => {
                        sessions.remove(&key);
                    }
                    None => break,
                }
            }
        }
        self.emit_event(DaemonStreamEvent::SessionStarted {
            session_id: id,
            channel: self.spec.channel,
            genui_mode: mode,
        });
        state
    }

    /// Executes a persistent `context_rollover` via [`animus_core::CoreRuntime`]:
    /// writes `<workspace>/.animus/working_context.md`, appends a rollover record to the
    /// channel-isolated append-only `journal.jsonl`, registers a fresh session, and broadcasts
    /// [`DaemonStreamEvent::SessionRollover`].
    pub async fn rollover_session(
        &self,
        session_id: &str,
        handoff_summary: Option<String>,
        reason: RolloverReason,
        create_if_missing: bool,
    ) -> Result<DaemonRolloverOutcome, DaemonError> {
        let old = match self.sessions.read().await.get(session_id).cloned() {
            Some(sess) => sess,
            None if create_if_missing => self.ensure_session(session_id).await,
            None => {
                return Err(DaemonError::NotFound(format!(
                    "session '{session_id}' not found"
                )));
            }
        };

        let summary = handoff_summary
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Rolled over from {} at turn {}", old.session_id, old.turn));

        let new_session_id = format!("sess-{}", uuid::Uuid::new_v4().simple());
        let workspace_dir = self.resolve_rollover_workspace(&old);

        let isolated_traces = self.core.open_trace_store(Some(&workspace_dir))?;
        let journal = isolated_traces.journal_for(&old.session_id)?;
        let verified_facts: Vec<String> = old
            .messages
            .iter()
            .rev()
            .take(5)
            .rev()
            .map(|m| {
                format!(
                    "[turn {} {}] {}",
                    m.turn,
                    m.role,
                    truncate_utf8_bytes(m.text.trim(), 160)
                )
            })
            .collect();
        let active_artifacts: Vec<String> = old
            .messages
            .iter()
            .filter_map(|m| m.artifact_ref.as_ref().map(|a| a.ui_artifact_id.clone()))
            .collect();
        let working_ctx = WorkingContext {
            session_id: old.session_id.clone(),
            goal: summary.clone(),
            verified_facts,
            active_decisions: vec![format!(
                "channel={} genui_mode={:?}",
                self.spec.channel, old.genui_mode
            )],
            open_questions: Vec::new(),
            next_steps: vec![format!("Continue cleanly in session {new_session_id}")],
            active_artifacts,
            updated_at: Utc::now(),
        };

        let handoff = perform_context_rollover(
            &workspace_dir,
            &journal,
            working_ctx,
            new_session_id.clone(),
            reason,
            old.meter.clone(),
        )?;

        self.close_session_acp_binding(&old.session_id).await;
        let _ = self.cancel_active_goal(&old.session_id).await;
        let _ = self.cancel_active_external_process(&old.session_id).await;

        let new_session = self
            .create_session_full(
                Some(new_session_id),
                Some(old.genui_mode),
                old.cwd_explicit.then_some(old.cwd),
                Some(old.session_id.clone()),
                Some(summary.clone()),
                Some(old.provider),
                old.title,
            )
            .await;

        self.emit_event(DaemonStreamEvent::SessionRollover {
            old_session_id: old.session_id.clone(),
            new_session_id: new_session.session_id.clone(),
            handoff_summary: summary.clone(),
        });

        Ok(DaemonRolloverOutcome {
            old_session_id: old.session_id,
            new_session,
            handoff_summary: summary,
            handoff,
        })
    }

    fn resolve_session_cwd(&self, cwd: Option<String>) -> (String, bool) {
        if let Some(raw) = cwd {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && trimmed != "." {
                return (trimmed.to_string(), true);
            }
        }
        let fallback = std::env::current_dir()
            .ok()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.spec.profile_dir.clone());
        (fallback.display().to_string(), false)
    }

    fn resolve_rollover_workspace(&self, sess: &SessionState) -> PathBuf {
        if sess.cwd_explicit {
            let candidate = PathBuf::from(sess.cwd.trim());
            if candidate.is_absolute() {
                let norm_traces = canonical_or_lexical(&self.spec.traces_dir);
                let norm_cand = canonical_or_lexical(&candidate);
                if norm_traces != norm_cand && !norm_traces.starts_with(&norm_cand) {
                    return candidate;
                }
            }
        }
        self.spec
            .profile_dir
            .join("workspaces")
            .join(sanitize_identifier(&sess.session_id, "default"))
    }

    /// Ensures a session exists for `session_id`, creating one lazily if absent.
    pub async fn ensure_session(&self, session_id: &str) -> SessionState {
        if let Some(existing) = self.sessions.read().await.get(session_id).cloned() {
            return existing;
        }
        self.create_session(Some(session_id.to_string()), None, None, None, None)
            .await
    }

    /// Deletes a session, cancelling any active goal or external subprocess and closing its
    /// persistent ACP subprocess binding.
    pub async fn delete_session(&self, session_id: &str) -> Result<(), DaemonError> {
        let existed = self.sessions.write().await.remove(session_id).is_some();
        let _ = self.cancel_active_goal(session_id).await;
        let _ = self.cancel_active_external_process(session_id).await;
        self.close_session_acp_binding(session_id).await;
        self.session_permission_policies
            .write()
            .await
            .remove(session_id);
        if !existed {
            return Err(DaemonError::NotFound(format!(
                "session '{session_id}' not found"
            )));
        }
        Ok(())
    }

    /// Marks `ui_emitted = true` on the targeted session (or the most recently updated session if None).
    pub async fn mark_ui_emitted(&self, session_id: Option<&str>) -> Option<(String, u32)> {
        let mut sessions = self.sessions.write().await;
        let target_key = if let Some(id) = session_id {
            if sessions.contains_key(id) {
                Some(id.to_string())
            } else {
                None
            }
        } else {
            sessions
                .iter()
                .max_by_key(|(_, s)| s.updated_at)
                .map(|(k, _)| k.clone())
        };

        if let Some(key) = target_key {
            if let Some(sess) = sessions.get_mut(&key) {
                sess.ui_emitted = true;
                sess.updated_at = Utc::now();
                return Some((sess.session_id.clone(), sess.turn));
            }
        }
        None
    }
}
