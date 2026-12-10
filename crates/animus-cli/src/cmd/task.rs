use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use animus_core::fs_util::{
    ensure_private_dir, read_permissions_mode, verify_private_file_mode, write_private_bytes,
};
use animus_core::profile::ensure_outside_repo;
use animus_protocol::ChannelSpec;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use clap::Subcommand;
use serde::{Deserialize, Serialize};

const MAX_LEDGER_BYTES: usize = 4 * 1024 * 1024;
const MAX_LEDGER_TASKS: usize = 512;
const MAX_ARTIFACTS_PER_TASK: usize = 32;
const MAX_ID_BYTES: usize = 128;

#[derive(Debug, Subcommand)]
pub enum TaskCommand {
    Claim {
        #[arg(long, help = "Unique task identifier")]
        task_id: String,
        #[arg(long, help = "Worker or agent owner identifier")]
        owner: String,
        #[arg(long, help = "Optional short task title")]
        title: Option<String>,
        #[arg(
            long,
            default_value_t = 900,
            help = "Lease duration in seconds before stall takeover is allowed"
        )]
        lease_secs: u64,
        #[arg(long, help = "Optional idempotency key for safe retries")]
        idempotency_key: Option<String>,
    },
    Report {
        #[arg(long, help = "Unique task identifier")]
        task_id: String,
        #[arg(long, help = "Worker or agent owner identifier")]
        owner: String,
        #[arg(
            long,
            help = "Target task state: in_progress, blocked, completed, or failed"
        )]
        status: String,
        #[arg(long, help = "Optional progress or outcome note")]
        note: Option<String>,
        #[arg(long = "artifact", help = "Optional output artifact reference")]
        artifacts: Vec<String>,
        #[arg(long, help = "Optional idempotency key for safe retries")]
        idempotency_key: Option<String>,
    },
    Status {
        #[arg(long, help = "Unique task identifier")]
        task_id: String,
    },
    List {
        #[arg(long, help = "Optional status filter")]
        status: Option<String>,
        #[arg(long, help = "Optional owner filter")]
        owner: Option<String>,
        #[arg(long, default_value_t = false, help = "Show only stalled active tasks")]
        stalled_only: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Claimed,
    InProgress,
    Blocked,
    Completed,
    Failed,
}

