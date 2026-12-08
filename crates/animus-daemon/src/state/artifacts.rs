use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

use animus_core::fs_util::{ensure_private_dir, write_private_bytes};
use animus_protocol::security::sha256_hex;
use animus_protocol::{UiArtifactKind, UiArtifactRef};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DaemonError;

const MAX_ARTIFACT_ID_LEN: usize = 128;
const MAX_ARTIFACT_META_BYTES: usize = 64 * 1024;
const MAX_ARTIFACT_DATA_BYTES: usize = 4 * 1024 * 1024;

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

fn read_bounded_regular_file(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, DaemonError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err(DaemonError::NotFound(format!("{label} not found")));
        }
        Err(err) => return Err(DaemonError::Io(err)),
    };
    if !metadata.file_type().is_file() {
        return Err(DaemonError::SecurityViolation(format!(
            "{label} is not a regular file"
        )));
    }
    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    fs::File::open(path)?.take(limit).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(DaemonError::SecurityViolation(format!(
            "{label} exceeds maximum size of {max_bytes} bytes"
        )));
    }
    Ok(buf)
}

fn validate_artifact_meta(id: &str, meta: &StoredArtifactMeta) -> Result<(), DaemonError> {
    if meta.ui_artifact_id != id {
        return Err(DaemonError::SecurityViolation(format!(
            "artifact metadata id mismatch for '{id}'"
        )));
    }
    let filename = &meta.filename;
    let is_expected = *filename == format!("{id}.html") || *filename == format!("{id}.json");
    let path = Path::new(filename);
    let components: Vec<Component<'_>> = path.components().collect();
    let is_single_normal = matches!(components.as_slice(), [Component::Normal(_)]);
    if !is_expected
        || !is_single_normal
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
        || path.is_absolute()
    {
        return Err(DaemonError::SecurityViolation(format!(
            "unsafe artifact filename '{filename}' for '{id}'"
        )));
    }
    Ok(())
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
        let bytes = html.as_bytes();
        if bytes.len() > MAX_ARTIFACT_DATA_BYTES {
            return Err(DaemonError::BadRequest(format!(
                "artifact payload exceeds maximum size of {MAX_ARTIFACT_DATA_BYTES} bytes"
            )));
        }
        let id = format!("ui-{}", uuid::Uuid::new_v4().simple());
        let hash = sha256_hex(bytes);
        let filename = format!("{id}.html");
        write_private_bytes(&self.root_dir.join(&filename), bytes)?;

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

    pub fn put_json(
        &self,
        kind: UiArtifactKind,
        payload: &serde_json::Value,
        summary: &str,
    ) -> Result<UiArtifactRef, DaemonError> {
        let bytes = serde_json::to_vec_pretty(payload)?;
        if bytes.len() > MAX_ARTIFACT_DATA_BYTES {
            return Err(DaemonError::BadRequest(format!(
                "artifact payload exceeds maximum size of {MAX_ARTIFACT_DATA_BYTES} bytes"
            )));
        }
        let id = format!("ui-{}", uuid::Uuid::new_v4().simple());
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

    pub fn get(&self, id: &str) -> Result<(StoredArtifactMeta, Vec<u8>), DaemonError> {
        if id.is_empty()
            || id.len() > MAX_ARTIFACT_ID_LEN
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DaemonError::BadRequest(format!(
                "invalid artifact id '{id}'"
            )));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn write_meta(
        store: &ArtifactStore,
        id: &str,
        meta: &StoredArtifactMeta,
    ) -> Result<(), DaemonError> {
        let bytes = serde_json::to_vec_pretty(meta)?;
        fs::write(store.root_dir().join(format!("{id}.meta.json")), bytes)?;
        Ok(())
    }

    #[test]
    fn roundtrip_html_and_json_succeeds() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store = ArtifactStore::new(dir.path())?;

        let html_ref = store.put_html("<div>ok</div>", "sample html")?;
        let (html_meta, html_bytes) = store.get(&html_ref.ui_artifact_id)?;
        assert_eq!(html_meta.ui_artifact_id, html_ref.ui_artifact_id);
        assert_eq!(html_bytes, b"<div>ok</div>");

        let json_ref = store.put_json(
            UiArtifactKind::HtmlWidget,
            &serde_json::json!({"hello": "world"}),
            "sample json",
        )?;
        let (json_meta, json_bytes) = store.get(&json_ref.ui_artifact_id)?;
        assert_eq!(json_meta.ui_artifact_id, json_ref.ui_artifact_id);
        let parsed: serde_json::Value = serde_json::from_slice(&json_bytes)?;
        assert_eq!(parsed["hello"], "world");
        Ok(())
    }

    #[test]
    fn rejects_oversized_artifact_id() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store = ArtifactStore::new(dir.path())?;
        let long_id = "a".repeat(MAX_ARTIFACT_ID_LEN + 1);
        assert!(matches!(
            store.get(&long_id),
            Err(DaemonError::BadRequest(_))
        ));
        Ok(())
    }

    #[test]
    fn rejects_traversal_and_absolute_meta_filename() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store = ArtifactStore::new(dir.path())?;
        let secret_path = dir.path().join("secret.txt");
        fs::write(&secret_path, b"top-secret")?;

        for bad_filename in ["../secret.txt", "/etc/passwd", "other.html"] {
            let id = "ui-traversal-test";
            let meta = StoredArtifactMeta {
                ui_artifact_id: id.to_string(),
                summary: "bad".to_string(),
                kind: UiArtifactKind::HtmlWidget,
                content_type: "text/html; charset=utf-8".to_string(),
                content_sha256: sha256_hex(b"top-secret"),
                filename: bad_filename.to_string(),
                created_at: Utc::now(),
            };
            write_meta(&store, id, &meta)?;
            assert!(
                matches!(store.get(id), Err(DaemonError::SecurityViolation(_))),
                "expected SecurityViolation for filename '{bad_filename}'"
            );
        }

        let mismatched_id = "ui-mismatch-test";
        let meta = StoredArtifactMeta {
            ui_artifact_id: "ui-other".to_string(),
            summary: "bad".to_string(),
            kind: UiArtifactKind::HtmlWidget,
            content_type: "text/html; charset=utf-8".to_string(),
            content_sha256: sha256_hex(b"ok"),
            filename: format!("{mismatched_id}.html"),
            created_at: Utc::now(),
        };
        write_meta(&store, mismatched_id, &meta)?;
        assert!(matches!(
            store.get(mismatched_id),
            Err(DaemonError::SecurityViolation(_))
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_metadata_and_data_files() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir()?;
        let store = ArtifactStore::new(dir.path())?;

        let target = dir.path().join("outside.html");
        fs::write(&target, b"<p>outside</p>")?;

        let sym_meta_id = "ui-sym-meta";
        let real_meta = dir.path().join("real.meta.json");
        let meta = StoredArtifactMeta {
            ui_artifact_id: sym_meta_id.to_string(),
            summary: "sym".to_string(),
            kind: UiArtifactKind::HtmlWidget,
            content_type: "text/html; charset=utf-8".to_string(),
            content_sha256: sha256_hex(b"<p>outside</p>"),
            filename: format!("{sym_meta_id}.html"),
            created_at: Utc::now(),
        };
        fs::write(&real_meta, serde_json::to_vec_pretty(&meta)?)?;
        symlink(
            &real_meta,
            store.root_dir().join(format!("{sym_meta_id}.meta.json")),
        )?;
        assert!(matches!(
            store.get(sym_meta_id),
            Err(DaemonError::SecurityViolation(_))
        ));

        let sym_data_id = "ui-sym-data";
        let data_meta = StoredArtifactMeta {
            ui_artifact_id: sym_data_id.to_string(),
            summary: "sym".to_string(),
            kind: UiArtifactKind::HtmlWidget,
            content_type: "text/html; charset=utf-8".to_string(),
            content_sha256: sha256_hex(b"<p>outside</p>"),
            filename: format!("{sym_data_id}.html"),
            created_at: Utc::now(),
        };
        write_meta(&store, sym_data_id, &data_meta)?;
        symlink(
            &target,
            store.root_dir().join(format!("{sym_data_id}.html")),
        )?;
        assert!(matches!(
            store.get(sym_data_id),
            Err(DaemonError::SecurityViolation(_))
        ));
        Ok(())
    }

    #[test]
    fn rejects_oversized_payload_on_put_and_get() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store = ArtifactStore::new(dir.path())?;

        let oversized = "x".repeat(MAX_ARTIFACT_DATA_BYTES + 1);
        assert!(matches!(
            store.put_html(&oversized, "too large"),
            Err(DaemonError::BadRequest(_))
        ));

        let id = "ui-oversized-on-disk";
        let data_bytes = vec![b'a'; MAX_ARTIFACT_DATA_BYTES + 1];
        fs::write(store.root_dir().join(format!("{id}.html")), &data_bytes)?;
        let meta = StoredArtifactMeta {
            ui_artifact_id: id.to_string(),
            summary: "oversized".to_string(),
            kind: UiArtifactKind::HtmlWidget,
            content_type: "text/html; charset=utf-8".to_string(),
            content_sha256: sha256_hex(&data_bytes),
            filename: format!("{id}.html"),
            created_at: Utc::now(),
        };
        write_meta(&store, id, &meta)?;
        assert!(matches!(
            store.get(id),
            Err(DaemonError::SecurityViolation(_))
        ));
        Ok(())
    }

    #[test]
    fn rejects_tampered_sha256_payload_on_get() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store = ArtifactStore::new(dir.path())?;

        let artifact = store.put_html("<p>original</p>", "tamper test")?;
        let data_path = store
            .root_dir()
            .join(format!("{}.html", artifact.ui_artifact_id));
        fs::write(&data_path, b"<p>tampered</p>")?;

        assert!(matches!(
            store.get(&artifact.ui_artifact_id),
            Err(DaemonError::SecurityViolation(_))
        ));
        Ok(())
    }
}
