mod ledger;
mod ops;
#[cfg(test)]
mod task_test;
mod types;

use animus_protocol::ChannelSpec;
use anyhow::Result;
use chrono::Utc;
use serde::Serialize;

#[allow(unused_imports)]
pub use ledger::{inspect_ledger_health, ledger_path_for};
#[allow(unused_imports)]
pub use types::{LedgerHealth, TaskCommand, TaskState};

use ops::{claim_task_at, list_tasks_at, report_task_at, status_task_at};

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
