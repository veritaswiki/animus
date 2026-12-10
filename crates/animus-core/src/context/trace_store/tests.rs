#[cfg(test)]
mod tests {
    use std::fs;
    use std::thread;

    use tempfile::tempdir;

    use super::super::*;
    use crate::context::{JournalAuthor, JournalEntry, JournalEntryKind};

    fn assert_invalid_data<T: std::fmt::Debug>(res: Result<T, CoreError>) {
        match res {
            Err(CoreError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected CoreError::Io(InvalidData), got {other:?}"),
        }
    }

    fn sample_request(seq: u64) -> TraceRequestRecord {
        TraceRequestRecord {
            seq,
            turn: 1,
            kind: "turn".to_string(),
            prompt_blob_sha256: None,
            response_blob_sha256: None,
            ui_artifacts: Vec::new(),
            meter: None,
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn roundtrip_and_dedup_work_normally() {
        let tmp = tempdir().expect("tempdir");
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None)
            .expect("open store");

        let h1 = store.put_blob("s1", "text/plain", "alpha").expect("put h1");
        let h2 = store.put_blob("s1", "text/plain", "alpha").expect("put h2");
        let h3 = store.put_blob("s1", "text/plain", "beta").expect("put h3");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);

        let blobs = store.read_blobs("s1").expect("read blobs");
        assert_eq!(blobs.len(), 2);
        assert_eq!(
            store
                .get_blob("s1", &h1)
                .expect("get blob")
                .expect("blob present")
                .content,
            "alpha"
        );

        store
            .append_request("s1", &sample_request(1))
            .expect("append request");
        assert_eq!(store.read_requests("s1").expect("read requests").len(), 1);
        let journal = store.journal_for("s1").expect("journal");
        assert_eq!(journal.read_all().expect("read journal").len(), 0);
    }

    #[test]
    fn put_blob_rejects_payload_exceeding_4mib() {
        let tmp = tempdir().expect("tempdir");
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None)
            .expect("open store");

        let oversized = "a".repeat(MAX_TRACE_BLOB_BYTES + 1);
        assert_invalid_data(store.put_blob("s-big", "text/plain", &oversized));
        assert!(store.read_blobs("s-big").expect("read empty").is_empty());

        let exact = "b".repeat(MAX_TRACE_BLOB_BYTES);
        let hash = store
            .put_blob("s-big", "text/plain", &exact)
            .expect("put exact");
        assert_eq!(store.read_blobs("s-big").expect("read exact").len(), 1);
        assert_eq!(
            store
                .get_blob("s-big", &hash)
                .expect("get exact")
                .expect("exact present")
                .byte_len,
            MAX_TRACE_BLOB_BYTES
        );
    }

    #[test]
    fn blob_hash_index_enforces_session_bound_and_preserves_dedup() {
        let tmp = tempdir().expect("tempdir");
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None)
            .expect("open store");

        let first_hash = store
            .put_blob("sess-0", "text/plain", "seed-0")
            .expect("put seed-0");
        for idx in 1..=(MAX_TRACKED_SESSIONS + 8) {
            let sid = format!("sess-{idx}");
            store
                .put_blob(&sid, "text/plain", &format!("payload-{idx}"))
                .expect("put session payload");
        }
        let tracked = store
            .blob_hashes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        assert!(tracked <= MAX_TRACKED_SESSIONS);

