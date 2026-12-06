//! Deterministic, schema-faithful offline demo snapshot so all 6 flagship views
//! degrade gracefully when `animus-daemon` is offline (never blank/crash).

mod acp_dag;
mod approvals_cards;
mod memory_field;

use animus_protocol::{Channel, HealthResponse, OpsStatusResponse, UiPreferences, ANIMUS_VERSION};
use chrono::{Duration, Utc};

use crate::client::DaemonMetricsDto;
use crate::state::{LatencyPercentiles, VerifiedAuditRow, WorkspaceSnapshot};
use crate::text_util::{compute_audit_entry_hash, ChainVerifyState};

pub struct DemoSnapshot;

impl DemoSnapshot {
    pub fn build(channel: Channel) -> WorkspaceSnapshot {
        let now = Utc::now();
        let now_rfc = now.to_rfc3339();
        let field_root_id = "noema-field-9f4c2a1b8e7d6031".to_string();

        let memory_frame = memory_field::build_demo_memory_frame(&now_rfc);
        let memory_graph = memory_field::build_demo_memory_graph(now, &now_rfc);
        let field_topology = memory_field::build_demo_field_topology(
            now,
            &now_rfc,
            &field_root_id,
            &memory_frame.prefix_hash,
        );
        let (sessions, session_streams, mesh_hosts) =
            acp_dag::build_demo_acp_and_mesh(channel, now, &now_rfc);
        let (dag_nodes, self_improve, visual_audits) =
            acp_dag::build_demo_dag_and_self_pr(now, &now_rfc);
        let (approvals, workspace_changes, demo_cards) =
            approvals_cards::build_demo_approvals_and_cards(channel, now);
        let audit_rows = build_demo_audit_rows(channel, now);

        let bind_addr = if channel == Channel::Dev {
            "127.0.0.1:17421".to_string()
        } else {
            "127.0.0.1:17420".to_string()
        };
        let uds_socket_path = if channel == Channel::Dev {
            "~/.animus-dev/run/animus-daemon.sock".to_string()
        } else {
            "~/.animus/run/animus-daemon.sock".to_string()
        };

        let metrics = DaemonMetricsDto {
            status: "ok".to_string(),
            version: ANIMUS_VERSION.to_string(),
            uptime_secs: 64_820,
            active_sessions: sessions.len(),
            active_tasks: 2,
            pending_approvals: approvals.len(),
            approval_waiters: 1,
            acp_pool_ready: 3,
            acp_active_bindings: 2,
            relay_connected: true,
            relay_epoch: 7,
            relay_reconnect_attempts: 0,
            ops_audit_entries: audit_rows.len(),
        };

        let health = HealthResponse {
            status: "ok".to_string(),
            channel,
            version: ANIMUS_VERSION.to_string(),
            harness_id: "harness-local-9f4c".to_string(),
            bind_addr: bind_addr.clone(),
            uds_socket_path: uds_socket_path.clone(),
            acp_pool_ready: 3,
            active_sessions: sessions.len(),
            active_tasks: 2,
            pending_approvals: approvals.len(),
            relay_connected: true,
            relay_epoch: 7,
            uptime_secs: 64_820,
        };

        let ops_status = OpsStatusResponse {
            channel,
            daemon_version: ANIMUS_VERSION.to_string(),
            harness_id: "harness-local-9f4c".to_string(),
            bind_addr,
            uds_socket_path,
            systemd_service: if channel == Channel::Dev {
                "animus-daemon-dev.service".to_string()
            } else {
                "animus-daemon.service".to_string()
            },
            launchd_plist: "wiki.veritas.animus.daemon.plist".to_string(),
            daemon_binary_name: "animus-daemon".to_string(),
            acp_pool_ready: 3,
            active_sessions: sessions.len(),
            active_tasks: 2,
            pending_approvals: approvals.len(),
            relay_connected: true,
            relay_epoch: 7,
            rollback_backups: vec!["v0.5.0-20261204".to_string()],
            uptime_secs: 64_820,
        };

        WorkspaceSnapshot {
            health,
            ops_status,
            metrics,
            preferences: UiPreferences::default(),
            field_topology,
            memory_frame,
            memory_graph,
            sessions,
            session_streams,
            mesh_hosts,
            dag_id: "dag-v06-build".to_string(),
            dag_nodes,
            self_improve,
            visual_audits,
            approvals,
            workspace_changes,
            cards: demo_cards,
            audit_rows,
            latency: LatencyPercentiles {
                source_label: "Client Probe (N=64)".to_string(),
                sample_count: 64,
                p50_ms: 4.2,
                p95_ms: 11.8,
                p99_ms: 19.4,
                last_traceparent: "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
                    .to_string(),
            },
            local_auth_required: true,
            device_key_id: "ed25519:9f4c2a1b8e7d".to_string(),
            redaction_env_rules: animus_protocol::SCRUB_ENV_FORBIDDEN_SUBSTRINGS.len(),
            varlock_enabled: true,
            varlock_routes: 4,
        }
    }
}

fn build_demo_audit_rows(channel: Channel, now: chrono::DateTime<Utc>) -> Vec<VerifiedAuditRow> {
    let ts1 = (now - Duration::minutes(15)).to_rfc3339();
    let h1 = compute_audit_entry_hash("genesis", &ts1, "ops.status", "daemon healthy");
    let seed2 = format!("{ts1}|ops.status|daemon healthy");
    let ts2 = (now - Duration::minutes(8)).to_rfc3339();
    let h2 = compute_audit_entry_hash(
        &seed2,
        &ts2,
        "noema.mitosis",
        "reclaimed prime E14 (0 dropped)",
    );
    let seed3 = format!("{ts2}|noema.mitosis|reclaimed prime E14 (0 dropped)");
    let ts3 = (now - Duration::minutes(2)).to_rfc3339();
    let h3 = compute_audit_entry_hash(
        &seed3,
        &ts3,
        "acp.permission",
        "queued guarded approval apr-acp-0002",
    );

    vec![
        VerifiedAuditRow {
            seq: 1,
            timestamp: ts1,
            channel,
            op: "ops.status".to_string(),
            accepted: true,
            detail: "daemon healthy".to_string(),
            entry_hash_hex: h1,
            verify_state: ChainVerifyState::Genesis,
        },
        VerifiedAuditRow {
            seq: 2,
            timestamp: ts2,
            channel,
            op: "noema.mitosis".to_string(),
            accepted: true,
            detail: "reclaimed prime E14 (0 dropped)".to_string(),
            entry_hash_hex: h2,
            verify_state: ChainVerifyState::Verified,
        },
        VerifiedAuditRow {
            seq: 3,
            timestamp: ts3,
            channel,
            op: "acp.permission".to_string(),
            accepted: true,
            detail: "queued guarded approval apr-acp-0002".to_string(),
            entry_hash_hex: h3,
            verify_state: ChainVerifyState::Verified,
        },
    ]
}
