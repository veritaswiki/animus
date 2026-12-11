#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::error::ProtocolError;

    use super::super::{
        canonicalize_existing_ancestor, ensure_path_outside_repo, expand_tilde,
        normalize_lexical_path, Channel, ChannelSpec, ENV_ANIMUS_CHANNEL, ENV_ANIMUS_PROFILE_DIR,
    };

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "animus-channel-test-{}-{}-{}",
                label,
                std::process::id(),
                seq
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn channel_parse_is_strict() {
        assert_eq!(Channel::parse("dev").unwrap(), Channel::Dev);
        assert_eq!(Channel::parse("DEV").unwrap(), Channel::Dev);
        assert_eq!(Channel::parse("stable").unwrap(), Channel::Stable);
        assert_eq!(Channel::parse(" Stable \t\n").unwrap(), Channel::Stable);
        for invalid in ["", "   ", "\t\n", "canary", "prod", "dév", "dev\0"] {
            assert!(matches!(
                Channel::parse(invalid),
                Err(ProtocolError::InvalidChannel(_))
            ));
        }
    }

    #[test]
    fn deterministic_dev_and_stable_specs_match_table_7() {
        assert_eq!(ENV_ANIMUS_CHANNEL, "ANIMUS_CHANNEL");
        assert_eq!(ENV_ANIMUS_PROFILE_DIR, "ANIMUS_PROFILE_DIR");
        assert_eq!(Channel::default(), Channel::Stable);
        assert_eq!(Channel::Dev.opposite(), Channel::Stable);
        assert_eq!(Channel::Stable.opposite(), Channel::Dev);
        assert_eq!(Channel::Dev.to_string(), "dev");
        assert_eq!(Channel::Stable.to_string(), "stable");

        let home = Path::new("/tmp/animus-test-home");
        let dev = Channel::Dev.spec(home);
        let stable = Channel::Stable.spec(home);

        assert_eq!(dev.profile_dir, home.join(".animus-dev"));
        assert_eq!(dev.gemini_dir, home.join(".animus-dev/gemini"));
        assert_eq!(dev.app_data_dir, "antigravity-acp-dev");
        assert_eq!(
            dev.uds_socket_path,
            home.join(".animus-dev/run/animus-daemon.sock")
        );
        assert_eq!(
            dev.mcp_uds_socket_path,
            home.join(".animus-dev/run/animus-mcp.sock")
        );
        assert_eq!(dev.http_port, 17421);
        assert_eq!(dev.http_bind_addr, "127.0.0.1:17421");
        assert_eq!(dev.macos_bundle_id, "wiki.veritas.animus.dev");
        assert_eq!(dev.macos_app_name, "Animus Dev.app");
        assert_eq!(dev.systemd_service, "animus-daemon-dev.service");
        assert_eq!(dev.launchd_plist, "wiki.veritas.animus.dev.daemon.plist");
        assert_eq!(dev.daemon_binary_name, "animus-daemon-dev");

        assert_eq!(stable.profile_dir, home.join(".animus"));
        assert_eq!(stable.gemini_dir, home.join(".animus/gemini"));
        assert_eq!(stable.app_data_dir, "antigravity-acp-stable");
        assert_eq!(
            stable.uds_socket_path,
            home.join(".animus/run/animus-daemon.sock")
        );
        assert_eq!(stable.http_port, 17420);
        assert_eq!(stable.http_bind_addr, "127.0.0.1:17420");
        assert_eq!(stable.macos_bundle_id, "wiki.veritas.animus");
        assert_eq!(stable.macos_app_name, "Animus.app");
        assert_eq!(stable.systemd_service, "animus-daemon.service");
        assert_eq!(stable.launchd_plist, "wiki.veritas.animus.daemon.plist");
        assert_eq!(stable.daemon_binary_name, "animus-daemon");

        assert_ne!(dev.http_port, stable.http_port);
        assert_ne!(dev.macos_bundle_id, stable.macos_bundle_id);
        assert_ne!(dev.uds_socket_path, stable.uds_socket_path);
    }

    #[test]
    fn cross_channel_guard_blocks_direct_nested_and_parent_traversal() {
        let home = Path::new("/tmp/animus-test-home");
        let err = ChannelSpec::ensure_isolated(Channel::Dev, home, home.join(".animus"))
            .expect_err("dev must not target stable profile dir");
        assert!(matches!(err, ProtocolError::CrossChannelViolation { .. }));

        let err_nested =
            ChannelSpec::ensure_isolated(Channel::Stable, home, home.join(".animus-dev/sub"))
                .expect_err("stable must not target dev profile dir");
        assert!(matches!(
            err_nested,
            ProtocolError::CrossChannelViolation { .. }
        ));

        let err_traversal = ChannelSpec::ensure_isolated(
            Channel::Dev,
            home,
            home.join(".animus-dev/../.animus/sub"),
        )
        .expect_err("dev must not escape via .. into stable profile dir");
        assert!(matches!(
            err_traversal,
            ProtocolError::CrossChannelViolation { .. }
        ));

        let ok = ChannelSpec::ensure_isolated(Channel::Dev, home, home.join(".animus-dev"))
            .expect("dev targeting .animus-dev should succeed");
        assert_eq!(ok.channel, Channel::Dev);
    }

    #[test]
    fn expand_tilde_and_normalize_lexical_path_handle_boundaries() {
        let home = Path::new("/home/tester");
        assert_eq!(expand_tilde("~", home), home);
        assert_eq!(expand_tilde("  ~  ", home), home);
        assert_eq!(expand_tilde("~/custom/dir", home), home.join("custom/dir"));
        assert_eq!(
            expand_tilde("~other/dir", home),
            PathBuf::from("~other/dir")
        );
        assert_eq!(expand_tilde("/var/tmp", home), PathBuf::from("/var/tmp"));

        assert_eq!(
            normalize_lexical_path(Path::new("/a/./b/../c")),
            PathBuf::from("/a/c")
        );
        assert_eq!(
            normalize_lexical_path(Path::new("/../../../etc/passwd")),
            PathBuf::from("/etc/passwd")
        );
        assert_eq!(
            normalize_lexical_path(Path::new("a/../..")),
            PathBuf::from("..")
        );
        assert_eq!(
            normalize_lexical_path(Path::new("../a/./b/..")),
            PathBuf::from("../a")
        );
    }

    #[test]
    fn ensure_path_outside_repo_enforces_guard_without_sibling_false_positives() {
        let guard = TempDirGuard::new("repo-guard");
        let repo_dir = guard.path().join("my-repo");
        let sibling_dir = guard.path().join("my-repo-2");
        fs::create_dir_all(&repo_dir).unwrap();
        fs::create_dir_all(&sibling_dir).unwrap();

        assert!(ensure_path_outside_repo(&repo_dir, Some(&repo_dir)).is_err());
        assert!(
            ensure_path_outside_repo(&repo_dir.join("nested/profile"), Some(&repo_dir)).is_err()
        );
        ensure_path_outside_repo(&sibling_dir.join("profile"), Some(&repo_dir))
            .expect("sibling prefix path must not be falsely rejected");
    }

    #[cfg(unix)]
    #[test]
    fn ensure_path_outside_repo_and_isolation_block_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let guard = TempDirGuard::new("symlink");
        let repo_dir = guard.path().join("my-repo");
        let outside_dir = guard.path().join("outside");
        let link_into_repo = outside_dir.join("linked-profile");

        fs::create_dir_all(repo_dir.join(".git")).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        symlink(&repo_dir, &link_into_repo).unwrap();

        ensure_path_outside_repo(&outside_dir.join("clean-profile"), None)
            .expect("path outside git repo should pass");

        let err_direct = ensure_path_outside_repo(&link_into_repo, None)
            .expect_err("symlink pointing into git repo must be rejected");
        assert!(err_direct
            .to_string()
            .contains("outside any git repository"));

        let err_nested = ensure_path_outside_repo(&link_into_repo.join("nested/sub"), None)
            .expect_err("non-existent descendant under repo symlink must be rejected");
        assert!(err_nested
            .to_string()
            .contains("outside any git repository"));

        let canon = canonicalize_existing_ancestor(&link_into_repo.join("leaf"));
        assert!(canon.ends_with("leaf"));

        let home = guard.path().join("home");
        let stable_dir = home.join(".animus");
        let dev_symlink = home.join("sneaky-dev");
        fs::create_dir_all(&stable_dir).unwrap();
        symlink(&stable_dir, &dev_symlink).unwrap();
        let err_cross = ChannelSpec::ensure_isolated(Channel::Dev, &home, &dev_symlink)
            .expect_err("symlink into opposite channel must be rejected");
        assert!(matches!(
            err_cross,
            ProtocolError::CrossChannelViolation { .. }
        ));
    }
}
