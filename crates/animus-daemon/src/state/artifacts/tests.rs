use std::fs;

use animus_protocol::security::sha256_hex;
use animus_protocol::UiArtifactKind;
use chrono::Utc;

use crate::error::DaemonError;

use super::io::{
    validate_artifact_meta, MAX_ARTIFACT_DATA_BYTES, MAX_ARTIFACT_ID_LEN, MAX_ARTIFACT_META_BYTES,
};
use super::{ArtifactStore, StoredArtifactMeta};

fn write_meta(
    store: &ArtifactStore,
    id: &str,
    meta: &StoredArtifactMeta,
) -> Result<(), DaemonError> {
    let bytes = serde_json::to_vec_pretty(meta)?;
    fs::write(store.root_dir().join(format!("{id}.meta.json")), bytes)?;
    Ok(())
}

fn sample_meta(id: &str, filename: &str, payload: &[u8]) -> StoredArtifactMeta {
    StoredArtifactMeta {
        ui_artifact_id: id.to_string(),
        summary: "sample".to_string(),
        kind: UiArtifactKind::HtmlWidget,
        content_type: "text/html; charset=utf-8".to_string(),
        content_sha256: sha256_hex(payload),
        filename: filename.to_string(),
        created_at: Utc::now(),
    }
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
fn validates_artifact_id_boundaries_and_invalid_chars() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = ArtifactStore::new(dir.path())?;

    let exact_id = "a".repeat(MAX_ARTIFACT_ID_LEN);
    assert!(matches!(
        store.get(&exact_id),
        Err(DaemonError::NotFound(_))
    ));

    let long_id = "a".repeat(MAX_ARTIFACT_ID_LEN + 1);
    assert!(matches!(
        store.get(&long_id),
        Err(DaemonError::BadRequest(_))
    ));

    for bad in [
        "",
        "../x",
        "a/b",
        "a\\b",
        "id with space",
        "id\0null",
        "ui-ñ",
    ] {
        assert!(
            matches!(store.get(bad), Err(DaemonError::BadRequest(_))),
            "expected BadRequest for id {bad:?}"
        );
    }
    Ok(())
}

#[test]
fn rejects_traversal_absolute_wrong_ext_and_mismatched_meta(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = ArtifactStore::new(dir.path())?;
    let secret_path = dir.path().join("secret.txt");
    fs::write(&secret_path, b"top-secret")?;

    let id = "ui-traversal-test";
    for bad_filename in [
        "../secret.txt",
        "/abs/outside.html",
        "other.html",
        "ui-traversal-test.txt",
        "ui-traversal-test.meta.json",
    ] {
        let meta = sample_meta(id, bad_filename, b"top-secret");
        assert!(matches!(
            validate_artifact_meta(id, &meta),
            Err(DaemonError::SecurityViolation(_))
        ));
        write_meta(&store, id, &meta)?;
        assert!(matches!(
            store.get(id),
            Err(DaemonError::SecurityViolation(_))
        ));
    }

    let mismatched_id = "ui-mismatch-test";
    let mut meta = sample_meta(mismatched_id, &format!("{mismatched_id}.html"), b"ok");
    meta.ui_artifact_id = "ui-other".to_string();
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
    let meta = sample_meta(
        sym_meta_id,
        &format!("{sym_meta_id}.html"),
        b"<p>outside</p>",
    );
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
    let data_meta = sample_meta(
        sym_data_id,
        &format!("{sym_data_id}.html"),
        b"<p>outside</p>",
    );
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
fn rejects_oversized_payload_meta_corrupt_json_dirs_and_tamper(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = ArtifactStore::new(dir.path())?;

    let oversized = "x".repeat(MAX_ARTIFACT_DATA_BYTES + 1);
    assert!(matches!(
        store.put_html(&oversized, "too large"),
        Err(DaemonError::BadRequest(_))
    ));
    assert!(matches!(
        store.put_json(
            UiArtifactKind::HtmlWidget,
            &serde_json::json!({ "blob": oversized }),
            "too large json"
        ),
        Err(DaemonError::BadRequest(_))
    ));

    let id = "ui-oversized-on-disk";
    let data_bytes = vec![b'a'; MAX_ARTIFACT_DATA_BYTES + 1];
    fs::write(store.root_dir().join(format!("{id}.html")), &data_bytes)?;
    write_meta(
        &store,
        id,
        &sample_meta(id, &format!("{id}.html"), &data_bytes),
    )?;
    assert!(matches!(
        store.get(id),
        Err(DaemonError::SecurityViolation(_))
    ));

    let big_meta_id = "ui-oversized-meta";
    fs::write(
        store.root_dir().join(format!("{big_meta_id}.meta.json")),
        vec![b' '; MAX_ARTIFACT_META_BYTES + 1],
    )?;
    assert!(matches!(
        store.get(big_meta_id),
        Err(DaemonError::SecurityViolation(_))
    ));

    let corrupt_id = "ui-corrupt-meta";
    fs::write(
        store.root_dir().join(format!("{corrupt_id}.meta.json")),
        b"{invalid-json",
    )?;
    assert!(store.get(corrupt_id).is_err());

    let dir_meta_id = "ui-dir-meta";
    fs::create_dir(store.root_dir().join(format!("{dir_meta_id}.meta.json")))?;
    assert!(matches!(
        store.get(dir_meta_id),
        Err(DaemonError::SecurityViolation(_))
    ));

    let dir_data_id = "ui-dir-data";
    write_meta(
        &store,
        dir_data_id,
        &sample_meta(dir_data_id, &format!("{dir_data_id}.html"), b"x"),
    )?;
    fs::create_dir(store.root_dir().join(format!("{dir_data_id}.html")))?;
    assert!(matches!(
        store.get(dir_data_id),
        Err(DaemonError::SecurityViolation(_))
    ));

    let missing_data_id = "ui-missing-data";
    write_meta(
        &store,
        missing_data_id,
        &sample_meta(missing_data_id, &format!("{missing_data_id}.html"), b"x"),
    )?;
    assert!(matches!(
        store.get(missing_data_id),
        Err(DaemonError::NotFound(_))
    ));

    let artifact = store.put_html("<p>original</p>", "tamper test")?;
    fs::write(
        store
            .root_dir()
            .join(format!("{}.html", artifact.ui_artifact_id)),
        b"<p>tampered</p>",
    )?;
    assert!(matches!(
        store.get(&artifact.ui_artifact_id),
        Err(DaemonError::SecurityViolation(_))
    ));
    Ok(())
}
