#[cfg(test)]
mod tests {
    use animus_core::fs_util::{ensure_private_dir, write_private_bytes};
    use animus_protocol::Channel;
    use chrono::{DateTime, Duration, Utc};
    use tempfile::tempdir;

    use super::super::ledger::{
        inspect_ledger_health, ledger_path_for, read_ledger_bounded, save_ledger,
    };
    use super::super::ops::{claim_task_at, list_tasks_at, report_task_at, status_task_at};
    use super::super::types::{
        validate_id, TaskLedger, TaskRecord, TaskState, MAX_ARTIFACTS_PER_TASK, MAX_ID_BYTES,
        MAX_LEDGER_BYTES, MAX_LEDGER_TASKS,
    };

    fn make_record(
        task_id: &str,
        owner: &str,
        status: TaskState,
        updated_at: DateTime<Utc>,
    ) -> TaskRecord {
        TaskRecord {
            task_id: task_id.to_string(),
            owner: owner.to_string(),
            previous_owner: None,
            title: None,
            status,
            lease_secs: 600,
            attempt_count: 1,
            stall_count: 0,
            created_at: updated_at,
            updated_at,
            last_heartbeat_at: updated_at,
            lease_expires_at: updated_at + Duration::seconds(600),
            last_note: None,
            artifacts: Vec::new(),
            last_claim_idempotency_key: None,
            last_report_idempotency_key: None,
        }
    }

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
            t0 + Duration::seconds(69)
        )
        .is_err());
        let c = claim_task_at(
            &spec,
            "t-1",
            "w-b",
            None,
            120,
            None,
            t0 + Duration::seconds(70),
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
        assert_eq!(
            list_tasks_at(&spec, Some("claimed"), Some("o2"), false, t0)
                .unwrap()
                .tasks
                .len(),
            1
        );
        assert!(list_tasks_at(&spec, Some("bogus"), None, false, t0).is_err());
        let h = inspect_ledger_health(&spec).unwrap();
        assert!(h.exists && h.total_tasks == 2);
        #[cfg(unix)]
        assert_eq!(h.file_mode, Some(0o600));
    }

    #[test]
    fn validate_id_and_lease_clamping_boundaries() {
        let max_valid = "a".repeat(MAX_ID_BYTES);
        let too_long = "a".repeat(MAX_ID_BYTES + 1);
        assert_eq!(
            validate_id("task_id", "  job-1_a.b:c  ").unwrap(),
            "job-1_a.b:c"
        );
        assert_eq!(validate_id("task_id", &max_valid).unwrap(), max_valid);
        for bad in ["", "   ", &too_long, "a/b", "a b", "a\0b", "a\\b", "a;b"] {
            assert!(validate_id("task_id", bad).is_err(), "accepted {bad:?}");
        }

        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let t0 = Utc::now();
        let min_lease = claim_task_at(&spec, "t-min", "w1", None, 0, None, t0).unwrap();
        assert_eq!(min_lease.task.task.lease_secs, 1);
        let max_lease = claim_task_at(&spec, "t-max", "w1", None, u64::MAX, None, t0).unwrap();
        assert_eq!(max_lease.task.task.lease_secs, 86_400);
    }

    #[test]
    fn report_and_status_reject_invalid_transitions_and_owners() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let t0 = Utc::now();
        assert!(status_task_at(&spec, "missing", t0).is_err());
        assert!(
            report_task_at(&spec, "missing", "w1", "in_progress", None, &[], None, t0).is_err()
        );

        claim_task_at(&spec, "t-guard", "w1", None, 60, None, t0).unwrap();
        assert!(report_task_at(&spec, "t-guard", "w1", "claimed", None, &[], None, t0).is_err());
        assert!(
            report_task_at(&spec, "t-guard", "w2", "in_progress", None, &[], None, t0).is_err()
        );
        report_task_at(
            &spec,
            "t-guard",
            "w1",
            "failed",
            Some("err"),
            &[],
            Some("rk"),
            t0,
        )
        .unwrap();
        assert!(report_task_at(&spec, "t-guard", "w1", "completed", None, &[], None, t0).is_err());
        assert!(
            status_task_at(&spec, "t-guard", t0)
                .unwrap()
                .lease_remaining_secs
                == 0
        );
    }

    #[test]
    fn capacity_eviction_and_oversized_or_malformed_ledger_guards() {
        let tmp = tempdir().unwrap();
        let spec = Channel::Dev.spec(tmp.path());
        let t0 = Utc::now();

        let mut ledger = TaskLedger::default();
        for i in 0..MAX_LEDGER_TASKS {
            let id = format!("active-{i:04}");
            ledger
                .tasks
                .insert(id.clone(), make_record(&id, "w", TaskState::InProgress, t0));
        }
        save_ledger(&spec, &ledger).unwrap();
        assert!(claim_task_at(&spec, "overflow-active", "w", None, 60, None, t0).is_err());

        ledger.tasks.insert(
            "active-0001".to_string(),
            make_record(
                "active-0001",
                "w",
                TaskState::Completed,
                t0 - Duration::seconds(10),
            ),
        );
        ledger.tasks.insert(
            "active-0000".to_string(),
            make_record(
                "active-0000",
                "w",
                TaskState::Failed,
                t0 - Duration::seconds(10),
            ),
        );
        save_ledger(&spec, &ledger).unwrap();
        claim_task_at(&spec, "new-task", "w", None, 60, None, t0).unwrap();
        let after = read_ledger_bounded(&ledger_path_for(&spec)).unwrap();
        assert_eq!(after.tasks.len(), MAX_LEDGER_TASKS);
        assert!(!after.tasks.contains_key("active-0000"));
        assert!(after.tasks.contains_key("active-0001"));
        assert!(after.tasks.contains_key("new-task"));

        let path = ledger_path_for(&spec);
        write_private_bytes(&path, b"{not-json").unwrap();
        assert!(read_ledger_bounded(&path).is_err());

        let oversized = vec![b' '; MAX_LEDGER_BYTES + 1];
        write_private_bytes(&path, &oversized).unwrap();
        assert!(read_ledger_bounded(&path).is_err());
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
