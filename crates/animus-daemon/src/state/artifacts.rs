//! Channel-isolated out-of-band Tier 2 UI artifact storage (`<profile_dir>/artifacts/`).
//!
//! Guarantees Tier 2 HTML widgets and structured UI payloads are persisted atomically with
//! POSIX `0600` permissions while returning only trajectory-safe [`UiArtifactRef`] handles.

use std::fs;
use std::path::{Path, PathBuf};

use animus_core::fs_util::{ensure_private_dir, write_private_bytes};
use animus_protocol::security::sha256_hex;
use animus_protocol::{UiArtifactKind, UiArtifactRef};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DaemonError;

/// Persisted artifact entry on disk inside channel-isolated `<profile_dir>/artifacts/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredArtifactMeta {
    pub ui_artifact_id: String,
    pub summary: String,
    pub kind: UiArtifactKind,
    pub content_type: String,
    pub content_sha256: String,
    pub filename: String,
    pub created_at: DateTime<Utc>,
}

/// Channel-isolated out-of-band artifact store.
///
/// Guarantees Tier 2 HTML widgets are written to disk under `<profile_dir>/artifacts/`
/// and ONLY [`UiArtifactRef`] is returned to the model trajectory.
#[derive(Debug, Clone)]
pub struct ArtifactStore {
    root_dir: PathBuf,
}

impl ArtifactStore {
    pub fn new(profile_dir: &Path) -> Result<Self, DaemonError> {
        let root_dir = profile_dir.join("artifacts");
        ensure_private_dir(&root_dir)?;
        Ok(Self { root_dir })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Persists a raw Tier 2 HTML widget atomically (`0600`) and returns a trajectory-safe [`UiArtifactRef`].
    pub fn put_html(&self, html: &str, summary: &str) -> Result<UiArtifactRef, DaemonError> {
        let id = format!("ui-{}", uuid::Uuid::new_v4().simple());
        let hash = sha256_hex(html.as_bytes());
        let filename = format!("{id}.html");
        write_private_bytes(&self.root_dir.join(&filename), html.as_bytes())?;

        let meta = StoredArtifactMeta {
            ui_artifact_id: id.clone(),
            summary: summary.to_string(),
            kind: UiArtifactKind::HtmlWidget,
            content_type: "text/html; charset=utf-8".to_string(),
            content_sha256: hash.clone(),
            filename,
            created_at: Utc::now(),
        };
        write_private_bytes(
            &self.root_dir.join(format!("{id}.meta.json")),
            &serde_json::to_vec_pretty(&meta)?,
        )?;

        Ok(UiArtifactRef {
            ui_artifact_id: id,
            summary: summary.to_string(),
            kind: Some(UiArtifactKind::HtmlWidget),
            content_sha256: Some(hash),
        })
    }

    /// Persists a structured JSON UI payload (`CardSchema` or `UiTemplate`) atomically (`0600`).
    pub fn put_json(
        &self,
        kind: UiArtifactKind,
        payload: &serde_json::Value,
        summary: &str,
    ) -> Result<UiArtifactRef, DaemonError> {
        let id = format!("ui-{}", uuid::Uuid::new_v4().simple());
        let bytes = serde_json::to_vec_pretty(payload)?;
        let hash = sha256_hex(&bytes);
        let filename = format!("{id}.json");
        write_private_bytes(&self.root_dir.join(&filename), &bytes)?;

        let meta = StoredArtifactMeta {
            ui_artifact_id: id.clone(),
            summary: summary.to_string(),
            kind,
            content_type: "application/json; charset=utf-8".to_string(),
            content_sha256: hash.clone(),
            filename,
            created_at: Utc::now(),
        };
        write_private_bytes(
            &self.root_dir.join(format!("{id}.meta.json")),
            &serde_json::to_vec_pretty(&meta)?,
        )?;

        Ok(UiArtifactRef {
            ui_artifact_id: id,
            summary: summary.to_string(),
            kind: Some(kind),
            content_sha256: Some(hash),
        })
    }

    /// Loads stored artifact metadata and raw bytes by `ui_artifact_id` (path-traversal safe).
    pub fn get(&self, id: &str) -> Result<(StoredArtifactMeta, Vec<u8>), DaemonError> {
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DaemonError::BadRequest(format!(
                "invalid artifact id '{id}'"
            )));
        }
        let meta_path = self.root_dir.join(format!("{id}.meta.json"));
        if !meta_path.exists() {
            return Err(DaemonError::NotFound(format!("artifact '{id}' not found")));
        }
        let meta: StoredArtifactMeta = serde_json::from_slice(&fs::read(meta_path)?)?;
        let data = fs::read(self.root_dir.join(&meta.filename))?;
        Ok((meta, data))
    }
}
