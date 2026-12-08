#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use animus_protocol::Channel;

    use super::super::*;
    use crate::error::AcpError;
    use animus_protocol::{AcpConfig, AcpProviderKind, MeshAgentStatus};
    use std::path::{Path, PathBuf};

    fn create_fake_binary(dir: &Path, name: &str, version_line: &str) -> PathBuf {
        let path = dir.join(name);
        let script = format!("#!/bin/sh\necho \"{version_line}\"\n");
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    #[test]
    fn registry_enforces_antigravity_guardrail_and_isolates_launch_spec() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let cfg = AcpConfig::default();
        let registry = AcpProviderRegistry::from_config(&cfg).unwrap();

        let agy = registry.get("antigravity").expect("antigravity registered");
        assert!(agy.capabilities.forbid_custom_agent_flag);

        let ok_launch = agy
            .build_launch_spec(&spec, &cfg, &["--sandbox".to_string()])
            .expect("valid Antigravity launch spec");
        assert_eq!(ok_launch.binary, "agy");
        assert!(ok_launch
            .args
            .contains(&"--process-per-session".to_string()));
        assert!(ok_launch.args.contains(&"--gemini-dir".to_string()));
        assert!(ok_launch.args.contains(&"--app-data-dir".to_string()));

        for bad in [
            vec!["--agent".to_string(), "custom".to_string()],
            vec!["--agent=custom".to_string()],
            vec!["-agent".to_string(), "foo".to_string()],
            vec!["--AGENT=bar".to_string()],
        ] {
            let err = validate_provider_args(AcpProviderKind::Antigravity, &bad)
                .expect_err("Antigravity must reject custom agent flags");
            assert!(matches!(err, AcpError::ForbiddenAgentFlag(_)));

            let build_err = agy
                .build_launch_spec(&spec, &cfg, &bad)
                .expect_err("Antigravity launch spec must reject custom agent flags");
            assert!(matches!(build_err, AcpError::ForbiddenAgentFlag(_)));
        }

        assert!(
            validate_provider_args(AcpProviderKind::ClaudeCode, &["--verbose".to_string()]).is_ok()
        );
    }

    #[test]
    fn provider_routing_follows_explicit_then_default_then_antigravity_fallback() {
        let mut cfg = AcpConfig {
            default_provider: AcpProviderKind::Codex,
            ..Default::default()
        };
        cfg.custom_providers.insert(
            "lab-acp".to_string(),
            "/usr/local/bin/lab-acp --stdio".to_string(),
        );

        let registry = AcpProviderRegistry::from_config(&cfg).unwrap();

        let r1 = registry
            .resolve_route(None, Some("host-01:lab-acp"))
            .unwrap();
        assert_eq!(r1.spec.kind, AcpProviderKind::Custom);
        assert_eq!(r1.spec.id, "lab-acp");

        let r2 = registry
            .resolve_route(Some(AcpProviderKind::Pi), None)
            .unwrap();
        assert_eq!(r2.spec.kind, AcpProviderKind::Pi);

        let r3 = registry.resolve_route(None, None).unwrap();
        assert_eq!(r3.spec.kind, AcpProviderKind::Codex);

        let default_reg = AcpProviderRegistry::from_config(&AcpConfig::default()).unwrap();
        let r4 = default_reg.resolve_route(None, None).unwrap();
        assert_eq!(r4.spec.kind, AcpProviderKind::Antigravity);
    }

    #[test]
    fn discover_local_agents_probes_versions_and_never_exposes_host_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();

        create_fake_binary(
            &bin_dir,
            "agy",
            "antigravity-cli v1.9.4 (/secret/host/path)",
        );
        create_fake_binary(&bin_dir, "claude", "claude 2.1.0");
        let custom_bin = create_fake_binary(&bin_dir, "my-custom-acp", "custom-acp 0.4.2-beta");

        let mut cfg = AcpConfig::default();
        cfg.custom_providers.insert(
            "my-custom".to_string(),
            format!("{} --stdio", custom_bin.display()),
        );

        let search_path = OsString::from(bin_dir.as_os_str());
        let agents = discover_local_agents_with_path("host-01", &cfg, Some(&search_path), true);

        assert_eq!(agents.len(), 7);

        let agy = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::Antigravity)
            .unwrap();
        assert!(agy.available);
        assert_eq!(agy.status, MeshAgentStatus::Ready);
        assert_eq!(agy.version, "1.9.4");
        assert!(agy.capabilities.forbid_custom_agent_flag);

        let claude = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::ClaudeCode)
            .unwrap();
        assert!(claude.available);
        assert_eq!(claude.version, "2.1.0");

        let codex = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::Codex)
            .unwrap();
        assert!(!codex.available);
        assert_eq!(codex.status, MeshAgentStatus::Offline);

        let custom = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::Custom)
            .unwrap();
        assert!(custom.available);
        assert_eq!(custom.version, "0.4.2-beta");
        assert_eq!(custom.display_name, "Custom ACP (my-custom)");

        let tmp_str = tmp.path().display().to_string();
        for agent in &agents {
            let encoded = serde_json::to_string(agent).unwrap();
            assert!(
                !encoded.contains(&tmp_str),
                "leaked host path in descriptor: {encoded}"
            );
            assert!(
                !agent.display_name.contains('/'),
                "display_name must never contain paths: {}",
                agent.display_name
            );
            assert!(
                !agent.version.contains('/'),
                "version must never contain paths: {}",
                agent.version
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn probe_binary_version_drains_large_stdout_and_stderr_without_deadlock() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();

        let noisy_agy = bin_dir.join("agy");
        let script = "#!/bin/sh\necho \"antigravity-cli v3.4.5\"\ndd if=/dev/zero bs=4096 count=40 2>/dev/null\ndd if=/dev/zero bs=4096 count=40 1>&2 2>/dev/null\n";
        std::fs::write(&noisy_agy, script).unwrap();
        std::fs::set_permissions(&noisy_agy, std::fs::Permissions::from_mode(0o755)).unwrap();

        let search_path = OsString::from(bin_dir.as_os_str());
        let agents = discover_local_agents_with_path(
            "host-01",
            &AcpConfig::default(),
            Some(&search_path),
            true,
        );

        let agy = agents
            .iter()
            .find(|a| a.provider == AcpProviderKind::Antigravity)
            .unwrap();
        assert!(agy.available);
        assert_eq!(agy.version, "3.4.5");
    }

    #[test]
    fn validate_provider_args_rejects_nul_bytes_and_antigravity_agent_flag_variants() {
        let nul_args = vec!["--model".to_string(), "ok\0injected".to_string()];
        assert!(matches!(
            validate_provider_args(AcpProviderKind::Codex, &nul_args),
            Err(AcpError::InvalidConfig(_))
        ));
        assert!(matches!(
            validate_provider_args(AcpProviderKind::Antigravity, &nul_args),
            Err(AcpError::InvalidConfig(_))
        ));

        let agent_flag = vec!["--agent=custom".to_string()];
        assert!(validate_provider_args(AcpProviderKind::Antigravity, &agent_flag).is_err());

        let clean = vec!["acp".to_string(), "--stdio".to_string()];
        assert!(validate_provider_args(AcpProviderKind::Antigravity, &clean).is_ok());
    }

    #[test]
    fn sanitize_version_output_strips_paths_caps_32_chars_and_handles_empty_or_multibyte() {
        assert_eq!(sanitize_version_output(""), None);
        assert_eq!(sanitize_version_output("   \n\t\n"), None);
        assert_eq!(sanitize_version_output("no-version-token-here"), None);

        assert_eq!(
            sanitize_version_output("/usr/local/bin/agy (v1.5.22-rc.1)\nextra line"),
            Some("1.5.22-rc.1".to_string())
        );

        let long_ver = format!("cli v1.2.3-{}", "a".repeat(60));
        let sanitized = sanitize_version_output(&long_ver).expect("version parsed");
        assert_eq!(sanitized.len(), 32);

        assert_eq!(
            sanitize_version_output("版本信息🚀 v2.10.0+build.9"),
            Some("2.10.0+build.9".to_string())
        );
    }
}
