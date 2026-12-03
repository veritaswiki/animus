//! Out-of-repo personal profile loader, initializer, permission auditor, and config rollback.
//!
//! Enforces strict dual-channel isolation (`ANIMUS_CHANNEL=dev|stable`, `ANIMUS_PROFILE_DIR`):
//! - `dev`: `~/.animus-dev/` (`127.0.0.1:17421`)
//! - `stable`: `~/.animus/` (`127.0.0.1:17420`)
//! - Always invokes [`ChannelSpec::ensure_isolated`] to block cross-channel access.
//! - Refuses to initialize or load personal profile directories inside a git repository.
//! - Applies `0700` permissions on private profile directories and `0600` on sensitive files.

use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::{
    expand_tilde, normalize_lexical_path, Channel, ChannelSpec, ProfileConfig, ProtocolError,
    ENV_ANIMUS_CHANNEL, ENV_ANIMUS_PROFILE_DIR,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::{canonical_or_lexical, sanitize_identifier};
pub use crate::fs_util::{
    read_permissions_mode, set_permissions_mode, write_private_bytes, write_private_file,
    DIR_MODE_PRIVATE, FILE_MODE_PRIVATE,
};

/// Options controlling profile path resolution without reading global process state unexpectedly.
#[derive(Debug, Clone, Default)]
pub struct ProfileResolveOptions {
    /// Explicit CLI or API channel override (takes precedence over `ANIMUS_CHANNEL`).
    pub channel_override: Option<Channel>,
    /// Explicit profile directory override (takes precedence over `ANIMUS_PROFILE_DIR`).
    pub profile_dir_override: Option<PathBuf>,
    /// Optional explicit repository root that profile directories must never reside inside.
    pub repo_root_guard: Option<PathBuf>,
}

/// Summary returned after initializing an isolated out-of-repo profile directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileInitReport {
    pub channel: Channel,
    pub profile_dir: PathBuf,
    pub config_file: PathBuf,
    pub vault_file: PathBuf,
    pub created_config: bool,
    pub backup_config_path: Option<PathBuf>,
    pub directories_initialized: Vec<PathBuf>,
}

/// Loaded and validated out-of-repo profile runtime bundle.
#[derive(Debug, Clone)]
pub struct LoadedProfile {
    pub spec: ChannelSpec,
    pub config: ProfileConfig,
    pub config_loaded_from_disk: bool,
}

/// Permission audit entry for a single profile filesystem path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionAuditEntry {
    pub path: PathBuf,
    pub exists: bool,
    pub expected_mode: u32,
    pub actual_mode: Option<u32>,
    pub ok: bool,
}

/// Resolves the active [`ChannelSpec`] strictly from explicit overrides, environment variables
/// (`ANIMUS_CHANNEL`, `ANIMUS_PROFILE_DIR`), and `home_dir`.
///
/// Enforces:
/// 1. Strict channel parsing (no silent fallback on invalid `ANIMUS_CHANNEL`).
/// 2. [`ChannelSpec::ensure_isolated`] preventing `dev` from touching `~/.animus` and vice versa.
/// 3. Out-of-repo boundary check refusing profile directories inside a git repository.
pub fn resolve_channel_spec(
    home_dir: impl AsRef<Path>,
    opts: &ProfileResolveOptions,
) -> Result<ChannelSpec, CoreError> {
    let normalized_home = normalize_lexical_path(home_dir.as_ref());
    let channel_override = opts.channel_override.map(Channel::as_str);
    let profile_override = opts
        .profile_dir_override
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    let spec = ChannelSpec::resolve_isolated(
        &normalized_home,
        channel_override,
        profile_override.as_deref(),
    )?;
    ensure_outside_repo(&spec.profile_dir, opts.repo_root_guard.as_deref())?;
    Ok(spec)
}

