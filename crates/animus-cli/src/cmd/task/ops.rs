use animus_protocol::ChannelSpec;
use anyhow::{bail, Result};
use chrono::{DateTime, Duration, Utc};

use super::ledger::{load_ledger, save_ledger};
use super::types::{
    norm_opt, validate_id, ClaimResult, ListResult, ReportResult, TaskListSummary, TaskRecord,
    TaskState, TaskView, MAX_ARTIFACTS_PER_TASK, MAX_LEDGER_TASKS,
};

pub(super) fn claim_task_at(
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
pub(super) fn report_task_at(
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

pub(super) fn status_task_at(
    spec: &ChannelSpec,
    task_id_raw: &str,
    now: DateTime<Utc>,
) -> Result<TaskView> {
    let task_id = validate_id("task_id", task_id_raw)?;
    let ledger = load_ledger(spec)?;
    let Some(rec) = ledger.tasks.get(&task_id) else {
        bail!("task '{task_id}' not found");
    };
    Ok(rec.to_view(now))
}

pub(super) fn list_tasks_at(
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
