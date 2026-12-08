use std::collections::HashSet;
use std::path::{Path, PathBuf};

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

pub const MAX_ROLLOVER_SUMMARY_BYTES: usize = 1024;
pub const MAX_ROLLOVER_ACTIVE_ARTIFACTS: usize = 32;

#[derive(Debug, Clone)]
pub struct DaemonRolloverOutcome {
    pub old_session_id: String,
    pub new_session: SessionState,
    pub handoff_summary: String,
    pub handoff: RolloverHandoff,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMessage {
    pub turn: u32,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<UiArtifactRef>,
    pub timestamp: DateTime<Utc>,
}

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

fn bound_rollover_summary(handoff_summary: Option<String>, session_id: &str, turn: u32) -> String {
    let raw = handoff_summary
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Rolled over from {session_id} at turn {turn}"));
    truncate_utf8_bytes(&raw, MAX_ROLLOVER_SUMMARY_BYTES).to_string()
}

fn collect_bounded_active_artifacts(messages: &[SessionMessage]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut active_artifacts = Vec::new();
    for msg in messages {
        if let Some(artifact) = msg.artifact_ref.as_ref() {
            if seen.insert(artifact.ui_artifact_id.as_str()) {
                active_artifacts.push(artifact.ui_artifact_id.clone());
                if active_artifacts.len() >= MAX_ROLLOVER_ACTIVE_ARTIFACTS {
                    break;
                }
            }
        }
    }
    active_artifacts
}

fn resolve_rollover_workspace_paths(
    profile_dir: &Path,
    traces_dir: &Path,
    session_id: &str,
    cwd: &str,
    cwd_explicit: bool,
) -> PathBuf {
    if cwd_explicit {
        let candidate = PathBuf::from(cwd.trim());
        if candidate.is_absolute() {
            let is_symlink = std::fs::symlink_metadata(&candidate) // ASYNC-SYNC-OK: spawn_blocking
                .map(|meta| meta.file_type().is_symlink())
                .unwrap_or(false);
            if !is_symlink {
                let norm_traces = canonical_or_lexical(traces_dir);
                let norm_cand = canonical_or_lexical(&candidate);
                if norm_traces != norm_cand
                    && !norm_traces.starts_with(&norm_cand)
                    && !norm_cand.starts_with(&norm_traces)
                {
                    return candidate;
                }
            }
        }
    }
    profile_dir
        .join("workspaces")
        .join(sanitize_identifier(session_id, "default"))
}

impl DaemonState {
    pub fn push_session_message(sess: &mut SessionState, msg: SessionMessage) {
        sess.messages.push(msg);
        if sess.messages.len() > MAX_MESSAGES_PER_SESSION {
            let excess = sess.messages.len() - MAX_MESSAGES_PER_SESSION;
            sess.messages.drain(0..excess);
        }
    }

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

        let summary = bound_rollover_summary(handoff_summary, &old.session_id, old.turn);
        let new_session_id = format!("sess-{}", uuid::Uuid::new_v4().simple());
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
        let active_artifacts = collect_bounded_active_artifacts(&old.messages);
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

        let core = self.core.clone();
        let profile_dir = self.spec.profile_dir.clone();
        let traces_dir = self.spec.traces_dir.clone();
        let old_session_id = old.session_id.clone();
        let old_cwd = old.cwd.clone();
        let old_cwd_explicit = old.cwd_explicit;
        let old_meter = old.meter.clone();
        let blocking_new_session_id = new_session_id.clone();

        let handoff =
            tokio::task::spawn_blocking(move || -> Result<RolloverHandoff, DaemonError> {
                let workspace_dir = resolve_rollover_workspace_paths(
                    &profile_dir,
                    &traces_dir,
                    &old_session_id,
                    &old_cwd,
                    old_cwd_explicit,
                );
                let isolated_traces = core.open_trace_store(Some(&workspace_dir))?;
                let journal = isolated_traces.journal_for(&old_session_id)?;
                let handoff = perform_context_rollover(
                    &workspace_dir,
                    &journal,
                    working_ctx,
                    blocking_new_session_id,
                    reason,
                    old_meter,
                )?;
                Ok(handoff)
            })
            .await
            .map_err(|err| {
                DaemonError::Internal(format!("rollover blocking task failed: {err}"))
            })??;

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

