use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use animus_core::fs_util::{
    ensure_private_dir, read_permissions_mode, verify_private_file_mode, write_private_bytes,
};
use animus_core::profile::ensure_outside_repo;
use animus_protocol::ChannelSpec;
use anyhow::{bail, Context, Result};
use chrono::Utc;

use super::types::{LedgerHealth, TaskLedger, MAX_LEDGER_BYTES};

pub fn ledger_path_for(spec: &ChannelSpec) -> PathBuf {
    spec.profile_dir.join("tasks").join("ledger.json")
}

pub fn inspect_ledger_health(spec: &ChannelSpec) -> Result<LedgerHealth> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    let path = ledger_path_for(spec);
    reject_symlink(&spec.profile_dir.join("tasks"), true)?;
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LedgerHealth {
                exists: false,
                total_tasks: 0,
                active_tasks: 0,
                stalled_tasks: 0,
                file_mode: None,
            });
        }
        Err(e) => return Err(e).with_context(|| format!("inspect '{}'", path.display())),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        bail!(
            "task ledger '{}' must be a regular file (symlinks rejected)",
            path.display()
        );
    }
    verify_private_file_mode(&path)?;
    let file_mode = read_permissions_mode(&path)?;
    let ledger = read_ledger_bounded(&path)?;
    let now = Utc::now();
    let active_tasks = ledger
        .tasks
        .values()
        .filter(|t| t.status.is_active())
        .count();
    let stalled_tasks = ledger.tasks.values().filter(|t| t.is_stalled(now)).count();
    Ok(LedgerHealth {
        exists: true,
        total_tasks: ledger.tasks.len(),
        active_tasks,
        stalled_tasks,
        file_mode,
    })
}

pub(super) fn reject_symlink(path: &Path, expect_dir: bool) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            let ok = if expect_dir {
                m.file_type().is_dir()
            } else {
                m.file_type().is_file()
            };
            if m.file_type().is_symlink() || !ok {
                bail!(
                    "refusing symlink or invalid file type at '{}'",
                    path.display()
                );
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("inspect '{}'", path.display())),
    }
}

pub(super) fn read_ledger_bounded(path: &Path) -> Result<TaskLedger> {
    let file = fs::File::open(path).with_context(|| format!("open '{}'", path.display()))?;
    let mut buf = Vec::new();
    file.take((MAX_LEDGER_BYTES as u64).saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_LEDGER_BYTES {
        bail!(
            "task ledger '{}' exceeds {MAX_LEDGER_BYTES} bytes",
            path.display()
        );
    }
    serde_json::from_slice(&buf).with_context(|| format!("parse '{}'", path.display()))
}

pub(super) fn load_ledger(spec: &ChannelSpec) -> Result<TaskLedger> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    let path = ledger_path_for(spec);
    reject_symlink(&spec.profile_dir.join("tasks"), true)?;
    reject_symlink(&path, false)?;
    if !path.exists() {
        return Ok(TaskLedger::default());
    }
    read_ledger_bounded(&path)
}

pub(super) fn save_ledger(spec: &ChannelSpec, ledger: &TaskLedger) -> Result<()> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    let dir = spec.profile_dir.join("tasks");
    let path = ledger_path_for(spec);
    reject_symlink(&dir, true)?;
    reject_symlink(&path, false)?;
    ensure_private_dir(&dir)?;
    let bytes = serde_json::to_vec_pretty(ledger)?;
    if bytes.len() > MAX_LEDGER_BYTES {
        bail!("serialized task ledger exceeds {MAX_LEDGER_BYTES} bytes");
    }
    write_private_bytes(&path, &bytes)?;
    Ok(())
}