        let dedup_hash = store
            .put_blob("sess-0", "text/plain", "seed-0")
            .expect("dedup seed-0");
        assert_eq!(first_hash, dedup_hash);
        assert_eq!(store.read_blobs("sess-0").expect("read sess-0").len(), 1);
    }

    #[test]
    fn open_isolated_rejects_equal_or_nested_workspace_root() {
        let tmp = tempdir().expect("tempdir");
        let ws = tmp.path().join("repo");
        fs::create_dir_all(&ws).expect("create ws");

        assert!(matches!(
            OutOfBandTraceStore::open_isolated(&ws, Some(&ws)),
            Err(CoreError::ProfileInRepo { .. })
        ));
        assert!(matches!(
            OutOfBandTraceStore::open_isolated(ws.join("nested").join("traces"), Some(&ws)),
            Err(CoreError::ProfileInRepo { .. })
        ));
    }

    #[test]
    fn get_blob_detects_tampered_cas_content() {
        let tmp = tempdir().expect("tempdir");
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None)
            .expect("open store");
        let hash = store
            .put_blob("s-cas", "text/plain", "original")
            .expect("put original");

        let blobs_path = store.session_dir("s-cas").join("blobs.jsonl");
        let raw = fs::read_to_string(&blobs_path).expect("read blobs.jsonl");
        let tampered = raw.replace("original", "corrupted");
        fs::write(&blobs_path, tampered).expect("write tampered");

        let err = store
            .get_blob("s-cas", &hash)
            .expect_err("tampered blob must fail CAS check");
        assert!(matches!(err, CoreError::CasIntegrityMismatch { .. }));
    }

    #[test]
    fn inspect_session_and_sanitized_session_ids_work() {
        let tmp = tempdir().expect("tempdir");
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None)
            .expect("open store");

        let empty = store.inspect_session("missing").expect("inspect missing");
        assert_eq!(empty.unique_blobs, 0);
        assert_eq!(empty.total_requests, 0);
        assert_eq!(empty.journal_entries, 0);
        assert!(empty.latest_meter.is_none());

        assert_eq!(
            store.session_dir(""),
            tmp.path().join("traces").join("trace").join("default")
        );
        assert!(!store
            .session_dir("../escape")
            .to_string_lossy()
            .contains(".."));

        store.put_blob("s-inspect", "text/plain", "b1").expect("b1");
        let mut r1 = sample_request(1);
        r1.meter = Some(ContextMeter {
            session_id: "s-inspect".to_string(),
            turn: 1,
            input_tokens: 100,
            output_tokens: 50,
            cache_read_tokens: 20,
            context_window_tokens: 1000,
            rollover_recommended: false,
        });
        store.append_request("s-inspect", &r1).expect("r1");
        store
            .append_request("s-inspect", &sample_request(2))
            .expect("r2");
        let journal = store.journal_for("s-inspect").expect("journal");
        journal
            .append(&JournalEntry {
                entry_id: "e1".to_string(),
                session_id: "s-inspect".to_string(),
                turn: 1,
                author: JournalAuthor::System,
                kind: JournalEntryKind::Message,
                summary: "ok".to_string(),
                artifact_refs: Vec::new(),
                timestamp: Utc::now(),
            })
            .expect("append journal");

        let summary = store.inspect_session("s-inspect").expect("inspect");
        assert_eq!(summary.unique_blobs, 1);
        assert_eq!(summary.total_requests, 2);
        assert_eq!(summary.journal_entries, 1);
        assert!(summary.latest_meter.is_some());
    }

    #[test]
    fn non_dir_and_non_regular_file_paths_are_rejected() {
        let tmp = tempdir().expect("tempdir");
        let traces_root = tmp.path().join("traces");
        let store = OutOfBandTraceStore::open_isolated(&traces_root, None).expect("open store");

        let trace_path = traces_root.join("trace");
        fs::write(&trace_path, "not-a-dir").expect("write file at trace");
        assert_invalid_data(store.put_blob("s1", "text/plain", "x"));
        assert_invalid_data(store.read_blobs("s1"));
        fs::remove_file(&trace_path).expect("remove file");

        let session_dir = trace_path.join("s-badfile");
        fs::create_dir_all(session_dir.join("blobs.jsonl")).expect("create dir as blobs.jsonl");
        assert_invalid_data(store.put_blob("s-badfile", "text/plain", "x"));
        assert_invalid_data(store.read_blobs("s-badfile"));
    }

    #[test]
    fn put_blob_recovers_after_poisoned_mutex_and_handles_concurrency() {
        let tmp = tempdir().expect("tempdir");
        let store = OutOfBandTraceStore::open_isolated(tmp.path().join("traces"), None)
            .expect("open store");
        let h1 = store
            .put_blob("s-poison", "text/plain", "alpha")
            .expect("put alpha");

        let lock_clone = Arc::clone(&store.blob_hashes);
        let _ = thread::spawn(move || {
            let _guard = lock_clone.lock().expect("lock");
            panic!("intentional poison");
        })
        .join();

        let h2 = store
            .put_blob("s-poison", "text/plain", "alpha")
            .expect("put after poison");
        assert_eq!(h1, h2);
        assert_eq!(store.read_blobs("s-poison").expect("read").len(), 1);

        let mut handles = Vec::new();
        for idx in 0..4 {
            let s = store.clone();
            handles.push(thread::spawn(move || {
                s.put_blob("s-conc", "text/plain", &format!("payload-{idx}"))
                    .expect("concurrent put")
            }));
        }
        for h in handles {
            h.join().expect("thread join");
        }
        assert_eq!(store.read_blobs("s-conc").expect("read conc").len(), 4);
    }

    #[cfg(unix)]
    #[test]
    fn open_isolated_rejects_symlink_traces_root_without_chmod() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let tmp = tempdir().expect("tempdir");
        let external = tmp.path().join("external");
        fs::create_dir_all(&external).expect("create external");
        fs::set_permissions(&external, fs::Permissions::from_mode(0o755)).expect("chmod");

        let symlink_root = tmp.path().join("traces-link");
        symlink(&external, &symlink_root).expect("symlink");

        assert_invalid_data(OutOfBandTraceStore::open_isolated(&symlink_root, None));
        let mode = fs::metadata(&external).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[cfg(unix)]
    #[test]
    fn session_dir_rejects_symlink_trace_and_session_dirs_without_chmod() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let tmp = tempdir().expect("tempdir");
        let traces_root = tmp.path().join("traces");
        let store = OutOfBandTraceStore::open_isolated(&traces_root, None).expect("open store");

        let external = tmp.path().join("external");
        fs::create_dir_all(&external).expect("create external");
        fs::set_permissions(&external, fs::Permissions::from_mode(0o755)).expect("chmod");

        let trace_subdir = traces_root.join("trace");
        symlink(&external, &trace_subdir).expect("symlink trace");
        assert_invalid_data(store.put_blob("s1", "text/plain", "x"));
        assert_invalid_data(store.read_blobs("s1"));
        assert_invalid_data(store.read_requests("s1"));
        assert_invalid_data(store.append_request("s1", &sample_request(1)));
        assert_invalid_data(store.journal_for("s1"));
        assert_eq!(
            fs::metadata(&external).expect("meta").permissions().mode() & 0o777,
            0o755
        );

        fs::remove_file(&trace_subdir).expect("rm trace symlink");
        fs::create_dir(&trace_subdir).expect("mkdir trace");
        let linked_session = trace_subdir.join("s-link");
        symlink(&external, &linked_session).expect("symlink session");
        assert_invalid_data(store.put_blob("s-link", "text/plain", "x"));
        assert_invalid_data(store.read_blobs("s-link"));
        assert_invalid_data(store.read_requests("s-link"));
        assert_invalid_data(store.append_request("s-link", &sample_request(1)));
        assert_invalid_data(store.journal_for("s-link"));
        assert_eq!(
            fs::metadata(&external).expect("meta").permissions().mode() & 0o777,
            0o755
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_operations_reject_symlink_and_dangling_symlink_targets() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().expect("tempdir");
        let traces_root = tmp.path().join("traces");
        let store = OutOfBandTraceStore::open_isolated(&traces_root, None).expect("open store");

        let session_dir = traces_root.join("trace").join("s-files");
        fs::create_dir_all(&session_dir).expect("mkdir session");

        let outside_file = tmp.path().join("outside.txt");
        fs::write(&outside_file, "keep-untouched").expect("write outside");

        symlink(&outside_file, session_dir.join("blobs.jsonl")).expect("symlink blobs");
        symlink(&outside_file, session_dir.join("requests.jsonl")).expect("symlink requests");
        symlink(&outside_file, session_dir.join("journal.jsonl")).expect("symlink journal");

        assert_invalid_data(store.put_blob("s-files", "text/plain", "payload"));
        assert_invalid_data(store.read_blobs("s-files"));
        assert_invalid_data(store.append_request("s-files", &sample_request(1)));
        assert_invalid_data(store.read_requests("s-files"));
        assert_invalid_data(store.journal_for("s-files"));
        assert_eq!(
            fs::read_to_string(&outside_file).expect("read outside"),
            "keep-untouched"
        );

        let dangling_session = traces_root.join("trace").join("s-dangling");
        fs::create_dir_all(&dangling_session).expect("mkdir dangling");
        let missing_target = tmp.path().join("never-created.jsonl");
        symlink(&missing_target, dangling_session.join("blobs.jsonl")).expect("symlink dangling");
        assert_invalid_data(store.put_blob("s-dangling", "text/plain", "payload"));
        assert_invalid_data(store.read_blobs("s-dangling"));
        assert!(!missing_target.exists());
    }
}