impl TaskState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claimed => "claimed",
            Self::InProgress => "in_progress",
            Self::Blocked => "blocked",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Claimed | Self::InProgress | Self::Blocked)
    }
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }
    fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claimed" => Ok(Self::Claimed),
            "in_progress" | "in-progress" => Ok(Self::InProgress),
            "blocked" => Ok(Self::Blocked),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            other => bail!("invalid task status '{other}'"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerHealth {
    pub exists: bool,
    pub total_tasks: usize,
    pub active_tasks: usize,
    pub stalled_tasks: usize,
    pub file_mode: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TaskRecord {
    task_id: String,
    owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    status: TaskState,
    lease_secs: u64,
    attempt_count: u32,
    stall_count: u32,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    last_heartbeat_at: DateTime<Utc>,
    lease_expires_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    artifacts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_claim_idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_report_idempotency_key: Option<String>,
}

impl TaskRecord {
    fn is_stalled(&self, now: DateTime<Utc>) -> bool {
        self.status.is_active() && now >= self.lease_expires_at
    }
    fn to_view(&self, now: DateTime<Utc>) -> TaskView {
        let lease_remaining_secs = if self.status.is_active() {
            (self.lease_expires_at - now).num_seconds()
        } else {
            0
        };
        TaskView {
            task: self.clone(),
            is_stalled: self.is_stalled(now),
            lease_remaining_secs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TaskLedger {
    schema_version: String,
    tasks: BTreeMap<String, TaskRecord>,
}

impl Default for TaskLedger {
    fn default() -> Self {
        Self {
            schema_version: "1".to_string(),
            tasks: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct TaskView {
    #[serde(flatten)]
    task: TaskRecord,
    is_stalled: bool,
    lease_remaining_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ClaimResult {
    deduplicated: bool,
    stalled_takeover: bool,
    task: TaskView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ReportResult {
    deduplicated: bool,
    task: TaskView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct TaskListSummary {
    total: usize,
    active: usize,
    stalled: usize,
    completed: usize,
    failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ListResult {
    summary: TaskListSummary,
    tasks: Vec<TaskView>,
}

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

pub fn run(spec: &ChannelSpec, action: TaskCommand, json: bool) -> Result<()> {
    let now = Utc::now();
    match action {
        TaskCommand::Claim {
            task_id,
            owner,
            title,
            lease_secs,
            idempotency_key,
        } => {
            let r = claim_task_at(
                spec,
                &task_id,
                &owner,
                title.as_deref(),
                lease_secs,
                idempotency_key.as_deref(),
                now,
            )?;
            print_out(json, &r, || {
                let t = &r.task.task;
                format!(
                    "task={} status={} owner={} attempt={} deduplicated={} stalled_takeover={}",
                    t.task_id,
                    t.status.as_str(),
                    t.owner,
                    t.attempt_count,
                    r.deduplicated,
                    r.stalled_takeover
                )
            })
        }
        TaskCommand::Report {
            task_id,
            owner,
            status,
            note,
            artifacts,
            idempotency_key,
        } => {
            let r = report_task_at(
                spec,
                &task_id,
                &owner,
                &status,
                note.as_deref(),
                &artifacts,
                idempotency_key.as_deref(),
                now,
            )?;
            print_out(json, &r, || {
                let t = &r.task.task;
                format!(
                    "task={} status={} owner={} deduplicated={} artifacts={}",
                    t.task_id,
                    t.status.as_str(),
                    t.owner,
                    r.deduplicated,
                    t.artifacts.len()
                )
            })
        }
        TaskCommand::Status { task_id } => {
            let v = status_task_at(spec, &task_id, now)?;
            print_out(json, &v, || {
                format!(
                    "task={} status={} owner={} attempt={} stalled={} lease_remaining_secs={}",
                    v.task.task_id,
                    v.task.status.as_str(),
                    v.task.owner,
                    v.task.attempt_count,
                    v.is_stalled,
                    v.lease_remaining_secs
                )
            })
        }
        TaskCommand::List {
            status,
            owner,
            stalled_only,
        } => {
            let r = list_tasks_at(spec, status.as_deref(), owner.as_deref(), stalled_only, now)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                let s = &r.summary;
                println!(
                    "tasks: total={} active={} stalled={} completed={} failed={}",
                    s.total, s.active, s.stalled, s.completed, s.failed
                );
                for i in &r.tasks {
                    println!(
                        "  {} [{}] owner={} stalled={} remaining={}s",
                        i.task.task_id,
                        i.task.status.as_str(),
                        i.task.owner,
                        i.is_stalled,
                        i.lease_remaining_secs
                    );
                }
            }
            Ok(())
        }
    }
}

fn print_out<T: Serialize>(json: bool, value: &T, human: impl FnOnce() -> String) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        println!("{}", human());
    }
    Ok(())
}

fn validate_id(label: &str, raw: &str) -> Result<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > MAX_ID_BYTES {
        bail!("{label} must be 1..={MAX_ID_BYTES} bytes");
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        bail!("{label} '{s}' contains invalid characters");
    }
    Ok(s.to_string())
}

fn norm_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn reject_symlink(path: &Path, expect_dir: bool) -> Result<()> {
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

fn read_ledger_bounded(path: &Path) -> Result<TaskLedger> {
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

fn load_ledger(spec: &ChannelSpec) -> Result<TaskLedger> {
    ensure_outside_repo(&spec.profile_dir, None)?;
    let path = ledger_path_for(spec);
    reject_symlink(&spec.profile_dir.join("tasks"), true)?;
    reject_symlink(&path, false)?;
    if !path.exists() {
        return Ok(TaskLedger::default());
    }
    read_ledger_bounded(&path)
}

fn save_ledger(spec: &ChannelSpec, ledger: &TaskLedger) -> Result<()> {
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

fn claim_task_at(
    spec: &ChannelSpec,
    task_id_raw: &str,
    owner_raw: &str,
    title_raw: Option<&str>,
    lease_secs_raw: u64,
    key_raw: Option<&str>,
    now: DateTime<Utc>,
) -> Result<ClaimResult> {
    let task_id = validate_id("task_id", task_id_raw)?;
    let owner = validate_id("owner", owner_raw)?;
    let title = norm_opt(title_raw);
    let key = norm_opt(key_raw);
    let lease_secs = lease_secs_raw.clamp(1, 86_400);
    let lease_delta = Duration::seconds(lease_secs as i64);
    let mut ledger = load_ledger(spec)?;

    if let Some(ex) = ledger.tasks.get_mut(&task_id) {
        if ex.status.is_active() {
            if ex.owner == owner {
                ex.updated_at = now;
                ex.last_heartbeat_at = now;
                ex.lease_secs = lease_secs;
                ex.lease_expires_at = now + lease_delta;
                if ex.title.is_none() && title.is_some() {
                    ex.title = title;
                }
                if key.is_some() {
                    ex.last_claim_idempotency_key = key;
                }
                let view = ex.to_view(now);
                save_ledger(spec, &ledger)?;
                return Ok(ClaimResult {
                    deduplicated: true,
                    stalled_takeover: false,
                    task: view,
                });
            }
            if now < ex.lease_expires_at {
                bail!(
                    "task '{}' is actively owned by '{}' until {}",
                    task_id,
                    ex.owner,
                    ex.lease_expires_at.to_rfc3339()
                );
            }
            ex.previous_owner = Some(ex.owner.clone());
            ex.owner = owner;
            if title.is_some() {
                ex.title = title;
            }
            ex.status = TaskState::Claimed;
            ex.lease_secs = lease_secs;
            ex.attempt_count = ex.attempt_count.saturating_add(1);
            ex.stall_count = ex.stall_count.saturating_add(1);
            ex.updated_at = now;
            ex.last_heartbeat_at = now;
            ex.lease_expires_at = now + lease_delta;
            ex.last_claim_idempotency_key = key;
            let view = ex.to_view(now);
            save_ledger(spec, &ledger)?;
            return Ok(ClaimResult {
                deduplicated: false,
                stalled_takeover: true,
                task: view,
            });
        }
        if ex.owner == owner && key.is_some() && ex.last_claim_idempotency_key == key {
            return Ok(ClaimResult {
                deduplicated: true,
                stalled_takeover: false,
                task: ex.to_view(now),
            });
        }
        bail!(
            "task '{}' is already in terminal state '{}'",
            task_id,
            ex.status.as_str()
        );
    }

    if ledger.tasks.len() >= MAX_LEDGER_TASKS {
        let victim = ledger
            .tasks
            .values()
            .filter(|t| t.status.is_terminal())
            .min_by(|a, b| {
                a.updated_at
                    .cmp(&b.updated_at)
                    .then_with(|| a.task_id.cmp(&b.task_id))
            })
            .map(|t| t.task_id.clone());
        if victim.and_then(|id| ledger.tasks.remove(&id)).is_none() {
            bail!("task ledger is at capacity ({MAX_LEDGER_TASKS} active tasks)");
        }
    }

    let rec = TaskRecord {
        task_id: task_id.clone(),
        owner,
        previous_owner: None,
        title,
        status: TaskState::Claimed,
        lease_secs,
        attempt_count: 1,
        stall_count: 0,
        created_at: now,
        updated_at: now,
        last_heartbeat_at: now,
        lease_expires_at: now + lease_delta,
        last_note: None,
        artifacts: Vec::new(),
        last_claim_idempotency_key: key,
        last_report_idempotency_key: None,
    };
    let view = rec.to_view(now);
    ledger.tasks.insert(task_id, rec);
    save_ledger(spec, &ledger)?;
    Ok(ClaimResult {
        deduplicated: false,
        stalled_takeover: false,
        task: view,
    })
}

#[allow(clippy::too_many_arguments)]
fn report_task_at(
    spec: &ChannelSpec,
    task_id_raw: &str,
    owner_raw: &str,
    status_raw: &str,
    note_raw: Option<&str>,
    artifacts_raw: &[String],
    key_raw: Option<&str>,
    now: DateTime<Utc>,
) -> Result<ReportResult> {
    let task_id = validate_id("task_id", task_id_raw)?;
    let owner = validate_id("owner", owner_raw)?;
    let target = TaskState::parse(status_raw)?;
    if target == TaskState::Claimed {
        bail!("report status must be in_progress, blocked, completed, or failed");
    }
    let note = norm_opt(note_raw);
    let key = norm_opt(key_raw);
    let mut ledger = load_ledger(spec)?;
    let Some(ex) = ledger.tasks.get_mut(&task_id) else {
        bail!("task '{task_id}' not found");
    };
    if ex.owner != owner {
        bail!(
            "task '{}' is owned by '{}', not '{}'",
            task_id,
            ex.owner,
            owner
        );
    }
    if ex.status.is_terminal() {
        if key.is_some() && ex.last_report_idempotency_key == key {
            return Ok(ReportResult {
                deduplicated: true,
                task: ex.to_view(now),
            });
        }
        bail!(
            "task '{}' is already in terminal state '{}'",
            task_id,
            ex.status.as_str()
        );
    }

    let arts: Vec<String> = artifacts_raw
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let key_ok = key.as_deref().map_or(true, |k| {
        ex.last_report_idempotency_key.as_deref() == Some(k)
    });
    if ex.status == target
        && ex.last_note == note
        && key_ok
        && arts.iter().all(|a| ex.artifacts.contains(a))
    {
        return Ok(ReportResult {
            deduplicated: true,
            task: ex.to_view(now),
        });
    }

    ex.status = target;
    ex.updated_at = now;
    ex.last_heartbeat_at = now;
    if target.is_active() {
        ex.lease_expires_at = now + Duration::seconds(ex.lease_secs as i64);
    }
    ex.last_note = note;
    if key.is_some() {
        ex.last_report_idempotency_key = key;
    }
    for art in arts {
        if ex.artifacts.len() >= MAX_ARTIFACTS_PER_TASK {
            break;
        }
        if !ex.artifacts.contains(&art) {
            ex.artifacts.push(art);
        }
    }
    let view = ex.to_view(now);
    save_ledger(spec, &ledger)?;
    Ok(ReportResult {
        deduplicated: false,
        task: view,
    })
}

fn status_task_at(spec: &ChannelSpec, task_id_raw: &str, now: DateTime<Utc>) -> Result<TaskView> {
    let task_id = validate_id("task_id", task_id_raw)?;
    let ledger = load_ledger(spec)?;
    let Some(rec) = ledger.tasks.get(&task_id) else {
        bail!("task '{task_id}' not found");
    };
    Ok(rec.to_view(now))
}

fn list_tasks_at(
    spec: &ChannelSpec,
    status_raw: Option<&str>,
    owner_raw: Option<&str>,
    stalled_only: bool,
    now: DateTime<Utc>,
) -> Result<ListResult> {
    let status_f = status_raw.map(TaskState::parse).transpose()?;
    let owner_f = norm_opt(owner_raw);
    let ledger = load_ledger(spec)?;
    let mut summary = TaskListSummary {
        total: 0,
        active: 0,
        stalled: 0,
        completed: 0,
        failed: 0,
    };
    let mut tasks = Vec::new();
    for rec in ledger.tasks.values() {
        let view = rec.to_view(now);
        if status_f.is_some_and(|st| rec.status != st)
            || owner_f.as_deref().is_some_and(|ow| rec.owner != ow)
            || (stalled_only && !view.is_stalled)
        {
            continue;
        }
        summary.total += 1;
        if rec.status.is_active() {
            summary.active += 1;
        }
        if view.is_stalled {
            summary.stalled += 1;
        }
        match rec.status {
            TaskState::Completed => summary.completed += 1,
            TaskState::Failed => summary.failed += 1,
            _ => {}
        }
        tasks.push(view);
    }
    Ok(ListResult { summary, tasks })
}

#[cfg(test)]
mod tests {
    use animus_protocol::Channel;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn claim_dedup_conflict_and_stall_takeover() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let t0 = Utc::now();
        let a = claim_task_at(&spec, "t-1", "w-a", Some("Build"), 60, Some("k1"), t0).unwrap();
        assert!(!a.deduplicated && !a.stalled_takeover && a.task.task.attempt_count == 1);
        let b = claim_task_at(
            &spec,
            "t-1",
            "w-a",
            None,
            60,
            Some("k1"),
            t0 + Duration::seconds(10),
        )
        .unwrap();
        assert!(b.deduplicated && !b.stalled_takeover && b.task.task.attempt_count == 1);
        assert!(claim_task_at(
            &spec,
            "t-1",
            "w-b",
            None,
            60,
            None,
            t0 + Duration::seconds(20)
        )
        .is_err());
        let c = claim_task_at(
            &spec,
            "t-1",
            "w-b",
            None,
            120,
            None,
            t0 + Duration::seconds(75),
        )
        .unwrap();
        assert!(!c.deduplicated && c.stalled_takeover && c.task.task.owner == "w-b");
        assert_eq!(c.task.task.previous_owner.as_deref(), Some("w-a"));
        assert_eq!((c.task.task.attempt_count, c.task.task.stall_count), (2, 1));
    }

    #[test]
    fn report_idempotency_artifacts_cap_and_terminal_guard() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let t0 = Utc::now();
        claim_task_at(&spec, "t-2", "w-a", None, 300, Some("c1"), t0).unwrap();
        let arts: Vec<String> = (0..40).map(|i| format!("art-{i}")).collect();
        let p = report_task_at(
            &spec,
            "t-2",
            "w-a",
            "in_progress",
            Some("mid"),
            &arts,
            Some("r1"),
            t0 + Duration::seconds(5),
        )
        .unwrap();
        assert!(!p.deduplicated && p.task.task.artifacts.len() == MAX_ARTIFACTS_PER_TASK);
        assert!(
            report_task_at(
                &spec,
                "t-2",
                "w-a",
                "in_progress",
                Some("mid"),
                &[],
                Some("r1"),
                t0 + Duration::seconds(6)
            )
            .unwrap()
            .deduplicated
        );
        let d = report_task_at(
            &spec,
            "t-2",
            "w-a",
            "completed",
            Some("ok"),
            &[],
            Some("r2"),
            t0 + Duration::seconds(10),
        )
        .unwrap();
        assert!(!d.deduplicated && d.task.task.status == TaskState::Completed);
        assert!(
            report_task_at(
                &spec,
                "t-2",
                "w-a",
                "completed",
                Some("ok"),
                &[],
                Some("r2"),
                t0 + Duration::seconds(11)
            )
            .unwrap()
            .deduplicated
        );
        assert!(claim_task_at(
            &spec,
            "t-2",
            "w-a",
            None,
            300,
            Some("c-new"),
            t0 + Duration::seconds(12)
        )
        .is_err());
        assert!(
            claim_task_at(
                &spec,
                "t-2",
                "w-a",
                None,
                300,
                Some("c1"),
                t0 + Duration::seconds(12)
            )
            .unwrap()
            .deduplicated
        );
    }

    #[test]
    fn list_filters_and_ledger_health_inspect() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let t0 = Utc::now();
        assert!(!inspect_ledger_health(&spec).unwrap().exists);
        claim_task_at(&spec, "b-task", "o1", None, 10, None, t0).unwrap();
        claim_task_at(&spec, "a-task", "o2", None, 600, None, t0).unwrap();
        let list = list_tasks_at(&spec, None, None, false, t0 + Duration::seconds(20)).unwrap();
        assert_eq!(
            (
                list.summary.total,
                list.summary.active,
                list.summary.stalled
            ),
            (2, 2, 1)
        );
        assert_eq!(list.tasks[0].task.task_id, "a-task");
        assert_eq!(
            list_tasks_at(&spec, None, None, true, t0 + Duration::seconds(20))
                .unwrap()
                .tasks
                .len(),
            1
        );
        let h = inspect_ledger_health(&spec).unwrap();
        assert!(h.exists && h.total_tasks == 2);
        #[cfg(unix)]
        assert_eq!(h.file_mode, Some(0o600));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_ledger() {
        use std::os::unix::fs::symlink;
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        ensure_private_dir(&spec.profile_dir.join("tasks")).unwrap();
        let target = tmp.path().join("outside.json");
        write_private_bytes(&target, b"{}").unwrap();
        symlink(&target, ledger_path_for(&spec)).unwrap();
        assert!(inspect_ledger_health(&spec).is_err());
    }
}