/// Pure, deterministic variant of [`resolve_channel_spec`] suitable for unit tests and isolated
/// callers that supply environment values explicitly.
pub fn resolve_channel_spec_with_env(
    home_dir: &Path,
    channel_override: Option<Channel>,
    profile_dir_override: Option<&Path>,
    env_channel: Option<&str>,
    env_profile_dir: Option<&Path>,
    repo_root_guard: Option<&Path>,
) -> Result<ChannelSpec, CoreError> {
    let channel = match channel_override {
        Some(ch) => ch,
        None => match env_channel {
            Some(raw) if !raw.trim().is_empty() => Channel::parse(raw)?,
            _ => Channel::Stable,
        },
    };

    let raw_candidate = profile_dir_override
        .or(env_profile_dir)
        .map(|p| expand_tilde(&p.to_string_lossy(), home_dir))
        .unwrap_or_else(|| home_dir.join(channel.profile_dir_name()));

    let candidate = normalize_lexical_path(&raw_candidate);
    let normalized_home = normalize_lexical_path(home_dir);

    ensure_outside_repo(&candidate, repo_root_guard)?;
    let spec = ChannelSpec::ensure_isolated(channel, &normalized_home, &candidate)?;
    Ok(spec)
}

/// Verifies that `candidate` does not reside inside `repo_root_guard` or any ancestor git
/// repository containing a `Cargo.toml` / `config.example.toml` workspace.
pub fn ensure_outside_repo(
    candidate: &Path,
    repo_root_guard: Option<&Path>,
) -> Result<(), CoreError> {
    let norm_candidate = normalize_lexical_path(candidate);
    if let Some(repo_root) = repo_root_guard {
        let norm_repo = canonical_or_lexical(repo_root);
        let check_candidate = canonical_or_lexical(&norm_candidate);
        if check_candidate == norm_repo || check_candidate.starts_with(&norm_repo) {
            return Err(CoreError::ProfileInRepo {
                path: candidate.display().to_string(),
            });
        }
    }

    // Walk up from candidate (or its existing ancestor) looking for a `.git` marker.
    // A user's home directory is normally not a git repo, whereas any project/worktree is.
    let mut cursor = Some(norm_candidate.as_path());
    while let Some(dir) = cursor {
        let dot_git = dir.join(".git");
        if dot_git.exists() {
            return Err(CoreError::ProfileInRepo {
                path: candidate.display().to_string(),
            });
        }
        cursor = dir.parent();
    }

    Ok(())
}

/// Initializes an out-of-repo profile directory tree with strict `0700`/`0600` permissions.
///
/// Generates a channel-specific `config.toml` (with `dev` on `127.0.0.1:17421` or `stable` on
/// `127.0.0.1:17420`) and an empty out-of-repo `secrets/vault.toml`. Never reads personal config
/// from a git repository.
pub fn init_profile(spec: &ChannelSpec, overwrite: bool) -> Result<ProfileInitReport, CoreError> {
    ensure_outside_repo(&spec.profile_dir, None)?;

    let secrets_dir = secrets_dir_for(spec);
    let evolution_dir = evolution_dir_for(spec);
    let artifacts_dir = artifacts_dir_for(spec);
    let cas_objects = spec.cas_dir.join("objects");
    let cas_manifests = spec.cas_dir.join("manifests");
    let cas_refs = spec.cas_dir.join("refs");

    let dirs = vec![
        spec.profile_dir.clone(),
        spec.run_dir.clone(),
        spec.gemini_dir.clone(),
        spec.cas_dir.clone(),
        cas_objects,
        cas_manifests,
        cas_refs,
        spec.traces_dir.clone(),
        spec.backups_dir.clone(),
        spec.plugins_dir.clone(),
        secrets_dir.clone(),
        evolution_dir,
        artifacts_dir,
    ];

    for dir in &dirs {
        fs::create_dir_all(dir)?;
        set_permissions_mode(dir, DIR_MODE_PRIVATE)?;
    }

    let mut backup_config_path = None;
    let created_config = if spec.config_file.exists() {
        if overwrite {
            let backup = backup_config(spec, "reinit")?;
            backup_config_path = Some(backup);
            let default_cfg = default_config_for_channel(spec.channel);
            write_private_file(&spec.config_file, &render_profile_toml(&default_cfg)?)?;
            true
        } else {
            set_permissions_mode(&spec.config_file, FILE_MODE_PRIVATE)?;
            false
        }
    } else {
        let default_cfg = default_config_for_channel(spec.channel);
        write_private_file(&spec.config_file, &render_profile_toml(&default_cfg)?)?;
        true
    };

    let vault_file = vault_file_for(spec);
    if !vault_file.exists() {
        let vault_template = concat!(
            "# Animus out-of-repo Varlock secret vault (0600).\n",
            "# Populate key = \"value\" pairs referenced via @secret:<name> in config.toml.\n",
            "# NEVER copy this file into any git repository.\n",
        );
        write_private_file(&vault_file, vault_template)?;
    } else {
        set_permissions_mode(&vault_file, FILE_MODE_PRIVATE)?;
    }

    Ok(ProfileInitReport {
        channel: spec.channel,
        profile_dir: spec.profile_dir.clone(),
        config_file: spec.config_file.clone(),
        vault_file,
        created_config,
        backup_config_path,
        directories_initialized: dirs,
    })
}

