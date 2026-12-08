#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::super::*;
    use crate::error::CoreError;
    use animus_protocol::config::DEFAULT_ALWAYS_ON_MAX_BYTES;
    use animus_protocol::GeneComponent;
    use std::fs;
    use std::io::ErrorKind;

    fn seed_assets() -> Vec<GeneAsset> {
        vec![
            GeneAsset::text(
                "c1/role.md",
                GeneComponent::C1,
                "Emit Tier 1/2 GenUI via animus_render_ui; never duplicate card prose.",
            ),
            GeneAsset::text(
                "c2/conventions.md",
                GeneComponent::C2,
                "Prefer deterministic code nodes and hooks before adding prompt rules.",
            ),
            GeneAsset::text(
                "c6/rust-perf/SKILL.md",
                GeneComponent::C6,
                "# Rust Performance Playbook\nUse zero-copy slices.",
            )
            .with_autotriggers(vec!["*.rs".to_string(), "latency".to_string()])
            .with_description("Zero-allocation Rust latency optimization playbook"),
            GeneAsset::text(
                "c7/check_fmt.sh",
                GeneComponent::C7,
                "#!/usr/bin/env bash\ncargo fmt --check\n",
            )
            .with_autotriggers(vec!["*.rs".to_string()]),
            GeneAsset::text(
                "c8/stop_guard.toml",
                GeneComponent::C8,
                "enforce_genui = true\nmax_continuations = 1\n",
            )
            .with_autotriggers(vec!["tag:genui".to_string()]),
        ]
    }

    #[test]
    fn cas_commit_compile_autotrigger_and_atomic_rollback() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let policy = GeneCommitPolicy::default();

        let m1 = store
            .commit_tree(seed_assets(), "initial seed", &policy)
            .expect("seed commit");
        assert_eq!(m1.always_on_entry_count(), 2);
        assert!(m1.parent_hash.is_none());

        // Hot compiler enforces <= 3 KB and ranks C7/C8 before C6.
        let ctx = AutoTriggerContext {
            prompt: "Investigate latency regression".to_string(),
            active_files: vec!["crates/animus-core/src/lib.rs".to_string()],
            tags: vec!["genui".to_string()],
        };
        let compiled = store
            .compile_always_on(&m1.tree_hash, &ctx, DEFAULT_ALWAYS_ON_MAX_BYTES)
            .expect("hot compile");
        assert!(compiled.always_on_bytes <= DEFAULT_ALWAYS_ON_MAX_BYTES);
        assert!(compiled.always_on_text.contains("animus_render_ui"));
        assert!(!compiled
            .always_on_text
            .contains("Rust Performance Playbook"));
        assert_eq!(compiled.matched_skills.len(), 1);
        assert_eq!(compiled.matched_skills[0].path, "c6/rust-perf/SKILL.md");
        assert_eq!(
            compiled.active_deterministic_assets,
            vec!["c7/check_fmt.sh", "c8/stop_guard.toml"]
        );

        // One-in-one-out guard blocks adding a 3rd always-on entry without removing one.
        let mut expanded = seed_assets();
        expanded.push(GeneAsset::text(
            "c3/extra_rule.md",
            GeneComponent::C3,
            "Extra always-on prose.",
        ));
        let err = store
            .commit_tree(expanded, "bloated rule", &policy)
            .expect_err("one-in-one-out must reject net new always-on entry");
        assert!(matches!(err, CoreError::OneInOneOutRequired { .. }));

        // Replacing an existing always-on entry (one-in-one-out satisfied) succeeds.
        let mut replaced = seed_assets();
        replaced.retain(|a| a.path != "c2/conventions.md");
        replaced.push(GeneAsset::text(
            "c3/output_policy.md",
            GeneComponent::C3,
            "Spill tool output > 8KB to .animus/outputs/ before middle truncation.",
        ));
        let m2 = store
            .commit_tree(replaced, "swap c2 for c3", &policy)
            .expect("one-in-one-out commit should succeed");
        assert_eq!(m2.parent_hash.as_deref(), Some(m1.tree_hash.as_str()));

        // Materialize whole tree and verify files exist.
        let mat_dir = tmp.path().join("materialized");
        let files = store.materialize_tree(&m2.tree_hash, &mat_dir).unwrap();
        assert_eq!(files.len(), 5);
        assert!(mat_dir.join("c3/output_policy.md").exists());

        // One-click atomic rollback restores m1 cleanly.
        let rb = store.rollback(None).expect("rollback to parent");
        assert_eq!(rb.previous_hash, m2.tree_hash);
        assert_eq!(rb.restored_hash, m1.tree_hash);
        assert_eq!(rb.verified_blobs, 5);
        assert_eq!(store.head().unwrap().unwrap().tree_hash, m1.tree_hash);
        assert_eq!(store.history().unwrap().len(), 3);
    }

    #[test]
    fn enforces_3kb_budget_and_static_validator_rules() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let policy = GeneCommitPolicy::default();

        // Exceeding 3072-byte always-on hard budget fails.
        let huge = vec![GeneAsset::text(
            "c1/too_big.md",
            GeneComponent::C1,
            "x".repeat(3100),
        )];
        let err = store
            .commit_tree(huge, "exceed budget", &policy)
            .expect_err("budget overflow must fail");
        assert!(matches!(err, CoreError::BudgetExceeded { .. }));

        // Static validator catches --agent flag in C7 script and C5 > 2 tools.
        let bad_assets = vec![
            GeneAsset::text(
                "c7/bad_runner.sh",
                GeneComponent::C7,
                "agy acp --agent custom-profile",
            ),
            GeneAsset::text(
                "c5/tools.json",
                GeneComponent::C5,
                r#"{"tools": ["animus_render_ui", "animus_control", "illegal_third"]}"#,
            ),
        ];
        let val_err = store
            .commit_tree(bad_assets, "bad tree", &policy)
            .expect_err("static validator must fail");
        assert!(matches!(val_err, CoreError::ValidationFailed(_)));
    }

    #[test]
    fn detects_corrupted_cas_blob_integrity_mismatch() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let hash = store.put_blob(b"immutable gene content").unwrap();
        let blob_path = store.root().join("objects").join(&hash[..2]).join(&hash);
        fs::write(&blob_path, b"tampered content").unwrap();

        let err = store
            .get_blob(&hash)
            .expect_err("corrupted blob must fail SHA-256 verification");
        assert!(matches!(err, CoreError::CasIntegrityMismatch { .. }));
    }

    #[test]
    fn validator_rejects_path_traversal_absolute_backslash_duplicate_and_home_prefix() {
        let policy = GeneCommitPolicy::default();

        for bad_path in ["../escape.md", "/etc/passwd", "c1\\win.md", ""] {
            let err = validate_gene_assets(
                &[GeneAsset::text(bad_path, GeneComponent::C1, "content")],
                &policy,
            )
            .expect_err("invalid relative path must be rejected");
            assert!(matches!(err, CoreError::ValidationFailed(_)));
        }

        // Duplicate normalized paths must be rejected.
        let dup_err = validate_gene_assets(
            &[
                GeneAsset::text("c1/role.md", GeneComponent::C1, "a"),
                GeneAsset::text("c1/role.md", GeneComponent::C1, "b"),
            ],
            &policy,
        )
        .expect_err("duplicate paths must fail validation");
        assert!(matches!(dup_err, CoreError::ValidationFailed(_)));

        // Hardcoded /Users/... or /home/... paths in gene content must be rejected.
        let home_err = validate_gene_assets(
            &[GeneAsset::text(
                "c1/role.md",
                GeneComponent::C1,
                format!("load from {}/alice/secret.toml", ["/Us", "ers"].concat()),
            )],
            &policy,
        )
        .expect_err("hardcoded home prefix must fail validation");
        assert!(matches!(home_err, CoreError::ValidationFailed(_)));
    }

    #[test]
    fn rollback_rejects_invalid_or_unknown_target_hash_without_corrupting_head() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let m1 = store
            .commit_tree(seed_assets(), "seed", &GeneCommitPolicy::default())
            .unwrap();

        assert!(store.rollback(Some("not-a-valid-sha256")).is_err());
        assert!(store.rollback(Some(&"f".repeat(64))).is_err());

        let head = store.head().unwrap().expect("head preserved");
        assert_eq!(head.tree_hash, m1.tree_hash);
    }

    #[test]
    fn rejects_oversized_blob_head_and_manifest_files() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();

        let oversized_blob = vec![b'x'; 16 * 1024 * 1024 + 1];
        let put_err = store
            .put_blob(&oversized_blob)
            .expect_err("oversized put_blob must fail");
        assert!(matches!(
            put_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let payload = b"bounded cas payload";
        let hash = store.put_blob(payload).unwrap();
        let blob_path = store.root().join("objects").join(&hash[..2]).join(&hash);
        fs::write(&blob_path, &oversized_blob).unwrap();

        let get_err = store
            .get_blob(&hash)
            .expect_err("oversized blob on disk must be rejected");
        assert!(matches!(
            get_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let dedup_err = store
            .put_blob(payload)
            .expect_err("oversized existing blob on dedup path must be rejected");
        assert!(matches!(
            dedup_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let m1 = store
            .commit_tree(seed_assets(), "seed", &GeneCommitPolicy::default())
            .unwrap();

        let head_path = store.root().join("refs").join("HEAD");
        fs::write(&head_path, "a".repeat(257)).unwrap();
        let head_err = store
            .head()
            .expect_err("oversized HEAD ref must be rejected");
        assert!(matches!(
            head_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let manifest_path = store
            .root()
            .join("manifests")
            .join(format!("{}.json", m1.tree_hash));
        fs::write(&manifest_path, vec![b' '; 4 * 1024 * 1024 + 1]).unwrap();
        let manifest_err = store
            .get_manifest(&m1.tree_hash)
            .expect_err("oversized manifest must be rejected");
        assert!(matches!(
            manifest_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_head_manifest_and_blob_files() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let m1 = store
            .commit_tree(seed_assets(), "seed", &GeneCommitPolicy::default())
            .unwrap();

        let decoy_file = tmp.path().join("decoy.txt");
        fs::write(&decoy_file, "decoy").unwrap();

        let payload = b"symlink target blob";
        let blob_hash = store.put_blob(payload).unwrap();
        let blob_path = store
            .root()
            .join("objects")
            .join(&blob_hash[..2])
            .join(&blob_hash);
        fs::remove_file(&blob_path).unwrap();
        symlink(&decoy_file, &blob_path).unwrap();

        let blob_get_err = store
            .get_blob(&blob_hash)
            .expect_err("symlinked blob read must fail");
        assert!(matches!(
            blob_get_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let blob_put_err = store
            .put_blob(payload)
            .expect_err("symlinked blob dedup must fail");
        assert!(matches!(
            blob_put_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let manifest_path = store
            .root()
            .join("manifests")
            .join(format!("{}.json", m1.tree_hash));
        fs::remove_file(&manifest_path).unwrap();
        symlink(&decoy_file, &manifest_path).unwrap();

        let manifest_err = store
            .get_manifest(&m1.tree_hash)
            .expect_err("symlinked manifest must fail");
        assert!(matches!(
            manifest_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let head_path = store.root().join("refs").join("HEAD");
        fs::remove_file(&head_path).unwrap();
        symlink(&decoy_file, &head_path).unwrap();

        let head_err = store.head().expect_err("symlinked HEAD must fail");
        assert!(matches!(
            head_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));
    }

    #[cfg(unix)]
    #[test]
    fn materialize_tree_rejects_symlink_root_intermediate_and_target() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let m1 = store
            .commit_tree(seed_assets(), "seed", &GeneCommitPolicy::default())
            .unwrap();

        let outside_dir = tmp.path().join("outside");
        fs::create_dir_all(&outside_dir).unwrap();
        let symlink_root = tmp.path().join("dest_symlink_root");
        symlink(&outside_dir, &symlink_root).unwrap();

        let root_err = store
            .materialize_tree(&m1.tree_hash, &symlink_root)
            .expect_err("symlinked dest_dir must be rejected");
        assert!(matches!(
            root_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));

        let inter_root = tmp.path().join("dest_symlink_intermediate");
        fs::create_dir_all(&inter_root).unwrap();
        symlink(&outside_dir, inter_root.join("c1")).unwrap();

        let inter_err = store
            .materialize_tree(&m1.tree_hash, &inter_root)
            .expect_err("symlinked intermediate directory must be rejected");
        assert!(matches!(
            inter_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));
        assert!(!outside_dir.join("role.md").exists());

        let target_root = tmp.path().join("dest_symlink_target");
        fs::create_dir_all(target_root.join("c1")).unwrap();
        let sentinel = outside_dir.join("sentinel.md");
        fs::write(&sentinel, "do not overwrite").unwrap();
        symlink(&sentinel, target_root.join("c1").join("role.md")).unwrap();

        let target_err = store
            .materialize_tree(&m1.tree_hash, &target_root)
            .expect_err("symlinked target file must be rejected");
        assert!(matches!(
            target_err,
            CoreError::Io(ref err) if err.kind() == ErrorKind::InvalidData
        ));
        assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not overwrite");
    }
}
