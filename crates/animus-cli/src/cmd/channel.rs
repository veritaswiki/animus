#[cfg(unix)]
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

use animus_core::profile::channel_env_snapshot;
use animus_protocol::{normalize_lexical_path, ChannelSpec};
use anyhow::Result;
#[cfg(unix)]
use anyhow::{anyhow, bail, Context};
use serde::Serialize;

#[cfg(unix)]
static PROMOTE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[allow(dead_code)]
pub struct DualTrackComparison {
    pub active: ChannelSpec,
    pub opposite: ChannelSpec,
    pub disjoint_profile_dirs: bool,
    pub disjoint_ports: bool,
    pub disjoint_services: bool,
    pub isolated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[allow(dead_code)]
pub struct SymlinkSwapReport {
    pub link_path: PathBuf,
    pub previous_target: Option<PathBuf>,
    pub new_target: PathBuf,
}

pub fn run(spec: &ChannelSpec, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(spec)?);
        return Ok(());
    }
    let (env_ch, env_dir) = channel_env_snapshot();
    println!("Animus Channel Isolation Spec ({})", spec.channel);
    println!(
        "  ANIMUS_CHANNEL      : {}",
        env_ch.as_deref().unwrap_or("<unset -> stable>")
    );
    println!(
        "  ANIMUS_PROFILE_DIR  : {}",
        env_dir.as_deref().unwrap_or("<default>")
    );
    println!("  profile_dir         : {}", spec.profile_dir.display());
    println!("  config_file         : {}", spec.config_file.display());
    println!("  gemini_dir          : {}", spec.gemini_dir.display());
    println!("  app_data_dir        : {}", spec.app_data_dir);
    println!("  daemon_uds          : {}", spec.uds_socket_path.display());
    println!(
        "  mcp_uds             : {}",
        spec.mcp_uds_socket_path.display()
    );
    println!("  http_bind_addr      : {}", spec.http_bind_addr);
    println!("  macos_bundle_id     : {}", spec.macos_bundle_id);
    println!("  macos_app_name      : {}", spec.macos_app_name);
    println!("  systemd_service     : {}", spec.systemd_service);
    println!("  launchd_plist       : {}", spec.launchd_plist);
    println!("  daemon_binary_name  : {}", spec.daemon_binary_name);
    Ok(())
}

#[allow(dead_code)]
pub fn compare_dual_track(home_dir: &Path, active: &ChannelSpec) -> DualTrackComparison {
    let opposite = active.channel.opposite().spec(home_dir);
    let active_dir = normalize_lexical_path(&active.profile_dir);
    let opposite_dir = normalize_lexical_path(&opposite.profile_dir);
    let disjoint_profile_dirs = active_dir != opposite_dir
        && !active_dir.starts_with(&opposite_dir)
        && !opposite_dir.starts_with(&active_dir);
    let disjoint_ports =
        active.http_port != opposite.http_port && active.http_bind_addr != opposite.http_bind_addr;
    let disjoint_services = active.macos_bundle_id != opposite.macos_bundle_id
        && active.macos_app_name != opposite.macos_app_name
        && active.systemd_service != opposite.systemd_service
        && active.launchd_plist != opposite.launchd_plist
        && active.daemon_binary_name != opposite.daemon_binary_name
        && active.app_data_dir != opposite.app_data_dir
        && active.uds_socket_path != opposite.uds_socket_path
        && active.mcp_uds_socket_path != opposite.mcp_uds_socket_path;
    let isolated = disjoint_profile_dirs && disjoint_ports && disjoint_services;

    DualTrackComparison {
        active: active.clone(),
        opposite,
        disjoint_profile_dirs,
        disjoint_ports,
        disjoint_services,
        isolated,
    }
}

#[cfg(unix)]
#[allow(dead_code)]
pub fn atomic_symlink_promote(link_path: &Path, target: &Path) -> Result<SymlinkSwapReport> {
    let target_meta = fs::symlink_metadata(target)
        .with_context(|| format!("promotion target '{}' does not exist", target.display()))?;
    if target_meta.file_type().is_symlink() {
        bail!(
            "promotion target '{}' must not be a symlink",
            target.display()
        );
    }

    let previous_target = match fs::symlink_metadata(link_path) {
        Ok(meta) => {
            if !meta.file_type().is_symlink() {
                bail!(
                    "refusing to clobber non-symlink path '{}'",
                    link_path.display()
                );
            }
            fs::read_link(link_path).ok()
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(err)
                .with_context(|| format!("failed to inspect link path '{}'", link_path.display()));
        }
    };

    let parent = link_path.parent().ok_or_else(|| {
        anyhow!(
            "link path '{}' does not have a parent directory",
            link_path.display()
        )
    })?;
    let link_name = link_path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "link path '{}' must end with a valid UTF-8 filename",
                link_path.display()
            )
        })?;

    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create parent directory '{}' for symlink promotion",
                parent.display()
            )
        })?;
    }

    let pid = std::process::id();
    let seq = PROMOTE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_link = parent.join(format!(".{link_name}.promote.tmp.{pid}.{seq}"));
    if fs::symlink_metadata(&tmp_link).is_ok() {
        let _ = fs::remove_file(&tmp_link);
    }

    std::os::unix::fs::symlink(target, &tmp_link).with_context(|| {
        format!(
            "failed to create temporary symlink '{}' -> '{}'",
            tmp_link.display(),
            target.display()
        )
    })?;

    if let Err(err) = fs::rename(&tmp_link, link_path) {
        let _ = fs::remove_file(&tmp_link);
        return Err(err).with_context(|| {
            format!(
                "failed to atomically replace '{}' with '{}'",
                link_path.display(),
                tmp_link.display()
            )
        });
    }

    Ok(SymlinkSwapReport {
        link_path: link_path.to_path_buf(),
        previous_target,
        new_target: target.to_path_buf(),
    })
}