/// Loads and validates `<profile_dir>/config.toml`, enforcing out-of-repo isolation and strict
/// channel matching between `spec.channel` and `config.channel.mode`.
pub fn load_profile(spec: &ChannelSpec) -> Result<LoadedProfile, CoreError> {
    load_profile_from_path(spec, &spec.config_file)
}

/// Loads and validates an explicit out-of-repo TOML config file against `spec`, enforcing both
/// out-of-repo boundaries and strict `config.channel.mode == spec.channel` matching.
pub fn load_profile_from_path(
    spec: &ChannelSpec,
    config_path: &Path,
) -> Result<LoadedProfile, CoreError> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    ensure_outside_repo(config_path, None)?;
    if !config_path.exists() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!(
                "profile config not found at '{}'; run `animus init-profile --channel {}`",
                config_path.display(),
                spec.channel
            ),
        )));
    }
    let raw = fs::read_to_string(config_path)?;
    let config = ProfileConfig::parse_toml(&raw)?;
    if config.channel.mode != spec.channel {
        return Err(CoreError::Protocol(ProtocolError::CrossChannelViolation {
            channel: spec.channel.to_string(),
            path: format!(
                "{} declares channel.mode = '{}'",
                config_path.display(),
                config.channel.mode
            ),
        }));
    }
    Ok(LoadedProfile {
        spec: spec.clone(),
        config,
        config_loaded_from_disk: true,
    })
}

/// Loads `<profile_dir>/config.toml` if present, or synthesizes a validated channel-isolated
/// default [`ProfileConfig`] without touching any repository files.
pub fn load_profile_or_default(spec: &ChannelSpec) -> Result<LoadedProfile, CoreError> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    if spec.config_file.exists() {
        load_profile(spec)
    } else {
        let config = default_config_for_channel(spec.channel);
        config.validate()?;
        Ok(LoadedProfile {
            spec: spec.clone(),
            config,
            config_loaded_from_disk: false,
        })
    }
}

/// Returns a validated default [`ProfileConfig`] tailored to the requested [`Channel`].
pub fn default_config_for_channel(channel: Channel) -> ProfileConfig {
    let mut cfg = ProfileConfig::default();
    cfg.channel.mode = channel;
    cfg.daemon.bind_addr = channel.http_bind_addr().to_string();
    cfg
}

