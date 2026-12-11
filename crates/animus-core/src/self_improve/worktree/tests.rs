#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use tokio::process::Command;

    use super::super::process::{read_bounded_tail, read_capped_exact};
    use super::super::{
        collect_worktree_diff_with_cap, commit_worktree_changes, run_command_bounded,
        validate_git_ref_name, validate_worktree_segment, IsolatedWorktree,
    };

    #[tokio::test]
    async fn read_bounded_tail_handles_zero_exact_and_overflow_bounds() {
        let (out, trunc) = read_bounded_tail(Cursor::new(b"abcdef"), 0).await.unwrap();
        assert!(out.is_empty());
        assert!(trunc);

        let (out, trunc) = read_bounded_tail(Cursor::new(b"abcdef"), 6).await.unwrap();
        assert_eq!(out, b"abcdef");
        assert!(!trunc);

        let (out, trunc) = read_bounded_tail(Cursor::new(b"0123456789"), 4)
            .await
            .unwrap();
        assert_eq!(out, b"6789");
        assert!(trunc);

        let big = vec![b'x'; 20_000];
        let (out, trunc) = read_bounded_tail(Cursor::new(big), 100).await.unwrap();
        assert_eq!(out.len(), 100);
        assert!(trunc);
    }

    #[tokio::test]
    async fn read_capped_exact_accepts_exact_limit_and_rejects_overflow() {
        let exact = read_capped_exact(Cursor::new(b"12345"), 5).await.unwrap();
        assert_eq!(exact, b"12345");

        let err = read_capped_exact(Cursor::new(b"123456"), 5)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("exceeded maximum allowed size"));

        let non_git = IsolatedWorktree {
            repo_root: None,
            path: PathBuf::from("/tmp/unused"),
            is_git_worktree: false,
        };
        assert!(
            collect_worktree_diff_with_cap(&non_git, &"x".repeat(17), 16)
                .await
                .is_err()
        );
    }

    #[test]
    fn validate_worktree_segment_rejects_traversal_and_flags() {
        for bad in [
            "", ".", "..", ".git", "-flag", "a/b", "a\\b", "a\nb", "a\0b",
        ] {
            assert!(
                validate_worktree_segment(bad).is_err(),
                "expected segment '{bad}' to be rejected"
            );
        }
        assert!(validate_worktree_segment("run-123_ok").is_ok());
    }

    #[test]
    fn validate_git_ref_name_rejects_flags_traversal_whitespace_and_nul() {
        for bad in [
            "",
            "@",
            "-branch",
            "/lead",
            "trail/",
            "feat.lock",
            "a..b",
            "a//b",
            "a/.b",
            "a@{0}",
            "a:b",
            "a~1",
            "a^2",
            "a b",
            "a\tb",
            "a\nb",
            "a\0b",
        ] {
            assert!(
                validate_git_ref_name(bad, "branch").is_err(),
                "expected ref '{bad}' to be rejected"
            );
        }
        assert!(validate_git_ref_name("evolve/run-123", "branch").is_ok());
    }

    #[tokio::test]
    async fn commit_worktree_changes_rejects_nul_byte_message() {
        let err = commit_worktree_changes(Path::new("."), "bad\0msg")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("NUL"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_command_bounded_times_out_and_kills_child() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 5"]);
        let err = run_command_bounded(&mut cmd, Duration::from_millis(80), 1024)
            .await
            .err()
            .expect("expected timeout error");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    }
}
