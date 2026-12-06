#[cfg(test)]
mod tests {
    use animus_protocol::{
        ApprovalLane, AttributionVerdict, CardBlock, CardSchema, Channel, DaemonStreamEvent,
        DagNodeKind, DagNodeState, EvolutionProposal, GenUiMode, GeneComponent, LocusRole,
        ANIMUS_VERSION,
    };
    use chrono::{Duration, Utc};

    use crate::client::SseEventEnvelope;
    use crate::demo_snapshot::DemoSnapshot;
    use crate::state::*;

    #[test]
    fn cold_start_begins_connecting_with_zero_fake_data() {
        let st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        assert_eq!(
            st.connection,
            ConnectionState::Connecting {
                channel: Channel::Dev,
                endpoint_label: "http://127.0.0.1:17421".to_string(),
                attempt: 1,
            }
        );
        assert!(!st.has_live_snapshot);
        assert!(st.snapshot.field_topology.loci.is_empty());
        assert!(st.snapshot.field_topology.mitosis_runs.is_empty());
        assert!(st.snapshot.sessions.is_empty());
        assert!(st.snapshot.approvals.is_empty());
        assert!(st.snapshot.cards.is_empty());
        assert!(st.snapshot.audit_rows.is_empty());
        assert!(st.snapshot.device_key_id.is_empty());
        assert!(st.selected_session_id.is_none());
        assert!(st.selected_approval_id.is_none());
        assert!(st.selected_run_id.is_none());
    }

