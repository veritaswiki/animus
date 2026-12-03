use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;

/// Environment variable selecting the active runtime isolation channel.
pub const ENV_ANIMUS_CHANNEL: &str = "ANIMUS_CHANNEL";

/// Optional environment variable overriding the out-of-repo profile directory.
pub const ENV_ANIMUS_PROFILE_DIR: &str = "ANIMUS_PROFILE_DIR";

/// Hard-isolated runtime channel (`dev` vs `stable`).
///
/// Mirrors the dual-channel isolation specification:
/// - `dev`: `~/.animus-dev`, port `17421`, bundle `wiki.veritas.animus.dev`, `animus-daemon-dev.service`
/// - `stable`: `~/.animus`, port `17420`, bundle `wiki.veritas.animus`, `animus-daemon.service`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Isolated development verification channel (never touches stable state).
    Dev,
    /// Production daily-driver channel (default).
    #[default]
    Stable,
}

impl Channel {
    /// Strict explicit parser. Rejects unknown strings rather than silently falling back.
    pub fn parse(raw: &str) -> Result<Self, ProtocolError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dev" => Ok(Self::Dev),
            "stable" => Ok(Self::Stable),
            other => Err(ProtocolError::InvalidChannel(other.to_string())),
        }
    }

    /// Reads [`ENV_ANIMUS_CHANNEL`] if set; defaults to [`Channel::Stable`] when unset.
    /// Returns an error if the environment variable is set to an invalid value.
    pub fn from_env() -> Result<Self, ProtocolError> {
        match std::env::var(ENV_ANIMUS_CHANNEL) {
            Ok(val) if !val.trim().is_empty() => Self::parse(&val),
            Ok(_) | Err(std::env::VarError::NotPresent) => Ok(Self::Stable),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err(ProtocolError::InvalidChannel("<non-unicode>".to_string()))
            }
        }
    }

    /// Canonical lowercase string identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Stable => "stable",
        }
    }

    /// Profile directory basename under the user's home directory.
    pub const fn profile_dir_name(self) -> &'static str {
        match self {
            Self::Dev => ".animus-dev",
            Self::Stable => ".animus",
        }
    }

    /// Isolated ACP `--app-data-dir` identifier.
    pub const fn acp_app_data_dir(self) -> &'static str {
        match self {
            Self::Dev => "antigravity-acp-dev",
            Self::Stable => "antigravity-acp-stable",
        }
    }

    /// Localhost HTTP/2 + SSE daemon port.
    pub const fn http_port(self) -> u16 {
        match self {
            Self::Dev => 17421,
            Self::Stable => 17420,
        }
    }

    /// Localhost HTTP/2 + SSE bind address (`127.0.0.1:<port>`).
    pub const fn http_bind_addr(self) -> &'static str {
        match self {
            Self::Dev => "127.0.0.1:17421",
            Self::Stable => "127.0.0.1:17420",
        }
    }

    /// macOS `CFBundleIdentifier`.
    pub const fn macos_bundle_id(self) -> &'static str {
        match self {
            Self::Dev => "wiki.veritas.animus.dev",
            Self::Stable => "wiki.veritas.animus",
        }
    }

    /// macOS `.app` bundle display name.
    pub const fn macos_app_name(self) -> &'static str {
        match self {
            Self::Dev => "Animus Dev.app",
            Self::Stable => "Animus.app",
        }
    }

    /// Linux systemd unit name.
    pub const fn systemd_service_name(self) -> &'static str {
        match self {
            Self::Dev => "animus-daemon-dev.service",
            Self::Stable => "animus-daemon.service",
        }
    }

    /// macOS LaunchAgent plist filename.
    pub const fn launchd_plist_name(self) -> &'static str {
        match self {
            Self::Dev => "wiki.veritas.animus.dev.daemon.plist",
            Self::Stable => "wiki.veritas.animus.daemon.plist",
        }
    }

    /// Installed daemon executable filename under `~/.local/bin/`.
    pub const fn daemon_binary_name(self) -> &'static str {
        match self {
            Self::Dev => "animus-daemon-dev",
            Self::Stable => "animus-daemon",
        }
    }

    /// Derives the complete deterministic [`ChannelSpec`] anchored at `home_dir`.
    pub fn spec(self, home_dir: impl AsRef<Path>) -> ChannelSpec {
        let profile_dir = home_dir.as_ref().join(self.profile_dir_name());
        ChannelSpec::from_profile_dir(self, profile_dir)
    }

    /// Returns the opposite channel for cross-channel boundary assertions.
    pub const fn opposite(self) -> Self {
        match self {
            Self::Dev => Self::Stable,
            Self::Stable => Self::Dev,
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Complete deterministic filesystem, network, and OS service layout for a [`Channel`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSpec {
    pub channel: Channel,
    pub profile_dir: PathBuf,
    pub config_file: PathBuf,
    pub gemini_dir: PathBuf,
    pub app_data_dir: String,
    pub run_dir: PathBuf,
    pub uds_socket_path: PathBuf,
    pub mcp_uds_socket_path: PathBuf,
    pub cas_dir: PathBuf,
    pub traces_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub plugins_dir: PathBuf,
    pub http_port: u16,
    pub http_bind_addr: String,
    pub macos_bundle_id: String,
    pub macos_app_name: String,
    pub systemd_service: String,
    pub launchd_plist: String,
    pub daemon_binary_name: String,
}

impl ChannelSpec {
    /// Constructs a [`ChannelSpec`] from an explicit out-of-repo `profile_dir`.
    pub fn from_profile_dir(channel: Channel, profile_dir: PathBuf) -> Self {
        let run_dir = profile_dir.join("run");
        Self {
            channel,
            config_file: profile_dir.join("config.toml"),
            gemini_dir: profile_dir.join("gemini"),
            app_data_dir: channel.acp_app_data_dir().to_string(),
            uds_socket_path: run_dir.join("animus-daemon.sock"),
            mcp_uds_socket_path: run_dir.join("animus-mcp.sock"),
            cas_dir: profile_dir.join("cas"),
            traces_dir: profile_dir.join("traces"),
            backups_dir: profile_dir.join("backups"),
            plugins_dir: profile_dir.join("plugins"),
            run_dir,
            profile_dir,
            http_port: channel.http_port(),
            http_bind_addr: channel.http_bind_addr().to_string(),
            macos_bundle_id: channel.macos_bundle_id().to_string(),
            macos_app_name: channel.macos_app_name().to_string(),
            systemd_service: channel.systemd_service_name().to_string(),
            launchd_plist: channel.launchd_plist_name().to_string(),
            daemon_binary_name: channel.daemon_binary_name().to_string(),
        }
    }

    /// Validates that `candidate_profile_dir` does not collide with the opposite channel's
    /// default directory under `home_dir` (lexically normalized to block `..` traversal).
    pub fn ensure_isolated(
        channel: Channel,
        home_dir: impl AsRef<Path>,
        candidate_profile_dir: impl AsRef<Path>,
    ) -> Result<Self, ProtocolError> {
        let forbidden_dir = normalize_lexical_path(
            &home_dir
                .as_ref()
                .join(channel.opposite().profile_dir_name()),
        );
        let candidate = normalize_lexical_path(candidate_profile_dir.as_ref());
        if candidate == forbidden_dir || candidate.starts_with(&forbidden_dir) {
            return Err(ProtocolError::CrossChannelViolation {
                channel: channel.to_string(),
                path: candidate.display().to_string(),
            });
        }
        Ok(Self::from_profile_dir(channel, candidate))
    }

    /// Pure-std canonical resolver for `(channel_override, profile_dir_override)` anchored at
    /// `home_dir` with `~/` expansion, lexical normalization, strict channel parsing (zero silent
    /// fallback), and cross-channel isolation enforcement.
    ///
    /// Shared by `animus-hook` (`<2ms` zero-async path) and `animus-core::profile`.
    pub fn resolve_isolated(
        home_dir: impl AsRef<Path>,
        channel_override: Option<&str>,
        profile_dir_override: Option<&str>,
    ) -> Result<Self, ProtocolError> {
        let channel = match channel_override {
            Some(raw) if !raw.trim().is_empty() => Channel::parse(raw)?,
            _ => Channel::from_env()?,
        };
        let home = home_dir.as_ref();
        let env_profile = std::env::var(ENV_ANIMUS_PROFILE_DIR).ok();
        let custom_dir = profile_dir_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                env_profile
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });

        match custom_dir {
            Some(raw_dir) => {
                let expanded = expand_tilde(raw_dir, home);
                Self::ensure_isolated(channel, home, expanded)
            }
            None => Ok(channel.spec(home)),
        }
    }
}

/// Expands a leading `~` or `~/` against `home_dir` (pure std, zero external deps).
pub fn expand_tilde(raw: &str, home_dir: &Path) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home_dir.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home_dir.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Lexically normalizes `.` and `..` components without requiring the path to exist on disk.
pub fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolves the deepest existing ancestor via `std::fs::canonicalize` and re-appends the
/// remaining non-existent suffix (after lexical normalization).
///
/// Pure-std helper shared across `animus-protocol`, `animus-core`, and `animus-hook` so symlinks
/// pointing into a git repository cannot bypass out-of-repo isolation checks even when the target
/// leaf directory does not yet exist on disk.
pub fn canonicalize_existing_ancestor(path: &Path) -> PathBuf {
    let normalized = normalize_lexical_path(path);
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = normalized.as_path();
    loop {
        if let Ok(canon) = std::fs::canonicalize(cursor) {
            let mut out = canon;
            for part in suffix.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (cursor.file_name(), cursor.parent()) {
            (Some(name), Some(parent)) => {
                suffix.push(name.to_os_string());
                cursor = parent;
            }
            _ => return normalized,
        }
    }
}

/// Pure-std canonical out-of-repo guard ensuring a profile/config path never resides inside a
/// git repository (directly, via `..`, or via an ancestor symlink) or `repo_root_guard`.
pub fn ensure_path_outside_repo(
    candidate: &Path,
    repo_root_guard: Option<&Path>,
) -> Result<(), ProtocolError> {
    let abs_candidate = if candidate.is_absolute() {
        normalize_lexical_path(candidate)
    } else if let Ok(cwd) = std::env::current_dir() {
        normalize_lexical_path(&cwd.join(candidate))
    } else {
        normalize_lexical_path(candidate)
    };
    let resolved_candidate = canonicalize_existing_ancestor(&abs_candidate);

    if let Some(repo_root) = repo_root_guard {
        let abs_repo = if repo_root.is_absolute() {
            normalize_lexical_path(repo_root)
        } else if let Ok(cwd) = std::env::current_dir() {
            normalize_lexical_path(&cwd.join(repo_root))
        } else {
            normalize_lexical_path(repo_root)
        };
        let resolved_repo = canonicalize_existing_ancestor(&abs_repo);
        if resolved_candidate == resolved_repo
            || resolved_candidate.starts_with(&resolved_repo)
            || abs_candidate == abs_repo
            || abs_candidate.starts_with(&abs_repo)
        {
            return Err(ProtocolError::ConfigValidation(format!(
                "profile path '{}' must reside outside any git repository",
                candidate.display()
            )));
        }
    }

    for check_path in [&abs_candidate, &resolved_candidate] {
        let mut cursor = Some(check_path.as_path());
        while let Some(dir) = cursor {
            if dir.join(".git").exists() {
                return Err(ProtocolError::ConfigValidation(format!(
                    "profile path '{}' must reside outside any git repository",
                    candidate.display()
                )));
            }
            cursor = dir.parent();
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_parse_is_strict() {
        assert_eq!(Channel::parse("dev").unwrap(), Channel::Dev);
        assert_eq!(Channel::parse("DEV").unwrap(), Channel::Dev);
        assert_eq!(Channel::parse("stable").unwrap(), Channel::Stable);
        assert_eq!(Channel::parse(" Stable ").unwrap(), Channel::Stable);
        assert!(matches!(
            Channel::parse("canary"),
            Err(ProtocolError::InvalidChannel(_))
        ));
        assert!(matches!(
            Channel::parse(""),
            Err(ProtocolError::InvalidChannel(_))
        ));
    }

    #[test]
    fn deterministic_dev_and_stable_specs_match_table_7() {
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
        assert_eq!(dev.http_port, 17421);
        assert_eq!(dev.http_bind_addr, "127.0.0.1:17421");
        assert_eq!(dev.macos_bundle_id, "wiki.veritas.animus.dev");
        assert_eq!(dev.macos_app_name, "Animus Dev.app");
        assert_eq!(dev.systemd_service, "animus-daemon-dev.service");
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
        assert_eq!(stable.daemon_binary_name, "animus-daemon");

        assert_ne!(dev.http_port, stable.http_port);
        assert_ne!(dev.macos_bundle_id, stable.macos_bundle_id);
        assert_ne!(dev.uds_socket_path, stable.uds_socket_path);
    }

    #[test]
    fn cross_channel_guard_rejects_opposite_profile_dir() {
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

        let ok = ChannelSpec::ensure_isolated(Channel::Dev, home, home.join(".animus-dev"))
            .expect("dev targeting .animus-dev should succeed");
        assert_eq!(ok.channel, Channel::Dev);
    }

    #[cfg(unix)]
    #[test]
    fn ensure_path_outside_repo_blocks_symlink_escape_into_git_repo() {
        use std::os::unix::fs::symlink;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "animus-proto-symlink-{}-{nonce}",
            std::process::id()
        ));
        let repo_dir = root.join("my-repo");
        let outside_dir = root.join("outside");
        let link_into_repo = outside_dir.join("linked-profile");

        std::fs::create_dir_all(repo_dir.join(".git")).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        symlink(&repo_dir, &link_into_repo).unwrap();

        // Clean path outside any git repo is accepted.
        ensure_path_outside_repo(&outside_dir.join("clean-profile"), None)
            .expect("path outside git repo should pass");

        // Symlink directly pointing into a git repo is rejected.
        let err_direct = ensure_path_outside_repo(&link_into_repo, None)
            .expect_err("symlink pointing into git repo must be rejected");
        assert!(err_direct
            .to_string()
            .contains("outside any git repository"));

        // Non-existent nested child under a symlink into a git repo is also rejected.
        let err_nested = ensure_path_outside_repo(&link_into_repo.join("nested/sub"), None)
            .expect_err("non-existent descendant under repo symlink must be rejected");
        assert!(err_nested
            .to_string()
            .contains("outside any git repository"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
