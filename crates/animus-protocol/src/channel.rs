mod path;

#[cfg(test)]
mod channel_test;

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;

pub use path::{
    canonicalize_existing_ancestor, ensure_path_outside_repo, expand_tilde, normalize_lexical_path,
};

pub const ENV_ANIMUS_CHANNEL: &str = "ANIMUS_CHANNEL";
pub const ENV_ANIMUS_PROFILE_DIR: &str = "ANIMUS_PROFILE_DIR";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Dev,
    #[default]
    Stable,
}

impl Channel {
    const fn pick<T: Copy>(self, dev: T, stable: T) -> T {
        match self {
            Self::Dev => dev,
            Self::Stable => stable,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ProtocolError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dev" => Ok(Self::Dev),
            "stable" => Ok(Self::Stable),
            other => Err(ProtocolError::InvalidChannel(other.to_string())),
        }
    }

    pub fn from_env() -> Result<Self, ProtocolError> {
        match std::env::var(ENV_ANIMUS_CHANNEL) {
            Ok(val) if !val.trim().is_empty() => Self::parse(&val),
            Ok(_) | Err(std::env::VarError::NotPresent) => Ok(Self::Stable),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err(ProtocolError::InvalidChannel("<non-unicode>".to_string()))
            }
        }
    }

    pub const fn as_str(self) -> &'static str {
        self.pick("dev", "stable")
    }

    pub const fn profile_dir_name(self) -> &'static str {
        self.pick(".animus-dev", ".animus")
    }

    pub const fn acp_app_data_dir(self) -> &'static str {
        self.pick("antigravity-acp-dev", "antigravity-acp-stable")
    }

    pub const fn http_port(self) -> u16 {
        self.pick(17421, 17420)
    }

    pub const fn http_bind_addr(self) -> &'static str {
        self.pick("127.0.0.1:17421", "127.0.0.1:17420")
    }

    pub const fn macos_bundle_id(self) -> &'static str {
        self.pick("wiki.veritas.animus.dev", "wiki.veritas.animus")
    }

    pub const fn macos_app_name(self) -> &'static str {
        self.pick("Animus Dev.app", "Animus.app")
    }

    pub const fn systemd_service_name(self) -> &'static str {
        self.pick("animus-daemon-dev.service", "animus-daemon.service")
    }

    pub const fn launchd_plist_name(self) -> &'static str {
        self.pick(
            "wiki.veritas.animus.dev.daemon.plist",
            "wiki.veritas.animus.daemon.plist",
        )
    }

    pub const fn daemon_binary_name(self) -> &'static str {
        self.pick("animus-daemon-dev", "animus-daemon")
    }

    pub fn spec(self, home_dir: impl AsRef<Path>) -> ChannelSpec {
        ChannelSpec::from_profile_dir(self, home_dir.as_ref().join(self.profile_dir_name()))
    }

    pub const fn opposite(self) -> Self {
        self.pick(Self::Stable, Self::Dev)
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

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
        let resolved_forbidden = canonicalize_existing_ancestor(&forbidden_dir);
        let resolved_candidate = canonicalize_existing_ancestor(&candidate);
        if candidate.starts_with(&forbidden_dir)
            || resolved_candidate.starts_with(&resolved_forbidden)
        {
            return Err(ProtocolError::CrossChannelViolation {
                channel: channel.to_string(),
                path: candidate.display().to_string(),
            });
        }
        Ok(Self::from_profile_dir(channel, candidate))
    }

    pub fn resolve_isolated(
        home_dir: impl AsRef<Path>,
        channel_override: Option<&str>,
        profile_dir_override: Option<&str>,
    ) -> Result<Self, ProtocolError> {
        let channel = match non_empty_trimmed(channel_override) {
            Some(raw) => Channel::parse(raw)?,
            None => Channel::from_env()?,
        };
        let home = home_dir.as_ref();
        let env_profile = std::env::var(ENV_ANIMUS_PROFILE_DIR).ok();
        let custom_dir = non_empty_trimmed(profile_dir_override)
            .or_else(|| non_empty_trimmed(env_profile.as_deref()));

        match custom_dir {
            Some(raw_dir) => Self::ensure_isolated(channel, home, expand_tilde(raw_dir, home)),
            None => Ok(channel.spec(home)),
        }
    }
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}