#[cfg(unix)]
#[allow(dead_code)]
pub fn atomic_symlink_rollback(
    link_path: &Path,
    previous_target: &Path,
) -> Result<SymlinkSwapReport> {
    let link_meta = fs::symlink_metadata(link_path).with_context(|| {
        format!(
            "rollback link path '{}' does not exist",
            link_path.display()
        )
    })?;
    if !link_meta.file_type().is_symlink() {
        bail!(
            "refusing rollback: '{}' is not a symlink",
            link_path.display()
        );
    }

    let target_meta = fs::symlink_metadata(previous_target).with_context(|| {
        format!(
            "rollback target '{}' does not exist",
            previous_target.display()
        )
    })?;
    if target_meta.file_type().is_symlink() {
        bail!(
            "rollback target '{}' must not be a symlink",
            previous_target.display()
        );
    }

    atomic_symlink_promote(link_path, previous_target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_protocol::Channel;

    #[test]
    fn dual_track_comparison_verifies_stable_and_dev_disjointness() {
        let tmp = tempfile::tempdir().expect("create tempdir");
        let stable_spec = Channel::Stable.spec(tmp.path());
        let dev_spec = Channel::Dev.spec(tmp.path());

        let stable_cmp = compare_dual_track(tmp.path(), &stable_spec);
        assert_eq!(stable_cmp.active.channel, Channel::Stable);
        assert_eq!(stable_cmp.opposite.channel, Channel::Dev);
        assert!(stable_cmp.disjoint_profile_dirs);
        assert!(stable_cmp.disjoint_ports);
        assert!(stable_cmp.disjoint_services);
        assert!(stable_cmp.isolated);
        assert_eq!(stable_cmp.active.http_port, 17420);
        assert_eq!(stable_cmp.opposite.http_port, 17421);

        let dev_cmp = compare_dual_track(tmp.path(), &dev_spec);
        assert_eq!(dev_cmp.active.channel, Channel::Dev);
        assert_eq!(dev_cmp.opposite.channel, Channel::Stable);
        assert!(dev_cmp.isolated);

        let colliding = ChannelSpec::from_profile_dir(Channel::Dev, tmp.path().join(".animus"));
        let colliding_cmp = compare_dual_track(tmp.path(), &colliding);
        assert!(!colliding_cmp.disjoint_profile_dirs);
        assert!(!colliding_cmp.isolated);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_symlink_promote_and_rollback_succeeds_and_fails_closed() {
        let tmp = tempfile::tempdir().expect("create tempdir");
        let bin_dir = tmp.path().join("bin");
        let v1 = tmp.path().join("animus-v1");
        let v2 = tmp.path().join("animus-v2");
        fs::write(&v1, b"v1").expect("write v1");
        fs::write(&v2, b"v2").expect("write v2");

        let link = bin_dir.join("animus");

        let first = atomic_symlink_promote(&link, &v1).expect("initial promote");
        assert_eq!(first.link_path, link);
        assert_eq!(first.previous_target, None);
        assert_eq!(first.new_target, v1);
        assert_eq!(fs::read_link(&link).expect("read link v1"), v1);

        let second = atomic_symlink_promote(&link, &v2).expect("promote v1 -> v2");
        assert_eq!(second.previous_target, Some(v1.clone()));
        assert_eq!(second.new_target, v2);
        assert_eq!(fs::read_link(&link).expect("read link v2"), v2);

        let rolled_back = atomic_symlink_rollback(&link, &v1).expect("rollback v2 -> v1");
        assert_eq!(rolled_back.previous_target, Some(v2.clone()));
        assert_eq!(rolled_back.new_target, v1);
        assert_eq!(fs::read_link(&link).expect("read link after rollback"), v1);

        let missing = tmp.path().join("does-not-exist");
        assert!(atomic_symlink_promote(&link, &missing).is_err());
        assert_eq!(
            fs::read_link(&link).expect("link unchanged after failed promote"),
            v1
        );

        let chained = bin_dir.join("animus-chained");
        assert!(atomic_symlink_promote(&chained, &link).is_err());

        let regular = bin_dir.join("regular-file");
        fs::write(&regular, b"do-not-clobber").expect("write regular file");
        assert!(atomic_symlink_promote(&regular, &v2).is_err());
        assert!(atomic_symlink_rollback(&regular, &v1).is_err());
        assert_eq!(
            fs::read(&regular).expect("read regular file"),
            b"do-not-clobber"
        );

        let missing_link = bin_dir.join("missing-link");
        assert!(atomic_symlink_rollback(&missing_link, &v1).is_err());
    }
}
