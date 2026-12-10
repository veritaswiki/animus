use std::collections::BTreeMap;

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use clap::Subcommand;
use serde::{Deserialize, Serialize};

pub(super) const MAX_LEDGER_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_LEDGER_TASKS: usize = 512;
pub(super) const MAX_ARTIFACTS_PER_TASK: usize = 32;
pub(super) const MAX_ID_BYTES: usize = 128;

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

    pub(super) fn parse(raw: &str) -> Result<Self> {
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
pub(super) struct TaskRecord {
    pub(super) task_id: String,
    pub(super) owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) previous_owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) title: Option<String>,
    pub(super) status: TaskState,
    pub(super) lease_secs: u64,
    pub(super) attempt_count: u32,
    pub(super) stall_count: u32,
    pub(super) created_at: DateTime<Utc>,
    pub(super) updated_at: DateTime<Utc>,
    pub(super) last_heartbeat_at: DateTime<Utc>,
    pub(super) lease_expires_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) artifacts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_claim_idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_report_idempotency_key: Option<String>,
}

impl TaskRecord {
    pub(super) fn is_stalled(&self, now: DateTime<Utc>) -> bool {
        self.status.is_active() && now >= self.lease_expires_at
    }

    pub(super) fn to_view(&self, now: DateTime<Utc>) -> TaskView {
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
pub(super) struct TaskLedger {
    pub(super) schema_version: String,
    pub(super) tasks: BTreeMap<String, TaskRecord>,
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
pub(super) struct TaskView {
    #[serde(flatten)]
    pub(super) task: TaskRecord,
    pub(super) is_stalled: bool,
    pub(super) lease_remaining_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ClaimResult {
    pub(super) deduplicated: bool,
    pub(super) stalled_takeover: bool,
    pub(super) task: TaskView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ReportResult {
    pub(super) deduplicated: bool,
    pub(super) task: TaskView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskListSummary {
    pub(super) total: usize,
    pub(super) active: usize,
    pub(super) stalled: usize,
    pub(super) completed: usize,
    pub(super) failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ListResult {
    pub(super) summary: TaskListSummary,
    pub(super) tasks: Vec<TaskView>,
}

pub(super) fn validate_id(label: &str, raw: &str) -> Result<String> {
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

pub(super) fn norm_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}
