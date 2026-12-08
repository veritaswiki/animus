use std::path::{Path, PathBuf};

use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use animus_protocol::{AttentionFrameSlot, MemorySlotKind};
use async_trait::async_trait;
use tokio::io::AsyncReadExt;

use crate::ai_memory::{build_active_goal_slot, compile_attention_frame};
use crate::error::CoreError;
use crate::memory::spi::{
    validate_writeback_gate, CompiledMemoryFrame, MemoryCapabilities, MemoryCompileInput,
    MemoryDerefBundle, MemoryDerefInput, MemoryFeedbackInput, MemoryProvider, MemoryProviderHealth,
    MemoryQuery, MemoryRecord, MemoryWriteCandidate, MemoryWriteOutcome,
    DEFAULT_SESSION_FRAME_MAX_BYTES,
};

pub const WORKING_CONTEXT_REF_URI: &str = "session://working-context";

const MAX_WORKING_CONTEXT_READ_BYTES: usize = 64 * 1024;

async fn read_working_context_bounded(
    path: &Path,
    max_bytes: usize,
) -> Result<(String, bool), CoreError> {
    if let Some(parent) = path.parent() {
        match tokio::fs::symlink_metadata(parent).await {
            Ok(parent_meta) => {
                if parent_meta.file_type().is_symlink() {
                    return Err(CoreError::MemoryError(
                        "refusing to read working context from symlinked .animus directory"
                            .to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(CoreError::MemoryError(format!(
                    "failed to inspect working context directory: {err}"
                )));
            }
        }
    }

    let file_meta = tokio::fs::symlink_metadata(path).await.map_err(|err| {
        CoreError::MemoryError(format!("failed to inspect working context: {err}"))
    })?;
    if file_meta.file_type().is_symlink() || !file_meta.file_type().is_file() {
        return Err(CoreError::MemoryError(
            "refusing to read non-regular or symlinked working_context.md".to_string(),
        ));
    }

    let cap = max_bytes.min(MAX_WORKING_CONTEXT_READ_BYTES);
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|err| CoreError::MemoryError(format!("failed to open working context: {err}")))?;
    let mut buf = Vec::with_capacity(cap.min(4096));
    file.take((cap as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .await
        .map_err(|err| CoreError::MemoryError(format!("failed to read working context: {err}")))?;

    let truncated = buf.len() > cap;
    let raw_slice = if truncated {
        buf.get(..cap).unwrap_or(buf.as_slice())
    } else {
        buf.as_slice()
    };

    let content = match std::str::from_utf8(raw_slice) {
        Ok(valid) => valid.to_string(),
        Err(err) if truncated && err.error_len().is_none() => {
            let valid_prefix = raw_slice.get(..err.valid_up_to()).unwrap_or_default();
            std::str::from_utf8(valid_prefix)
                .map(str::to_string)
                .map_err(|utf8_err| {
                    CoreError::MemoryError(format!(
                        "working context contains invalid UTF-8: {utf8_err}"
                    ))
                })?
        }
        Err(err) => {
            return Err(CoreError::MemoryError(format!(
                "working context contains invalid UTF-8: {err}"
            )));
        }
    };

    Ok((content, truncated))
}

#[derive(Debug, Clone)]
pub struct SessionFrameProvider {
    provider_id: String,
    default_identity_slots: Vec<AttentionFrameSlot>,
    default_workspace_root: Option<PathBuf>,
    max_bytes: usize,
}

impl Default for SessionFrameProvider {
    fn default() -> Self {
        Self::new(Vec::new(), None)
    }
}

impl SessionFrameProvider {
    pub fn new(
        default_identity_slots: Vec<AttentionFrameSlot>,
        default_workspace_root: Option<PathBuf>,
    ) -> Self {
        Self {
            provider_id: "session-frame-fallback".to_string(),
            default_identity_slots,
            default_workspace_root,
            max_bytes: DEFAULT_SESSION_FRAME_MAX_BYTES,
        }
    }

    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes.clamp(1, DEFAULT_SESSION_FRAME_MAX_BYTES);
        self
    }

    fn resolve_working_context_path(&self, override_root: Option<&PathBuf>) -> Option<PathBuf> {
        override_root
            .or(self.default_workspace_root.as_ref())
            .map(|root| root.join(".animus").join("working_context.md"))
    }
}

#[async_trait]
impl MemoryProvider for SessionFrameProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn capabilities(&self) -> MemoryCapabilities {
        MemoryCapabilities {
            supports_compile_context: true,
            supports_recall: false,
            supports_deref: true,
            supports_writeback: false,
            supports_feedback: false,
            read_only: true,
            max_active_rules: None,
            session_start_max_bytes: Some(self.max_bytes),
        }
    }

    async fn health(&self) -> Result<MemoryProviderHealth, CoreError> {
        Ok(MemoryProviderHealth {
            provider_id: self.provider_id.clone(),
            healthy: true,
            latency_ms: 0,
            detail: Some("zero-dependency Layer 1 session frame fallback".to_string()),
        })
    }

    async fn compile_context(
        &self,
        input: &MemoryCompileInput,
    ) -> Result<CompiledMemoryFrame, CoreError> {
        let budget = input
            .max_bytes
            .min(self.max_bytes)
            .clamp(1, DEFAULT_SESSION_FRAME_MAX_BYTES);

        let mut candidates = if input.identity_slots.is_empty() {
            self.default_identity_slots.clone()
        } else {
            input.identity_slots.clone()
        };

        if let Some(goal) = input
            .active_goal
            .as_deref()
            .filter(|g| !g.trim().is_empty())
        {
            candidates.push(build_active_goal_slot(
                "slot-active-goal",
                goal.trim(),
                95,
                Some("session://active-goal".to_string()),
            ));
        }

        if let Some(wc_path) = self.resolve_working_context_path(input.workspace_root.as_ref()) {
            if let Ok((raw, _truncated)) =
                read_working_context_bounded(&wc_path, MAX_WORKING_CONTEXT_READ_BYTES).await
            {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    let bounded = truncate_utf8_bytes(trimmed, budget.min(1024)).to_string();
                    let byte_len = bounded.len();
                    candidates.push(AttentionFrameSlot {
                        slot_id: "slot-working-context".to_string(),
                        kind: MemorySlotKind::RecentOutcome,
                        priority: 80,
                        utility_score: 0.9,
                        byte_len,
                        stable_prefix: false,
                        content: bounded,
                        source_ref: Some(WORKING_CONTEXT_REF_URI.to_string()),
                    });
                }
            }
        }

        let frame = compile_attention_frame(candidates, budget);
        if !frame.validate_budget() {
            return Err(CoreError::BudgetExceeded {
                actual_bytes: frame.used_bytes,
                max_bytes: frame.max_bytes,
            });
        }

        let prefix_unchanged = input
            .known_prefix_hash
            .as_deref()
            .is_some_and(|known| known == frame.prefix_hash);

        Ok(CompiledMemoryFrame {
            frame,
            prefix_unchanged,
            provider_id: self.provider_id.clone(),
        })
    }

    async fn recall(&self, _query: &MemoryQuery) -> Result<Vec<MemoryRecord>, CoreError> {
        Ok(Vec::new())
    }

    async fn deref(&self, input: &MemoryDerefInput) -> Result<MemoryDerefBundle, CoreError> {
        if input.ref_uri != WORKING_CONTEXT_REF_URI {
            return Err(CoreError::MemoryError(format!(
                "session frame fallback cannot deref unknown URI '{}'",
                input.ref_uri
            )));
        }

        let Some(wc_path) = self.resolve_working_context_path(None) else {
            return Err(CoreError::MemoryError(
                "session frame fallback has no workspace_root configured for working_context.md"
                    .to_string(),
            ));
        };

        let (content, truncated) =
            read_working_context_bounded(&wc_path, input.effective_byte_limit()).await?;
        let byte_len = content.len();
        let content_sha256 = sha256_hex(content.as_bytes());

        Ok(MemoryDerefBundle {
            ref_uri: input.ref_uri.clone(),
            content,
            byte_len,
            truncated,
            content_sha256,
        })
    }

    async fn assert_learning(
        &self,
        candidate: &MemoryWriteCandidate,
    ) -> Result<MemoryWriteOutcome, CoreError> {
        if let Err(reason) = validate_writeback_gate(candidate) {
            return Ok(MemoryWriteOutcome::Blocked {
                provider_id: self.provider_id.clone(),
                reason,
            });
        }
        Ok(MemoryWriteOutcome::SkippedReadOnly {
            provider_id: self.provider_id.clone(),
        })
    }

    async fn record_feedback(&self, _input: &MemoryFeedbackInput) -> Result<(), CoreError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn oversized_working_context_is_bounded_in_compile_and_deref() {
        let dir = tempfile::tempdir().expect("tempdir");
        let animus_dir = dir.path().join(".animus");
        tokio::fs::create_dir_all(&animus_dir)
            .await
            .expect("create .animus");
        let wc_path = animus_dir.join("working_context.md");
        let oversized = "x".repeat(MAX_WORKING_CONTEXT_READ_BYTES + 8192);
        tokio::fs::write(&wc_path, &oversized)
            .await
            .expect("write oversized working_context.md");

        let (bounded_raw, bounded_truncated) =
            read_working_context_bounded(&wc_path, MAX_WORKING_CONTEXT_READ_BYTES * 2)
                .await
                .expect("bounded read");
        assert!(bounded_truncated);
        assert_eq!(bounded_raw.len(), MAX_WORKING_CONTEXT_READ_BYTES);

        let provider = SessionFrameProvider::new(Vec::new(), Some(dir.path().to_path_buf()));
        let compiled = provider
            .compile_context(&MemoryCompileInput {
                workspace_root: Some(dir.path().to_path_buf()),
                ..MemoryCompileInput::default()
            })
            .await
            .expect("compile_context");
        assert!(compiled.frame.validate_budget());
        let slot = compiled
            .frame
            .slots
            .iter()
            .find(|s| s.slot_id == "slot-working-context")
            .expect("working context slot");
        assert!(slot.byte_len <= 1024);
        assert_eq!(slot.byte_len, slot.content.len());

        let bundle = provider
            .deref(&MemoryDerefInput {
                ref_uri: WORKING_CONTEXT_REF_URI.to_string(),
                byte_limit: 4096,
            })
            .await
            .expect("deref");
        assert!(bundle.truncated);
        assert_eq!(bundle.byte_len, 4096);
        assert_eq!(bundle.content.len(), 4096);
        assert_eq!(bundle.content_sha256, sha256_hex(bundle.content.as_bytes()));
    }

    #[tokio::test]
    async fn multibyte_utf8_truncation_preserves_char_boundaries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let animus_dir = dir.path().join(".animus");
        tokio::fs::create_dir_all(&animus_dir)
            .await
            .expect("create .animus");
        let wc_path = animus_dir.join("working_context.md");
        let payload = "🦀".repeat(500);
        tokio::fs::write(&wc_path, &payload)
            .await
            .expect("write utf8 working_context.md");

        let provider = SessionFrameProvider::new(Vec::new(), Some(dir.path().to_path_buf()));
        let bundle = provider
            .deref(&MemoryDerefInput {
                ref_uri: WORKING_CONTEXT_REF_URI.to_string(),
                byte_limit: 101,
            })
            .await
            .expect("deref");
        assert!(bundle.truncated);
        assert_eq!(bundle.byte_len, 100);
        assert_eq!(bundle.content, "🦀".repeat(25));
        assert_eq!(bundle.content_sha256, sha256_hex(bundle.content.as_bytes()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinked_working_context_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let animus_dir = dir.path().join(".animus");
        tokio::fs::create_dir_all(&animus_dir)
            .await
            .expect("create .animus");
        let outside_file = dir.path().join("outside.md");
        tokio::fs::write(&outside_file, "sensitive-file-content")
            .await
            .expect("write outside file");
        let symlink_path = animus_dir.join("working_context.md");
        tokio::fs::symlink(&outside_file, &symlink_path)
            .await
            .expect("symlink working_context.md");

        let provider = SessionFrameProvider::new(Vec::new(), Some(dir.path().to_path_buf()));
        let compiled = provider
            .compile_context(&MemoryCompileInput {
                workspace_root: Some(dir.path().to_path_buf()),
                ..MemoryCompileInput::default()
            })
            .await
            .expect("compile_context ignores symlinked file");
        assert!(compiled
            .frame
            .slots
            .iter()
            .all(|s| s.slot_id != "slot-working-context"));

        let deref_err = provider
            .deref(&MemoryDerefInput {
                ref_uri: WORKING_CONTEXT_REF_URI.to_string(),
                byte_limit: 1024,
            })
            .await
            .expect_err("deref must reject symlinked working_context.md");
        assert!(matches!(deref_err, CoreError::MemoryError(_)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinked_animus_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside_dir = dir.path().join("outside_animus");
        tokio::fs::create_dir_all(&outside_dir)
            .await
            .expect("create outside_animus");
        tokio::fs::write(
            outside_dir.join("working_context.md"),
            "sensitive-dir-content",
        )
        .await
        .expect("write outside working_context.md");
        let animus_symlink = dir.path().join(".animus");
        tokio::fs::symlink(&outside_dir, &animus_symlink)
            .await
            .expect("symlink .animus");

        let provider = SessionFrameProvider::new(Vec::new(), Some(dir.path().to_path_buf()));
        let compiled = provider
            .compile_context(&MemoryCompileInput {
                workspace_root: Some(dir.path().to_path_buf()),
                ..MemoryCompileInput::default()
            })
            .await
            .expect("compile_context ignores symlinked .animus dir");
        assert!(compiled
            .frame
            .slots
            .iter()
            .all(|s| s.slot_id != "slot-working-context"));

        let deref_err = provider
            .deref(&MemoryDerefInput {
                ref_uri: WORKING_CONTEXT_REF_URI.to_string(),
                byte_limit: 1024,
            })
            .await
            .expect_err("deref must reject symlinked .animus directory");
        assert!(matches!(deref_err, CoreError::MemoryError(_)));
    }
}