/// Audits `0700` directory and `0600` file permissions across the channel profile layout.
pub fn verify_profile_permissions(spec: &ChannelSpec) -> Vec<PermissionAuditEntry> {
    let checks: Vec<(PathBuf, u32)> = vec![
        (spec.profile_dir.clone(), DIR_MODE_PRIVATE),
        (spec.run_dir.clone(), DIR_MODE_PRIVATE),
        (spec.gemini_dir.clone(), DIR_MODE_PRIVATE),
        (secrets_dir_for(spec), DIR_MODE_PRIVATE),
        (spec.config_file.clone(), FILE_MODE_PRIVATE),
        (vault_file_for(spec), FILE_MODE_PRIVATE),
    ];

    let mut results: Vec<PermissionAuditEntry> = checks
        .into_iter()
        .map(|(path, expected)| audit_single_path(path, expected))
        .collect();

    for sock in [&spec.uds_socket_path, &spec.mcp_uds_socket_path] {
        if sock.exists() {
            results.push(audit_single_path(sock.clone(), FILE_MODE_PRIVATE));
        }
    }

    results
}

/// Creates an atomic timestamped backup of `<profile_dir>/config.toml` inside `spec.backups_dir`.
pub fn backup_config(spec: &ChannelSpec, label: &str) -> Result<PathBuf, CoreError> {
    if !spec.config_file.exists() {
        return Err(CoreError::RollbackUnavailable(format!(
            "cannot back up missing config '{}'",
            spec.config_file.display()
        )));
    }
    fs::create_dir_all(&spec.backups_dir)?;
    set_permissions_mode(&spec.backups_dir, DIR_MODE_PRIVATE)?;
    let safe_label = sanitize_identifier(label, "backup");
    let ts = Utc::now().format("%Y%m%dT%H%M%S%.6fZ");
    let backup_path = spec
        .backups_dir
        .join(format!("config-{ts}-{safe_label}.toml"));
    let contents = fs::read_to_string(&spec.config_file)?;
    write_private_file(&backup_path, &contents)?;
    Ok(backup_path)
}

/// Lists sorted valid `config-*.toml` backup filenames under `spec.backups_dir`.
pub fn list_config_backups(spec: &ChannelSpec) -> Vec<String> {
    let Ok(rd) = fs::read_dir(&spec.backups_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("config-") && n.ends_with(".toml"))
        .collect();
    names.sort();
    names
}

/// Atomically restores `<profile_dir>/config.toml` from the newest valid backup in `backups_dir`.
pub fn rollback_latest_config(spec: &ChannelSpec) -> Result<PathBuf, CoreError> {
    if !spec.backups_dir.exists() {
        return Err(CoreError::RollbackUnavailable(format!(
            "no config backups directory at '{}'",
            spec.backups_dir.display()
        )));
    }
    let mut backups: Vec<PathBuf> = fs::read_dir(&spec.backups_dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("config-") && n.ends_with(".toml"))
                .unwrap_or(false)
        })
        .collect();
    backups.sort();
    let latest = backups.pop().ok_or_else(|| {
        CoreError::RollbackUnavailable(format!(
            "no config-*.toml snapshots found in '{}'",
            spec.backups_dir.display()
        ))
    })?;

    restore_config_from_backup_path(spec, &latest)
}

/// Atomically restores `<profile_dir>/config.toml` from a named `config-*.toml` snapshot under
/// `spec.backups_dir` (blocking path traversal and cross-channel snapshots).
pub fn rollback_config_by_name(
    spec: &ChannelSpec,
    backup_name: &str,
) -> Result<PathBuf, CoreError> {
    let trimmed = backup_name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed.starts_with("config-")
        || !trimmed.ends_with(".toml")
    {
        return Err(CoreError::RollbackUnavailable(format!(
            "invalid config backup name '{trimmed}'; expected 'config-*.toml'"
        )));
    }
    let backup_path = spec.backups_dir.join(trimmed);
    if !backup_path.exists() {
        return Err(CoreError::RollbackUnavailable(format!(
            "config backup '{}' not found under '{}'",
            trimmed,
            spec.backups_dir.display()
        )));
    }
    restore_config_from_backup_path(spec, &backup_path)
}

