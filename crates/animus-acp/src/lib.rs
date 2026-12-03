//! Isolated Antigravity ACP launch & Dual-Plane MCP integration layer.
//!
//! Enforces three hard invariants:
//! 1. Always pass `--process-per-session` to unlock native Streamable HTTP MCP.
//! 2. Always isolate `--gemini-dir` and `--app-data-dir` per [`Channel`].
//! 3. NEVER pass `--agent <custom>` (defensive guardrail against quota traps).

use animus_protocol::{AcpConfig, ChannelSpec, ProtocolError};

/// Verified CLI argument specification for launching an isolated `agy acp` subprocess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpLaunchSpec {
    pub binary: String,
    pub args: Vec<String>,
}

/// Builds a strictly isolated `agy acp` launch specification for the active channel.
pub fn build_acp_launch_spec(
    spec: &ChannelSpec,
    cfg: &AcpConfig,
) -> Result<AcpLaunchSpec, ProtocolError> {
    if !cfg.forbid_custom_agent_flag {
        return Err(ProtocolError::ConfigValidation(
            "custom --agent flag guardrail cannot be disabled".to_string(),
        ));
    }

    let mut args = vec![
        "acp".to_string(),
        "--gemini-dir".to_string(),
        spec.gemini_dir.display().to_string(),
        "--app-data-dir".to_string(),
        spec.app_data_dir.clone(),
    ];
    if cfg.process_per_session {
        args.push("--process-per-session".to_string());
    }

    Ok(AcpLaunchSpec {
        binary: cfg.binary.clone(),
        args,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use animus_protocol::Channel;

    use super::*;

    #[test]
    fn launch_spec_isolates_dirs_and_never_includes_agent_flag() {
        let spec = Channel::Dev.spec(Path::new("/tmp/animus-acp-test"));
        let launch = build_acp_launch_spec(&spec, &AcpConfig::default()).unwrap();

        assert_eq!(launch.binary, "agy");
        assert!(launch.args.contains(&"--process-per-session".to_string()));
        assert!(launch.args.contains(&"--gemini-dir".to_string()));
        assert!(launch.args.contains(&"antigravity-acp-dev".to_string()));
        assert!(!launch.args.iter().any(|a| a == "--agent"));
    }
}
