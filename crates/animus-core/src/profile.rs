use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use animus_protocol::{
    ensure_path_outside_repo, expand_tilde, normalize_lexical_path, Channel, ChannelSpec,
    ProfileConfig, ProtocolError, ENV_ANIMUS_CHANNEL, ENV_ANIMUS_PROFILE_DIR,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::sanitize_identifier;
pub use crate::fs_util::{
    read_permissions_mode, set_permissions_mode, write_private_bytes, write_private_file,
    DIR_MODE_PRIVATE, FILE_MODE_PRIVATE,
};

const MAX_PROFILE_CONFIG_BYTES: usize = 1024 * 1024;
pub const DEFAULT_AXIOM_MAX_NET_PROD_LOC_DELTA: i64 = 500;
pub const DEFAULT_AXIOM_MAX_FILE_PROD_LOC: usize = 750;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxiomGateConfig {
    pub ratchet_enabled: bool,
    pub max_net_prod_loc_delta: i64,
    pub max_file_prod_loc: usize,
    pub ternary_sloc_enabled: bool,
    pub zero_human_comments: bool,
}

impl Default for AxiomGateConfig {
    fn default() -> Self {
        Self {
            ratchet_enabled: true,
            max_net_prod_loc_delta: DEFAULT_AXIOM_MAX_NET_PROD_LOC_DELTA,
            max_file_prod_loc: DEFAULT_AXIOM_MAX_FILE_PROD_LOC,
            ternary_sloc_enabled: true,
            zero_human_comments: true,
        }
    }
}

impl AxiomGateConfig {
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.max_file_prod_loc == 0 {
            return Err(CoreError::Protocol(ProtocolError::ConfigValidation(
                "axiom_gate.max_file_prod_loc must be > 0".to_string(),
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
struct AxiomGateSectionEnvelope {
    #[serde(default)]
    axiom_gate: AxiomGateConfig,
}

pub fn parse_axiom_gate_toml(raw: &str) -> Result<AxiomGateConfig, CoreError> {
    let envelope: AxiomGateSectionEnvelope = toml::from_str(raw)?;
    envelope.axiom_gate.validate()?;
    Ok(envelope.axiom_gate)
}

pub fn load_axiom_gate_config(spec: &ChannelSpec) -> Result<AxiomGateConfig, CoreError> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    ensure_outside_repo(&spec.config_file, None)?;
    reject_symlink(&spec.config_file)?;
    if !spec.config_file.exists() {
        return Ok(AxiomGateConfig::default());
    }
    let raw = read_regular_config_bounded(&spec.config_file)?;
    parse_axiom_gate_toml(&raw)
}

#[derive(Debug, Clone, Default)]
pub struct ProfileResolveOptions {
    pub channel_override: Option<Channel>,
    pub profile_dir_override: Option<PathBuf>,
    pub repo_root_guard: Option<PathBuf>,
}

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

#[derive(Debug, Clone)]
pub struct LoadedProfile {
    pub spec: ChannelSpec,
    pub config: ProfileConfig,
    pub config_loaded_from_disk: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionAuditEntry {
    pub path: PathBuf,
    pub exists: bool,
    pub expected_mode: u32,
    pub actual_mode: Option<u32>,
    pub ok: bool,
}

fn invalid_data_err(msg: String) -> CoreError {
    CoreError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, msg))
}

fn reject_symlink(path: &Path) -> Result<(), CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(invalid_data_err(format!(
            "refusing symlink path '{}'",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
}

fn read_regular_config_bounded(path: &Path) -> Result<String, CoreError> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(invalid_data_err(format!(
            "profile config '{}' must be a regular file (symlinks and special files are rejected)",
            path.display()
        )));
    }
    let file = fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take((MAX_PROFILE_CONFIG_BYTES as u64) + 1)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_PROFILE_CONFIG_BYTES {
        return Err(invalid_data_err(format!(
            "profile config '{}' exceeds maximum allowed size of {} bytes",
            path.display(),
            MAX_PROFILE_CONFIG_BYTES
        )));
    }
    String::from_utf8(buf).map_err(|err| {
        invalid_data_err(format!(
            "profile config '{}' is not valid UTF-8: {err}",
            path.display()
        ))
    })
}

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

pub fn ensure_outside_repo(
    candidate: &Path,
    repo_root_guard: Option<&Path>,
) -> Result<(), CoreError> {
    ensure_path_outside_repo(candidate, repo_root_guard).map_err(|_| CoreError::ProfileInRepo {
        path: candidate.display().to_string(),
    })
}

pub fn init_profile(spec: &ChannelSpec, overwrite: bool) -> Result<ProfileInitReport, CoreError> {
    ensure_outside_repo(&spec.profile_dir, None)?;

    let secrets_dir = secrets_dir_for(spec);
    let evolution_dir = evolution_dir_for(spec);
    let memory_dir = memory_dir_for(spec);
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
        memory_dir,
        artifacts_dir,
    ];

    for dir in &dirs {
        reject_symlink(dir)?;
        fs::create_dir_all(dir)?;
        set_permissions_mode(dir, DIR_MODE_PRIVATE)?;
    }

    reject_symlink(&spec.config_file)?;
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
    reject_symlink(&vault_file)?;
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

pub fn load_profile(spec: &ChannelSpec) -> Result<LoadedProfile, CoreError> {
    load_profile_from_path(spec, &spec.config_file)
}

pub fn load_profile_from_path(
    spec: &ChannelSpec,
    config_path: &Path,
) -> Result<LoadedProfile, CoreError> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    ensure_outside_repo(config_path, None)?;
    reject_symlink(config_path)?;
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
    let raw = read_regular_config_bounded(config_path)?;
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

pub fn load_profile_or_default(spec: &ChannelSpec) -> Result<LoadedProfile, CoreError> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    reject_symlink(&spec.config_file)?;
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

pub fn default_config_for_channel(channel: Channel) -> ProfileConfig {
    let mut cfg = ProfileConfig::default();
    cfg.channel.mode = channel;
    cfg.daemon.bind_addr = channel.http_bind_addr().to_string();
    cfg
}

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
        if fs::symlink_metadata(sock).is_ok() {
            results.push(audit_single_path(sock.clone(), FILE_MODE_PRIVATE));
        }
    }

    results
}

pub fn backup_config(spec: &ChannelSpec, label: &str) -> Result<PathBuf, CoreError> {
    reject_symlink(&spec.config_file)?;
    if !spec.config_file.exists() {
        return Err(CoreError::RollbackUnavailable(format!(
            "cannot back up missing config '{}'",
            spec.config_file.display()
        )));
    }
    reject_symlink(&spec.backups_dir)?;
    fs::create_dir_all(&spec.backups_dir)?;
    set_permissions_mode(&spec.backups_dir, DIR_MODE_PRIVATE)?;
    let safe_label = sanitize_identifier(label, "backup");
    let ts = Utc::now().format("%Y%m%dT%H%M%S%.6fZ");
    let backup_path = spec
        .backups_dir
        .join(format!("config-{ts}-{safe_label}.toml"));
    let contents = read_regular_config_bounded(&spec.config_file)?;
    write_private_file(&backup_path, &contents)?;
    Ok(backup_path)
}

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
    reject_symlink(&backup_path)?;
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
    let raw = read_regular_config_bounded(backup_path)?;
    let parsed = ProfileConfig::parse_toml(&raw)?;
    if parsed.channel.mode != spec.channel {
        return Err(CoreError::Protocol(ProtocolError::CrossChannelViolation {
            channel: spec.channel.to_string(),
            path: backup_path.display().to_string(),
        }));
    }

    reject_symlink(&spec.config_file)?;
    write_private_file(&spec.config_file, &raw)?;
    Ok(backup_path.to_path_buf())
}

pub fn secrets_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("secrets")
}

