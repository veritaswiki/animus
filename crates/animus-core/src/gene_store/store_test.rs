#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::ErrorKind;
    use std::path::Path;

    use animus_protocol::security::sha256_hex;
    use animus_protocol::GeneComponent;
    use tempfile::tempdir;

    use super::super::io::{ensure_safe_materialization_path, MAX_GENE_BLOB_BYTES};
    use super::super::{AutoTriggerContext, GeneAsset, GeneCommitPolicy, GeneStore};
    use crate::error::CoreError;

    #[test]
    fn rejects_oversized_blob_and_invalid_hashes() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();

        let oversized = vec![0u8; MAX_GENE_BLOB_BYTES + 1];
        match store.put_blob(&oversized) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for oversized blob, got {other:?}"),
        }

        for bad in [
            "",
            "short",
            &"g".repeat(64),
            &"a".repeat(63),
            &"a".repeat(65),
        ] {
            assert!(matches!(
                store.get_blob(bad),
                Err(CoreError::CasNotFound(_))
            ));
            assert!(matches!(
                store.get_manifest(bad),
                Err(CoreError::CasNotFound(_))
            ));
        }

        let missing = "a".repeat(64);
        assert!(matches!(
            store.get_blob(&missing),
            Err(CoreError::CasNotFound(_))
        ));
        assert!(matches!(
            store.get_manifest(&missing),
            Err(CoreError::CasNotFound(_))
        ));
    }

    #[test]
    fn detects_tampered_blob_and_manifest_integrity_mismatch() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();

        let hash = store.put_blob(b"original-payload").unwrap();
        let blob_path = store.root().join("objects").join(&hash[..2]).join(&hash);
        fs::write(&blob_path, b"corrupted-payload").unwrap();

        assert!(matches!(
            store.get_blob(&hash),
            Err(CoreError::CasIntegrityMismatch { .. })
        ));
        assert!(matches!(
            store.put_blob(b"original-payload"),
            Err(CoreError::CasIntegrityMismatch { .. })
        ));

        let fake_hash = "b".repeat(64);
        let m1 = store
            .commit_tree(
                vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "role")],
                "init",
                &GeneCommitPolicy::default(),
            )
            .unwrap();
        let raw = fs::read_to_string(
            store
                .root()
                .join("manifests")
                .join(format!("{}.json", m1.tree_hash)),
        )
        .unwrap();
        fs::write(
            store
                .root()
                .join("manifests")
                .join(format!("{fake_hash}.json")),
            raw,
        )
        .unwrap();
        assert!(matches!(
            store.get_manifest(&fake_hash),
            Err(CoreError::CasIntegrityMismatch { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_on_blob_head_manifest_and_materialization() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let outside = tmp.path().join("outside.txt");
        fs::write(&outside, b"outside").unwrap();

        let hash = sha256_hex(b"outside");
        let obj_dir = store.root().join("objects").join(&hash[..2]);
        fs::create_dir_all(&obj_dir).unwrap();
        symlink(&outside, obj_dir.join(&hash)).unwrap();

        match store.get_blob(&hash) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for symlink blob, got {other:?}"),
        }
        match store.put_blob(b"outside") {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for symlink put_blob, got {other:?}"),
        }

        let head_path = store.root().join("refs").join("HEAD");
        symlink(&outside, &head_path).unwrap();
        match store.head() {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for symlink HEAD, got {other:?}"),
        }
        fs::remove_file(&head_path).unwrap();

        let manifest_hash = "c".repeat(64);
        symlink(
            &outside,
            store
                .root()
                .join("manifests")
                .join(format!("{manifest_hash}.json")),
        )
        .unwrap();
        match store.get_manifest(&manifest_hash) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for symlink manifest, got {other:?}"),
        }

        let m = store
            .commit_tree(
                vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "safe")],
                "commit",
                &GeneCommitPolicy::default(),
            )
            .unwrap();

        let dest_root_link = tmp.path().join("dest_link");
        symlink(tmp.path(), &dest_root_link).unwrap();
        match store.materialize_tree(&m.tree_hash, &dest_root_link) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for symlink dest_root, got {other:?}"),
        }

        let dest_mid = tmp.path().join("dest_mid");
        fs::create_dir_all(&dest_mid).unwrap();
        symlink(tmp.path(), dest_mid.join("c1")).unwrap();
        match store.materialize_tree(&m.tree_hash, &dest_mid) {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for intermediate symlink, got {other:?}"),
        }
    }

    #[test]
    fn rejects_non_normal_materialization_paths() {
        let tmp = tempdir().unwrap();
        for bad in [
            Path::new("../escape"),
            Path::new("/abs/path"),
            Path::new("a/../b"),
        ] {
            match ensure_safe_materialization_path(tmp.path(), bad) {
                Err(CoreError::Io(err)) => assert_eq!(err.kind(), ErrorKind::InvalidData),
                other => panic!("expected InvalidData for {bad:?}, got {other:?}"),
            }
        }
    }

    #[test]
    fn rollback_and_commit_invariants_enforced() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();

        assert!(store.head().unwrap().is_none());
        assert!(matches!(
            store.rollback(None),
            Err(CoreError::RollbackUnavailable(_))
        ));

        let policy = GeneCommitPolicy::default();
        let m1 = store
            .commit_tree(
                vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "v1")],
                "v1",
                &policy,
            )
            .unwrap();
        assert!(matches!(
            store.rollback(None),
            Err(CoreError::RollbackUnavailable(_))
        ));

        let extra = vec![
            GeneAsset::text("c1/role.md", GeneComponent::C1, "v1"),
            GeneAsset::text("c2/rule.md", GeneComponent::C2, "v2"),
        ];
        assert!(matches!(
            store.commit_tree(extra, "violate-1in1out", &policy),
            Err(CoreError::OneInOneOutRequired { .. })
        ));

        let tiny_policy = GeneCommitPolicy {
            always_on_max_bytes: 5,
            enforce_one_in_one_out: false,
            ..GeneCommitPolicy::default()
        };
        assert!(matches!(
            store.commit_tree(
                vec![GeneAsset::text(
                    "c1/role.md",
                    GeneComponent::C1,
                    "exceeds five bytes"
                )],
                "too-big",
                &tiny_policy,
            ),
            Err(CoreError::BudgetExceeded { .. })
        ));

        let m2 = store
            .commit_tree(
                vec![GeneAsset::text("c1/role.md", GeneComponent::C1, "v2")],
                "v2",
                &policy,
            )
            .unwrap();
        let rb = store.rollback(Some(&m1.tree_hash)).unwrap();
        assert_eq!(rb.previous_hash, m2.tree_hash);
        assert_eq!(rb.restored_hash, m1.tree_hash);
        assert_eq!(rb.verified_blobs, 1);

        let bad_utf8_blob = m2.entries.get("c1/role.md").unwrap().blob_sha256.clone();
        let blob_path = store
            .root()
            .join("objects")
            .join(&bad_utf8_blob[..2])
            .join(&bad_utf8_blob);
        fs::remove_file(&blob_path).unwrap();
        assert!(matches!(
            store.rollback(Some(&m2.tree_hash)),
            Err(CoreError::CasNotFound(_))
        ));
    }

    #[test]
    fn compile_always_on_enforces_budget_and_routes_autotriggers() {
        let tmp = tempdir().unwrap();
        let store = GeneStore::open(tmp.path().join("cas")).unwrap();
        let policy = GeneCommitPolicy {
            enforce_one_in_one_out: false,
            ..GeneCommitPolicy::default()
        };
        let m = store
            .commit_tree(
                vec![
                    GeneAsset::text("c1/role.md", GeneComponent::C1, "core prompt"),
                    GeneAsset::text("c6/rust.md", GeneComponent::C6, "rust skill")
                        .with_autotriggers(vec!["rust".to_string()]),
                    GeneAsset::text("c7/hook.toml", GeneComponent::C7, "hook")
                        .with_autotriggers(vec!["rust".to_string()]),
                ],
                "with-triggers",
                &policy,
            )
            .unwrap();

        let ctx = AutoTriggerContext {
            prompt: "fix rust build".to_string(),
            active_files: Vec::new(),
            tags: Vec::new(),
        };
        let view = store.compile_always_on(&m.tree_hash, &ctx, 4096).unwrap();
        assert_eq!(view.matched_skills.len(), 1);
        assert_eq!(view.matched_skills[0].path, "c6/rust.md");
        assert_eq!(
            view.active_deterministic_assets,
            vec!["c7/hook.toml".to_string()]
        );

        assert!(matches!(
            store.compile_always_on(&m.tree_hash, &ctx, 4),
            Err(CoreError::BudgetExceeded { .. })
        ));
    }
}