    #[test]
    fn live_snapshot_and_sse_stream_events_transition_to_connected_and_update_state() {
        let mut st = WorkbenchState::new(Channel::Stable, "http://127.0.0.1:17420");
        let mut live = WorkspaceSnapshot::empty(Channel::Stable);
        live.health.status = "ok".to_string();
        live.health.version = "0.6.1".to_string();
        live.health.harness_id = "harness-live-01".to_string();
        live.health.bind_addr = "127.0.0.1:17420".to_string();
        live.dag_nodes.push(DagWaveNode {
            wave: 0,
            node_id: "node-check".to_string(),
            label: "cargo clippy".to_string(),
            kind: DagNodeKind::Code,
            state: DagNodeState::Pending,
            lane: ApprovalLane::Open,
            dependencies: Vec::new(),
            attempts: 1,
            rework_tickets: Vec::new(),
            learning_edge: None,
        });

        st.apply_live_snapshot(
            live,
            ActiveTransportKind::LoopbackHttp,
            "0.6.1".to_string(),
            "harness-live-01".to_string(),
        );
        assert!(st.has_live_snapshot);
        assert_eq!(
            st.connection,
            ConnectionState::Connected {
                channel: Channel::Stable,
                transport: ActiveTransportKind::LoopbackHttp,
                daemon_version: "0.6.1".to_string(),
                harness_id: "harness-live-01".to_string(),
                last_event_seq: 0,
            }
        );

        // 1. SessionStarted
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(1),
            event: DaemonStreamEvent::SessionStarted {
                session_id: "sess-live-1".to_string(),
                channel: Channel::Stable,
                genui_mode: GenUiMode::StrictGenUi,
            },
        });
        assert_eq!(st.snapshot.sessions.len(), 1);
        assert_eq!(st.selected_session_id.as_deref(), Some("sess-live-1"));

        // 2. ThinkingDelta + ThinkingSummary + ToolCallStarted/Completed
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(2),
            event: DaemonStreamEvent::ThinkingDelta {
                session_id: "sess-live-1".to_string(),
                turn_id: "t1".to_string(),
                phase_label: Some("Planning".to_string()),
                delta: "Checking daemon state".to_string(),
                elapsed_ms: 12,
            },
        });
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(3),
            event: DaemonStreamEvent::ToolCallStarted {
                session_id: "sess-live-1".to_string(),
                turn: 1,
                tool_call_id: "tc-1".to_string(),
                tool_name: "cargo_test".to_string(),
            },
        });
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(4),
            event: DaemonStreamEvent::ToolCallCompleted {
                session_id: "sess-live-1".to_string(),
                turn: 1,
                tool_call_id: "tc-1".to_string(),
                ok: true,
                summary: Some("23 passed".to_string()),
            },
        });
        let stream = st.snapshot.session_streams.get("sess-live-1");
        assert!(stream.is_some());
        if let Some(sv) = stream {
            assert_eq!(sv.thinking_phase.as_deref(), Some("Planning"));
            assert_eq!(sv.thinking_text, "Checking daemon state");
            assert_eq!(sv.tool_steps.len(), 1);
            assert_eq!(
                sv.tool_steps.first().map(|s| s.status.as_str()),
                Some("completed")
            );
        }

        // 3. ApprovalRequested + DagNodeUpdated + GenUiCard
        let now = Utc::now();
        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(5),
            event: DaemonStreamEvent::ApprovalRequested {
                proposal: Box::new(EvolutionProposal {
                    proposal_id: "apr-live-1".to_string(),
                    component: GeneComponent::C7,
                    title: "Wire live SSE stream".to_string(),
                    rationale: "Eliminate static demo data".to_string(),
                    target_path: "crates/animus-ui-gpui/src/app.rs".to_string(),
                    unified_diff: "+live".to_string(),
                    lane: ApprovalLane::Guarded,
                    verdict: AttributionVerdict::Attributed,
                    experimental: true,
                    quantified_goal: "0 fake rows".to_string(),
                    kill_date: now + Duration::days(7),
                    revert_rate: 0.0,
                    parent_cas_hash: "nonce-live-1".to_string(),
                    candidate_cas_hash: Some("sha256-live-1".to_string()),
                    created_at: now,
                }),
            },
        });
        assert_eq!(st.pending_approvals_count(), 1);
        assert_eq!(st.selected_approval_id.as_deref(), Some("apr-live-1"));

        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(6),
            event: DaemonStreamEvent::DagNodeUpdated {
                dag_id: "dag-live-1".to_string(),
                node_id: "node-check".to_string(),
                state: DagNodeState::Succeeded,
            },
        });
        assert_eq!(
            st.snapshot.dag_nodes.first().map(|n| n.state),
            Some(DagNodeState::Succeeded)
        );

        st.apply_stream_event(&SseEventEnvelope {
            seq: Some(7),
            event: DaemonStreamEvent::GenUiCard {
                session_id: "sess-live-1".to_string(),
                turn: 1,
                artifact_ref: animus_protocol::UiArtifactRef {
                    ui_artifact_id: "art-1".to_string(),
                    summary: "Status".to_string(),
                    kind: Some(animus_protocol::UiArtifactKind::CardSchema),
                    content_sha256: Some("abc".to_string()),
                },
                card: CardSchema {
                    schema_version: "1.0".to_string(),
                    title: Some("Live Summary".to_string()),
                    subtitle: None,
                    blocks: vec![CardBlock::Summary {
                        headline: "Daemon Connected".to_string(),
                        body: "Connected to daemon".to_string(),
                        severity: None,
                        badges: Vec::new(),
                    }],
                },
            },
        });
        assert_eq!(st.snapshot.cards.len(), 1);

        assert_eq!(
            st.connection,
            ConnectionState::Connected {
                channel: Channel::Stable,
                transport: ActiveTransportKind::LoopbackHttp,
                daemon_version: "0.6.1".to_string(),
                harness_id: "harness-live-01".to_string(),
                last_event_seq: 7,
            }
        );
    }

    #[test]
    fn disconnect_and_reconnect_preserve_honest_state_without_fake_fallback() {
        let mut st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        st.mark_disconnected("connection refused (127.0.0.1:17421)");
        assert_eq!(
            st.connection,
            ConnectionState::Disconnected {
                channel: Channel::Dev,
                endpoint_label: "http://127.0.0.1:17421".to_string(),
                reason: "connection refused (127.0.0.1:17421)".to_string(),
            }
        );
        assert!(!st.has_live_snapshot);
        assert!(st.snapshot.field_topology.loci.is_empty());
        assert!(st.snapshot.sessions.is_empty());
        assert!(st.snapshot.cards.is_empty());

        st.begin_reconnect();
        assert_eq!(
            st.connection,
            ConnectionState::Connecting {
                channel: Channel::Dev,
                endpoint_label: "http://127.0.0.1:17421".to_string(),
                attempt: 2,
            }
        );

        let live = WorkspaceSnapshot::empty(Channel::Dev);
        st.apply_live_snapshot(
            live,
            ActiveTransportKind::Uds,
            "0.6.1".to_string(),
            "harness-dev-02".to_string(),
        );
        assert!(st.connection.is_connected());
        assert!(st.has_live_snapshot);
        assert_eq!(st.reconnect_attempt, 0);
    }

    #[test]
    fn high_stakes_actions_apply_immediately_without_hitstop_delay() {
        let mut st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        st.switch_view(ActiveView::ApprovalsDiff);
        assert_eq!(st.active_view, ActiveView::ApprovalsDiff);

        let spawned = st.apply_optimistic_spawn(LocusRole::Fork);
        assert!(spawned.starts_with("locus-d1-"));
        assert_eq!(st.snapshot.field_topology.loci.len(), 1);

        assert!(st
            .decision_queue
            .enqueue(
                "apr-immediate".to_string(),
                ApprovalActionKind::Approve,
                "sha-0".to_string(),
                None,
                None,
                100,
            )
            .is_ok());
        assert!(st.decision_queue.get("apr-immediate").is_some());

        st.begin_reconnect();
        assert_eq!(st.connection.label(), "Connecting");
    }

    #[test]
    fn demo_snapshot_fixture_satisfies_protocol_invariants_across_all_6_views() {
        let snap = DemoSnapshot::build(Channel::Stable);
        assert!(!snap.field_topology.loci.is_empty());
        assert!(!snap.field_topology.mitosis_runs.is_empty());
        assert!(snap.memory_frame.validate_budget());
        assert_eq!(
            snap.memory_frame.prefix_hash,
            snap.memory_frame.compute_stable_prefix_hash()
        );
        assert!(!snap.memory_graph.edges.is_empty());
        assert!(!snap.memory_graph.skills.is_empty());
        assert!(!snap.sessions.is_empty());
        assert!(!snap.mesh_hosts.hosts.is_empty());
        assert!(!snap.dag_nodes.is_empty());
        assert!(!snap.self_improve.runs.is_empty());
        assert!(!snap.approvals.is_empty());
        assert!(!snap.cards.is_empty());
        assert_eq!(snap.cards.first().map(|c| c.blocks.len()), Some(7));
        assert!(!snap.audit_rows.is_empty());
    }

    #[test]
    fn coyote_time_queue_allows_undo_before_deadline_and_commits_after() {
        let mut q = OptimisticDecisionQueue::new(3_000);
        assert!(q
            .enqueue(
                "apr-1".to_string(),
                ApprovalActionKind::Approve,
                "abc".to_string(),
                Some("n1".to_string()),
                None,
                1_000,
            )
            .is_ok());
        assert_eq!(
            q.enqueue(
                "apr-1".to_string(),
                ApprovalActionKind::Reject,
                "abc".to_string(),
                None,
                None,
                1_500,
            ),
            Err(QueueError::AlreadyQueued("apr-1".to_string()))
        );
        assert_eq!(q.remaining_ms("apr-1", 2_200), Some(1_800));
        assert!(q.drain_ready_to_commit(3_999).is_empty());
        assert!(q.undo("apr-1", 3_500).is_ok());
        assert!(q.items().is_empty());

        assert!(q
            .enqueue(
                "apr-2".to_string(),
                ApprovalActionKind::Reject,
                "def".to_string(),
                None,
                Some("needs rework".to_string()),
                5_000,
            )
            .is_ok());
        let ready = q.drain_ready_to_commit(8_000);
        assert_eq!(ready.len(), 1);
        assert_eq!(
            q.undo("apr-2", 8_100),
            Err(QueueError::WindowExpired("apr-2".to_string()))
        );
        q.mark_committed("apr-2");
        assert!(q.items().is_empty());
    }

    #[test]
    fn workbench_state_switches_views_cycles_theme_and_spawns_optimistically() {
        let mut st = WorkbenchState::new(Channel::Dev, "http://127.0.0.1:17421");
        let fixture = DemoSnapshot::build(Channel::Dev);
        st.apply_live_snapshot(
            fixture,
            ActiveTransportKind::LoopbackHttp,
            ANIMUS_VERSION.to_string(),
            "harness-test".to_string(),
        );
        assert_eq!(st.active_view, ActiveView::FieldTopology);
        st.switch_view(ActiveView::MemoryInspector);
        assert_eq!(st.active_view, ActiveView::MemoryInspector);

        let initial_loci = st.snapshot.field_topology.loci.len();
        let spawned = st.apply_optimistic_spawn(LocusRole::Fork);
        assert!(spawned.starts_with("locus-d1-"));
        assert_eq!(st.snapshot.field_topology.loci.len(), initial_loci + 1);

        let t1 = st.cycle_theme();
        let t2 = st.cycle_theme();
        let t3 = st.cycle_theme();
        assert_ne!(t1, t2);
        assert_ne!(t2, t3);
        assert_ne!(t1, t3);

        // ToastQueue FIFO eviction beyond MAX_VISIBLE_TOASTS + dismiss
        let mut tq = ToastQueue::default();
        let id1 = tq.push(ToastSeverity::Info, "m1");
        let id2 = tq.push(ToastSeverity::Info, "m2");
        let _id3 = tq.push(ToastSeverity::Info, "m3");
        let _id4 = tq.push(ToastSeverity::Warn, "m4");
        assert_eq!(tq.items().len(), MAX_VISIBLE_TOASTS);
        assert!(tq.items().iter().all(|t| t.id != id1));
        tq.dismiss(id2);
        assert_eq!(tq.items().len(), MAX_VISIBLE_TOASTS - 1);

        // Approval decision mutation & queue failure->re-enqueue + exact deadline boundary
        let mut q = OptimisticDecisionQueue::new(3_000);
        assert_eq!(
            q.undo("missing", 0),
            Err(QueueError::NotFound("missing".into()))
        );
        assert!(q
            .enqueue(
                "apr-x".into(),
                ApprovalActionKind::Approve,
                "h".into(),
                None,
                None,
                1_000
            )
            .is_ok());
        assert_eq!(
            q.undo("apr-x", 4_000),
            Err(QueueError::WindowExpired("apr-x".into()))
        );
        q.mark_failed("apr-x", "network timeout".into());
        assert!(q
            .enqueue(
                "apr-x".into(),
                ApprovalActionKind::Reject,
                "h".into(),
                None,
                None,
                5_000
            )
            .is_ok());

        let pending_before = st.pending_approvals_count();
        assert!(st.apply_approval_decision("apr-gpui-0001", ApprovalActionKind::Approve));
        assert_eq!(
            st.pending_approvals_count(),
            pending_before.saturating_sub(1)
        );
    }
}