pub fn vault_file_for(spec: &ChannelSpec) -> PathBuf {
    secrets_dir_for(spec).join("vault.toml")
}

pub fn evolution_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("evolution")
}

pub fn memory_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("memory")
}

pub fn artifacts_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("artifacts")
}

pub fn noema_dir_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("noema")
}

pub fn noema_root_identity_file_for(spec: &ChannelSpec) -> PathBuf {
    noema_dir_for(spec).join("root-identity.json")
}

pub fn trusted_dirs_file_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("trusted_dirs.json")
}

pub fn mcp_servers_file_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("mcp_servers.toml")
}

pub fn channel_env_snapshot() -> (Option<String>, Option<String>) {
    (
        std::env::var(ENV_ANIMUS_CHANNEL).ok(),
        std::env::var(ENV_ANIMUS_PROFILE_DIR).ok(),
    )
}

fn audit_single_path(path: PathBuf, expected_mode: u32) -> PermissionAuditEntry {
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return PermissionAuditEntry {
            path,
            exists: false,
            expected_mode,
            actual_mode: None,
            ok: false,
        };
    };
    if meta.file_type().is_symlink() {
        return PermissionAuditEntry {
            path,
            exists: true,
            expected_mode,
            actual_mode: None,
            ok: false,
        };
    }
    let (actual_mode, ok) = match read_permissions_mode(&path) {
        Ok(Some(actual)) => (Some(actual), actual == expected_mode),
        Ok(None) => (None, true),
        Err(_) => (None, false),
    };
    PermissionAuditEntry {
        path,
        exists: true,
        expected_mode,
        actual_mode,
        ok,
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
    fn axiom_gate_config_defaults_and_loads_backward_compatibly() {
        let def = AxiomGateConfig::default();
        assert!(def.ratchet_enabled);
        assert_eq!(
            def.max_net_prod_loc_delta,
            DEFAULT_AXIOM_MAX_NET_PROD_LOC_DELTA
        );
        assert_eq!(def.max_file_prod_loc, DEFAULT_AXIOM_MAX_FILE_PROD_LOC);
        assert!(def.ternary_sloc_enabled);
        assert!(def.zero_human_comments);
        assert!(def.validate().is_ok());

        let tmp = tempdir().unwrap();
        let dev_spec = Channel::Dev.spec(tmp.path());
        assert_eq!(load_axiom_gate_config(&dev_spec).unwrap(), def);

        init_profile(&dev_spec, false).unwrap();
        assert_eq!(load_axiom_gate_config(&dev_spec).unwrap(), def);

        let mut custom = fs::read_to_string(&dev_spec.config_file).unwrap();
        custom.push_str(
            "\n[axiom_gate]\nratchet_enabled = true\nmax_net_prod_loc_delta = 120\nmax_file_prod_loc = 600\nternary_sloc_enabled = true\nzero_human_comments = false\n",
        );
        write_private_file(&dev_spec.config_file, &custom).unwrap();
        let loaded = load_axiom_gate_config(&dev_spec).unwrap();
        assert_eq!(loaded.max_net_prod_loc_delta, 120);
        assert_eq!(loaded.max_file_prod_loc, 600);
        assert!(!loaded.zero_human_comments);

        let invalid = parse_axiom_gate_toml("[axiom_gate]\nmax_file_prod_loc = 0\n");
        assert!(invalid.is_err());
    }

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

    #[test]
    fn rejects_oversized_config_in_load_and_backup() {
        let tmp = tempdir().unwrap();
        let home = tmp.path();
        let dev_spec = Channel::Dev.spec(home);
        init_profile(&dev_spec, false).unwrap();

        let mut oversized = render_profile_toml(&default_config_for_channel(Channel::Dev)).unwrap();
        oversized.push('\n');
        oversized.push_str(&"#".repeat(MAX_PROFILE_CONFIG_BYTES + 1));
        write_private_file(&dev_spec.config_file, &oversized).unwrap();

        let load_err = load_profile(&dev_spec).expect_err("oversized config must fail to load");
        assert!(matches!(
            load_err,
            CoreError::Io(ref err) if err.kind() == std::io::ErrorKind::InvalidData
        ));

        let backup_err =
            backup_config(&dev_spec, "oversized").expect_err("oversized config must fail backup");
        assert!(matches!(
            backup_err,
            CoreError::Io(ref err) if err.kind() == std::io::ErrorKind::InvalidData
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_config_backup_and_flags_permission_audit() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let home = tmp.path();
        let dev_spec = Channel::Dev.spec(home);
        init_profile(&dev_spec, false).unwrap();

        let external_cfg = home.join("external-config.toml");
        write_private_file(
            &external_cfg,
            &render_profile_toml(&default_config_for_channel(Channel::Dev)).unwrap(),
        )
        .unwrap();

        let symlink_name = "config-20260101T000000.000000Z-linked.toml";
        symlink(&external_cfg, dev_spec.backups_dir.join(symlink_name)).unwrap();
        let rb_err = rollback_config_by_name(&dev_spec, symlink_name)
            .expect_err("symlinked backup must be rejected");
        assert!(matches!(
            rb_err,
            CoreError::Io(ref err) if err.kind() == std::io::ErrorKind::InvalidData
        ));

        fs::remove_file(&dev_spec.config_file).unwrap();
        symlink(&external_cfg, &dev_spec.config_file).unwrap();
        let load_err = load_profile(&dev_spec).expect_err("symlinked config must be rejected");
        assert!(matches!(
            load_err,
            CoreError::Io(ref err) if err.kind() == std::io::ErrorKind::InvalidData
        ));

        let audit = verify_profile_permissions(&dev_spec);
        let entry = audit
            .iter()
            .find(|e| e.path == dev_spec.config_file)
            .expect("config audit entry");
        assert!(entry.exists && entry.actual_mode.is_none() && !entry.ok);
    }
}