fn restore_config_from_backup_path(
    spec: &ChannelSpec,
    backup_path: &Path,
) -> Result<PathBuf, CoreError> {
    let raw = fs::read_to_string(backup_path)?;
    let parsed = ProfileConfig::parse_toml(&raw)?;
    if parsed.channel.mode != spec.channel {
        return Err(CoreError::Protocol(ProtocolError::CrossChannelViolation {
            channel: spec.channel.to_string(),
            path: backup_path.display().to_string(),
        }));
    }

    write_private_file(&spec.config_file, &raw)?;
    Ok(backup_path.to_path_buf())
}

/// Returns `<profile_dir>/secrets`.
pub fn secrets_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("secrets")
}

/// Returns `<profile_dir>/secrets/vault.toml`.
pub fn vault_file_for(spec: &ChannelSpec) -> PathBuf {
    secrets_dir_for(spec).join("vault.toml")
}

/// Returns `<profile_dir>/evolution`.
pub fn evolution_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("evolution")
}

/// Returns `<profile_dir>/artifacts`.
pub fn artifacts_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("artifacts")
}

/// Returns `<profile_dir>/trusted_dirs.json`.
pub fn trusted_dirs_file_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("trusted_dirs.json")
}

/// Returns `<profile_dir>/mcp_servers.toml`.
pub fn mcp_servers_file_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("mcp_servers.toml")
}

/// Helper for inspecting the active environment variable names cleanly.
pub fn channel_env_snapshot() -> (Option<String>, Option<String>) {
    (
        std::env::var(ENV_ANIMUS_CHANNEL).ok(),
        std::env::var(ENV_ANIMUS_PROFILE_DIR).ok(),
    )
}

fn audit_single_path(path: PathBuf, expected_mode: u32) -> PermissionAuditEntry {
    if !path.exists() {
        return PermissionAuditEntry {
            path,
            exists: false,
            expected_mode,
            actual_mode: None,
            ok: false,
        };
    }
    match read_permissions_mode(&path) {
        Ok(Some(actual)) => PermissionAuditEntry {
            path,
            exists: true,
            expected_mode,
            actual_mode: Some(actual),
            ok: actual == expected_mode,
        },
        Ok(None) => PermissionAuditEntry {
            path,
            exists: true,
            expected_mode,
            actual_mode: None,
            ok: true,
        },
        Err(_) => PermissionAuditEntry {
            path,
            exists: true,
            expected_mode,
            actual_mode: None,
            ok: false,
        },
    }
}