    #[cfg(test)]
    fn resolve_rollover_workspace(&self, sess: &SessionState) -> PathBuf {
        resolve_rollover_workspace_paths(
            &self.spec.profile_dir,
            &self.spec.traces_dir,
            &sess.session_id,
            &sess.cwd,
            sess.cwd_explicit,
        )
    }

    pub async fn ensure_session(&self, session_id: &str) -> SessionState {
        if let Some(existing) = self.sessions.read().await.get(session_id).cloned() {
            return existing;
        }
        self.create_session(Some(session_id.to_string()), None, None, None, None)
            .await
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use animus_protocol::ProfileConfig;
    use std::sync::Arc;
    use tempfile::tempdir;

    fn test_daemon_state(home: &Path) -> Arc<DaemonState> {
        let spec = Channel::Stable.spec(home);
        let config = ProfileConfig::default();
        DaemonState::new(spec, config, None).expect("daemon state")
    }

    fn make_session(session_id: &str, cwd: &Path, cwd_explicit: bool) -> SessionState {
        let now = Utc::now();
        SessionState {
            session_id: session_id.to_string(),
            acp_session_id: None,
            title: None,
            provider: AcpProviderKind::default(),
            model: None,
            model_tier: None,
            channel: Channel::Stable,
            cwd: cwd.display().to_string(),
            cwd_explicit,
            genui_mode: GenUiMode::StrictGenUi,
            turn: 3,
            ui_emitted: false,
            meter: ContextMeter {
                session_id: session_id.to_string(),
                turn: 3,
                input_tokens: 100,
                output_tokens: 50,
                cache_read_tokens: 20,
                context_window_tokens: 1_000_000,
                rollover_recommended: false,
            },
            consecutive_low_cache_turns: 0,
            rolled_over_from: None,
            handoff_summary: None,
            messages: Vec::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rollover_workspace_rejects_symlink() {
        let home = tempdir().expect("tempdir");
        let state = test_daemon_state(home.path());
        let target_dir = home.path().join("real-workspace");
        std::fs::create_dir_all(&target_dir).expect("create target dir");
        let link_dir = home.path().join("link-workspace");
        std::os::unix::fs::symlink(&target_dir, &link_dir).expect("create symlink");

        let sess = make_session("sess-symlink", &link_dir, true);
        let resolved = state.resolve_rollover_workspace(&sess);
        let expected_fallback = state
            .spec
            .profile_dir
            .join("workspaces")
            .join("sess-symlink");
        assert_eq!(resolved, expected_fallback);
    }

    #[test]
    fn resolve_rollover_workspace_rejects_traces_dir_bidirectional_overlap() {
        let home = tempdir().expect("tempdir");
        let state = test_daemon_state(home.path());
        let nested_in_traces = state.spec.traces_dir.join("nested").join("workspace");
        std::fs::create_dir_all(&nested_in_traces).expect("create nested traces dir");
        let unrelated = home.path().join("unrelated-workspace");
        std::fs::create_dir_all(&unrelated).expect("create unrelated dir");

        let expected_fallback = state
            .spec
            .profile_dir
            .join("workspaces")
            .join("sess-overlap");

        let sess_nested = make_session("sess-overlap", &nested_in_traces, true);
        assert_eq!(
            state.resolve_rollover_workspace(&sess_nested),
            expected_fallback
        );

        let sess_same = make_session("sess-overlap", &state.spec.traces_dir, true);
        assert_eq!(
            state.resolve_rollover_workspace(&sess_same),
            expected_fallback
        );

        let sess_parent = make_session("sess-overlap", &state.spec.profile_dir, true);
        assert_eq!(
            state.resolve_rollover_workspace(&sess_parent),
            expected_fallback
        );

        let sess_valid = make_session("sess-overlap", &unrelated, true);
        assert_eq!(state.resolve_rollover_workspace(&sess_valid), unrelated);
    }

    #[test]
    fn bound_rollover_summary_truncates_utf8_safely() {
        let straddling = format!("{}中end", "a".repeat(MAX_ROLLOVER_SUMMARY_BYTES - 1));
        let bounded = bound_rollover_summary(Some(straddling), "sess-1", 2);
        assert_eq!(bounded.len(), MAX_ROLLOVER_SUMMARY_BYTES - 1);
        assert!(bounded.is_char_boundary(bounded.len()));
        assert!(bounded.chars().all(|c| c == 'a'));

        let cjk = "界".repeat(MAX_ROLLOVER_SUMMARY_BYTES);
        let bounded_cjk = bound_rollover_summary(Some(cjk), "sess-1", 2);
        assert!(bounded_cjk.len() <= MAX_ROLLOVER_SUMMARY_BYTES);
        assert_eq!(bounded_cjk.len() % 3, 0);
    }

    #[test]
    fn collect_bounded_active_artifacts_deduplicates_and_caps() {
        let now = Utc::now();
        let mut messages = Vec::new();
        for idx in 0..45 {
            let id = format!("art-{idx:02}");
            for _ in 0..2 {
                messages.push(SessionMessage {
                    turn: idx,
                    role: "assistant".to_string(),
                    text: "ok".to_string(),
                    artifact_ref: Some(UiArtifactRef {
                        ui_artifact_id: id.clone(),
                        summary: "s".to_string(),
                        kind: None,
                        content_sha256: None,
                    }),
                    timestamp: now,
                });
            }
        }

        let artifacts = collect_bounded_active_artifacts(&messages);
        assert_eq!(artifacts.len(), MAX_ROLLOVER_ACTIVE_ARTIFACTS);
        assert_eq!(artifacts.first().map(String::as_str), Some("art-00"));
        assert_eq!(artifacts.last().map(String::as_str), Some("art-31"));
        let unique: HashSet<&str> = artifacts.iter().map(String::as_str).collect();
        assert_eq!(unique.len(), MAX_ROLLOVER_ACTIVE_ARTIFACTS);
    }

    #[tokio::test]
    async fn rollover_session_bounds_summary_and_artifacts_via_spawn_blocking() {
        let home = tempdir().expect("tempdir");
        let state = test_daemon_state(home.path());
        let workspace = home.path().join("project-ws");
        std::fs::create_dir_all(&workspace).expect("create workspace");

        let created = state
            .create_session(
                Some("sess-rollover".to_string()),
                None,
                Some(workspace.display().to_string()),
                None,
                None,
            )
            .await;

        {
            let mut sessions = state.sessions.write().await;
            if let Some(sess) = sessions.get_mut(&created.session_id) {
                for idx in 0..40u32 {
                    DaemonState::push_session_message(
                        sess,
                        SessionMessage {
                            turn: idx,
                            role: "assistant".to_string(),
                            text: "msg".to_string(),
                            artifact_ref: Some(UiArtifactRef {
                                ui_artifact_id: format!("ui-art-{idx:02}"),
                                summary: "summary".to_string(),
                                kind: None,
                                content_sha256: None,
                            }),
                            timestamp: Utc::now(),
                        },
                    );
                }
            }
        }

        let long_summary = format!("{}🚀tail", "x".repeat(MAX_ROLLOVER_SUMMARY_BYTES - 1));
        let outcome = state
            .rollover_session(
                &created.session_id,
                Some(long_summary),
                RolloverReason::KvCacheCollapse,
                false,
            )
            .await
            .expect("rollover succeeds");

        assert_eq!(
            outcome.handoff_summary.len(),
            MAX_ROLLOVER_SUMMARY_BYTES - 1
        );
        let working_ctx_md =
            std::fs::read_to_string(workspace.join(".animus").join("working_context.md"))
                .expect("read working_context.md");
        assert!(working_ctx_md.contains("ui-art-00"));
        assert!(working_ctx_md.contains("ui-art-31"));
        assert!(!working_ctx_md.contains("ui-art-32"));
    }
}
