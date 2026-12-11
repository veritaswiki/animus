#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::ErrorKind;
    use std::path::Path;

    use serde::{Deserialize, Serialize};
    use tempfile::tempdir;

    use crate::error::CoreError;

    #[cfg(unix)]
    use super::super::permissions::parse_euid_from_proc_status;
    use super::super::*;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Entry {
        k: String,
    }

    #[test]
    fn private_jsonl_enforces_0600_roundtrips_and_skips_blanks() {
        let tmp = tempdir().unwrap();
        let missing = tmp.path().join("missing.jsonl");
        assert!(read_jsonl_file::<Entry>(&missing).unwrap().is_empty());

        let path = tmp.path().join("nested/records.jsonl");
        append_jsonl_private(&path, &serde_json::json!({"k": 1})).unwrap();
        append_jsonl_private(&path, &serde_json::json!({"k": 2})).unwrap();

        #[cfg(unix)]
        assert_eq!(read_permissions_mode(&path).unwrap(), Some(0o600));

        let rows: Vec<serde_json::Value> = read_jsonl_file(&path).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["k"], 1);
        assert_eq!(rows[1]["k"], 2);

        let blank_path = tmp.path().join("blanks.jsonl");
        write_private_file(&blank_path, "\n  \t\n{\"k\":\"a\"}\n\r\n{\"k\":\"b\"}\n").unwrap();
        let parsed: Vec<Entry> = read_jsonl_file(&blank_path).unwrap();
        assert_eq!(
            parsed,
            vec![Entry { k: "a".into() }, Entry { k: "b".into() }]
        );
    }

    #[test]
    fn verify_private_file_mode_enforces_owner_only_permissions() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("secret.key");
        write_private_bytes(&path, b"secret-bytes").unwrap();
        verify_private_file_mode(&path).expect("0600 must pass");

        #[cfg(unix)]
        {
            set_permissions_mode(&path, 0o400).unwrap();
            verify_private_file_mode(&path).expect("0400 must pass");

            for bad_mode in [0o640, 0o604, 0o644, 0o660] {
                set_permissions_mode(&path, bad_mode).unwrap();
                let err = verify_private_file_mode(&path).expect_err("group/other bits must fail");
                assert!(matches!(err, CoreError::PermissionViolation { .. }));
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn resolve_owner_uid_reads_metadata_and_parses_proc_status_fallback() {
        use std::os::unix::fs::MetadataExt;

        let tmp = tempdir().unwrap();
        let path = tmp.path().join("owner.dat");
        write_private_bytes(&path, b"ok").unwrap();
        let expected = fs::metadata(&path).unwrap().uid();

        assert_eq!(resolve_owner_uid(&path).unwrap(), expected);
        assert_eq!(
            parse_euid_from_proc_status("Name:\tanimus\nUid:\t1000\t1002\t1002\t1002\n"),
            Some(1002)
        );
        assert_eq!(
            parse_euid_from_proc_status("Name:\tanimus\nUid:\t1000\n"),
            Some(1000)
        );
        assert_eq!(
            parse_euid_from_proc_status("Name:\tanimus\nGid:\t1000\n"),
            None
        );

        if Path::new("/proc/self/status").exists() {
            let missing = tmp.path().join("does-not-exist");
            assert_eq!(resolve_owner_uid(&missing).unwrap(), expected);
        }
    }

    #[test]
    fn read_jsonl_file_enforces_exact_max_bytes_and_rejects_invalid_inputs() {
        let tmp = tempdir().unwrap();

        let exact_path = tmp.path().join("exact.jsonl");
        let pad = "a".repeat(MAX_JSONL_FILE_BYTES - 8);
        let exact_payload = format!(r#"{{"k":"{pad}"}}"#);
        assert_eq!(exact_payload.len(), MAX_JSONL_FILE_BYTES);
        fs::write(&exact_path, exact_payload.as_bytes()).unwrap();
        let items: Vec<Entry> = read_jsonl_file(&exact_path).unwrap();
        assert_eq!(items.len(), 1);

        let over_path = tmp.path().join("oversized.jsonl");
        let file = fs::File::create(&over_path).unwrap();
        file.set_len((MAX_JSONL_FILE_BYTES as u64) + 1).unwrap();
        match read_jsonl_file::<serde_json::Value>(&over_path) {
            Err(CoreError::Io(io_err)) => assert_eq!(io_err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData, got {other:?}"),
        }

        let bad_utf8 = tmp.path().join("bad-utf8.jsonl");
        fs::write(&bad_utf8, [0xff, 0xfe, 0xfd]).unwrap();
        match read_jsonl_file::<Entry>(&bad_utf8) {
            Err(CoreError::Io(io_err)) => assert_eq!(io_err.kind(), ErrorKind::InvalidData),
            other => panic!("expected InvalidData for bad UTF-8, got {other:?}"),
        }

        let bad_json = tmp.path().join("bad-json.jsonl");
        write_private_file(&bad_json, "{\"k\": 123\n").unwrap();
        assert!(matches!(
            read_jsonl_file::<Entry>(&bad_json),
            Err(CoreError::Json(_))
        ));

        let subdir = tmp.path().join("not-a-file");
        fs::create_dir(&subdir).unwrap();
        match read_jsonl_file::<Entry>(&subdir) {
            Err(CoreError::Io(io_err)) => assert_eq!(io_err.kind(), ErrorKind::InvalidInput),
            other => panic!("expected InvalidInput for directory, got {other:?}"),
        }
    }

    #[test]
    fn write_private_bytes_cleans_up_temp_on_failure_and_sanitizes_ids() {
        for bad_path in [Path::new("/"), Path::new("")] {
            match write_private_bytes(bad_path, b"data") {
                Err(CoreError::Io(io)) => assert_eq!(io.kind(), ErrorKind::InvalidInput),
                other => panic!("expected InvalidInput, got {other:?}"),
            }
        }

        let tmp = tempdir().unwrap();
        let dest_dir = tmp.path().join("existing-dir");
        fs::create_dir(&dest_dir).unwrap();
        assert!(write_private_bytes(&dest_dir, b"cannot-rename-over-dir").is_err());
        let leaked_tmps: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leaked_tmps.is_empty());

        assert_eq!(sanitize_identifier("", "fallback"), "fallback");
        assert_eq!(sanitize_identifier("abc-123_Z", "fb"), "abc-123_Z");
        assert_eq!(sanitize_identifier("../etc/passwd", "fb"), "___etc_passwd");
        assert_eq!(sanitize_identifier("café!", "fb"), "caf__");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_paths_are_rejected_across_read_append_and_verify() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let target = tmp.path().join("target.jsonl");
        write_private_bytes(&target, b"{\"k\":1}\n").unwrap();
        let link = tmp.path().join("link.jsonl");
        symlink(&target, &link).unwrap();

        for err in [
            read_jsonl_file::<serde_json::Value>(&link).unwrap_err(),
            append_jsonl_private(&link, &serde_json::json!({"k": 2})).unwrap_err(),
            verify_private_file_mode(&link).unwrap_err(),
        ] {
            match err {
                CoreError::Io(io_err) => assert_eq!(io_err.kind(), ErrorKind::InvalidInput),
                other => panic!("expected InvalidInput, got {other:?}"),
            }
        }

        let real_dir = tmp.path().join("real_dir");
        fs::create_dir_all(&real_dir).unwrap();
        let link_dir = tmp.path().join("link_dir");
        symlink(&real_dir, &link_dir).unwrap();
        match write_private_bytes(&link_dir.join("out.txt"), b"data") {
            Err(CoreError::Io(io_err)) => assert_eq!(io_err.kind(), ErrorKind::InvalidInput),
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }
}