fn render_profile_toml(cfg: &ProfileConfig) -> Result<String, CoreError> {
    let body = toml::to_string_pretty(cfg)?;
    Ok(format!(
        "# Animus out-of-repo profile configuration (channel: {})\n# Managed outside git repositories with 0600 permissions.\n\n{body}",
        cfg.channel.mode
    ))
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn resolves_dev_and_stable_with_strict_isolation() {
        let tmp = tempdir().unwrap();
        let home = tmp.path();

        let stable =
            resolve_channel_spec_with_env(home, None, None, None, None, None).expect("stable");
        assert_eq!(stable.channel, Channel::Stable);
        assert_eq!(stable.profile_dir, home.join(".animus"));
        assert_eq!(stable.http_port, 17420);

        let dev =
            resolve_channel_spec_with_env(home, None, None, Some("dev"), None, None).expect("dev");
        assert_eq!(dev.channel, Channel::Dev);
        assert_eq!(dev.profile_dir, home.join(".animus-dev"));
        assert_eq!(dev.http_port, 17421);

        // Cross-channel violation must be rejected.
        let err = resolve_channel_spec_with_env(
            home,
            Some(Channel::Dev),
            None,
            None,
            Some(&home.join(".animus")),
            None,
        )
        .expect_err("dev targeting .animus must fail");
        assert!(matches!(
            err,
            CoreError::Protocol(ProtocolError::CrossChannelViolation { .. })
        ));
    }

    #[test]
    fn refuses_profile_inside_git_repository() {
        let tmp = tempdir().unwrap();
        let home = tmp.path();
        let fake_repo = home.join("project-repo");
        fs::create_dir_all(fake_repo.join(".git")).unwrap();

        let err = resolve_channel_spec_with_env(
            home,
            Some(Channel::Dev),
            Some(&fake_repo.join("profile")),
            None,
            None,
            Some(&fake_repo),
        )
        .expect_err("profile inside git repo must be rejected");
        assert!(matches!(err, CoreError::ProfileInRepo { .. }));
    }

    #[test]
    fn init_load_permissions_and_config_rollback() {
        let tmp = tempdir().unwrap();
        let home = tmp.path();
        let spec = resolve_channel_spec_with_env(home, Some(Channel::Dev), None, None, None, None)
            .expect("dev spec");

        let report = init_profile(&spec, false).expect("init profile");
        assert!(report.created_config);
        assert!(spec.config_file.exists());
        assert!(report.vault_file.exists());

        let audit = verify_profile_permissions(&spec);
        assert!(!audit.is_empty());
        assert!(
            audit.iter().all(|a| a.ok),
            "all initialized permissions must match 0700/0600: {audit:?}"
        );

        let loaded = load_profile(&spec).expect("load dev profile");
        assert_eq!(loaded.config.channel.mode, Channel::Dev);
        assert_eq!(loaded.config.daemon.bind_addr, "127.0.0.1:17421");

        // Mutate config after creating backup, then roll back cleanly.
        let backup = backup_config(&spec, "before-edit").expect("backup");
        assert!(backup.exists());

        let mut modified = loaded.config.clone();
        modified.daemon.log_level = "debug".to_string();
        write_private_file(&spec.config_file, &render_profile_toml(&modified).unwrap()).unwrap();
        assert_eq!(
            load_profile(&spec).unwrap().config.daemon.log_level,
            "debug"
        );

        let restored = rollback_latest_config(&spec).expect("rollback");
        assert_eq!(restored, backup);
        assert_eq!(load_profile(&spec).unwrap().config.daemon.log_level, "info");
    }

    #[test]
    fn rejects_mismatched_channel_inside_config_toml() {
        let tmp = tempdir().unwrap();
        let home = tmp.path();
        let dev_spec = Channel::Dev.spec(home);
        init_profile(&dev_spec, false).unwrap();

        // Tamper config.toml to declare stable mode inside .animus-dev.
        let stable_cfg = default_config_for_channel(Channel::Stable);
        write_private_file(
            &dev_spec.config_file,
            &render_profile_toml(&stable_cfg).unwrap(),
        )
        .unwrap();

        let err = load_profile(&dev_spec).expect_err("channel mismatch must fail");
        assert!(matches!(
            err,
            CoreError::Protocol(ProtocolError::CrossChannelViolation { .. })
        ));
    }

    #[test]
    fn load_profile_from_path_rejects_in_repo_and_rollback_by_name_blocks_traversal() {
        let tmp = tempdir().unwrap();
        let home = tmp.path();
        let dev_spec = Channel::Dev.spec(home);
        init_profile(&dev_spec, false).unwrap();

        let fake_repo = home.join("repo");
        fs::create_dir_all(fake_repo.join(".git")).unwrap();
        let in_repo_cfg = fake_repo.join("config.toml");
        write_private_file(
            &in_repo_cfg,
            &render_profile_toml(&default_config_for_channel(Channel::Dev)).unwrap(),
        )
        .unwrap();

        let err = load_profile_from_path(&dev_spec, &in_repo_cfg)
            .expect_err("in-repo explicit config must be rejected");
        assert!(matches!(err, CoreError::ProfileInRepo { .. }));

        let backup = backup_config(&dev_spec, "named-snap").unwrap();
        let backup_name = backup.file_name().unwrap().to_str().unwrap().to_string();

        let bad_rb = rollback_config_by_name(&dev_spec, "../config.toml")
            .expect_err("path traversal in backup name must fail");
        assert!(matches!(bad_rb, CoreError::RollbackUnavailable(_)));

        let restored = rollback_config_by_name(&dev_spec, &backup_name).unwrap();
        assert_eq!(restored, backup);
    }
}
