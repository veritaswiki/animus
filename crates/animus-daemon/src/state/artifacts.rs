mod io;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use animus_core::fs_util::{ensure_private_dir, write_private_bytes};
use animus_protocol::security::sha256_hex;
use animus_protocol::{UiArtifactKind, UiArtifactRef};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DaemonError;

use self::io::{
    read_bounded_regular_file, validate_artifact_id, validate_artifact_meta,
    MAX_ARTIFACT_DATA_BYTES, MAX_ARTIFACT_META_BYTES,
};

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

    pub fn put_html(&self, html: &str, summary: &str) -> Result<UiArtifactRef, DaemonError> {
        self.put_bytes(
            UiArtifactKind::HtmlWidget,
            "html",
            "text/html; charset=utf-8",
            html.as_bytes(),
            summary,
        )
    }

    pub fn put_json(
        &self,
        kind: UiArtifactKind,
        payload: &serde_json::Value,
        summary: &str,
    ) -> Result<UiArtifactRef, DaemonError> {
        let bytes = serde_json::to_vec_pretty(payload)?;
        self.put_bytes(
            kind,
            "json",
            "application/json; charset=utf-8",
            &bytes,
            summary,
        )
    }

    fn put_bytes(
        &self,
        kind: UiArtifactKind,
        ext: &str,
        content_type: &str,
        bytes: &[u8],
        summary: &str,
    ) -> Result<UiArtifactRef, DaemonError> {
        if bytes.len() > MAX_ARTIFACT_DATA_BYTES {
            return Err(DaemonError::BadRequest(format!(
                "artifact payload exceeds maximum size of {MAX_ARTIFACT_DATA_BYTES} bytes"
            )));
        }
        let id = format!("ui-{}", uuid::Uuid::new_v4().simple());
        let hash = sha256_hex(bytes);
        let filename = format!("{id}.{ext}");
        write_private_bytes(&self.root_dir.join(&filename), bytes)?;

        let meta = StoredArtifactMeta {
            ui_artifact_id: id.clone(),
            summary: summary.to_string(),
            kind,
            content_type: content_type.to_string(),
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

    pub fn get(&self, id: &str) -> Result<(StoredArtifactMeta, Vec<u8>), DaemonError> {
        validate_artifact_id(id)?;
        let meta_path = self.root_dir.join(format!("{id}.meta.json"));
        let meta_bytes = read_bounded_regular_file(
            &meta_path,
            MAX_ARTIFACT_META_BYTES,
            &format!("artifact '{id}'"),
        )?;
        let meta: StoredArtifactMeta = serde_json::from_slice(&meta_bytes)?;
        validate_artifact_meta(id, &meta)?;
        let data_path = self.root_dir.join(&meta.filename);
        let data = read_bounded_regular_file(
            &data_path,
            MAX_ARTIFACT_DATA_BYTES,
            &format!("artifact '{id}' payload"),
        )?;
        if sha256_hex(&data) != meta.content_sha256 {
            return Err(DaemonError::SecurityViolation(format!(
                "artifact '{id}' content hash mismatch"
            )));
        }
        Ok((meta, data))
    }
}
