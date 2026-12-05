//! Demo fixtures for View 5 (Approvals, Workspace Changes & Tier 1 CardSchema).

use animus_protocol::{
    ActionButton, ActionStyle, ApprovalChallenge, ApprovalLane, CardBlock, CardSchema, Channel,
    DagNodeKind, DagNodeState, DagNodeView, DiffFileSummary, KpiItem, KpiTone, Severity,
};
use chrono::{DateTime, Duration, Utc};

use crate::client::{
    ApprovalRecordDto, ApprovalStatusDto, WorkspaceChangesDto, WorkspaceFileChangeDto,
};

pub fn build_demo_approvals_and_cards(
    channel: Channel,
    now: DateTime<Utc>,
) -> (
    Vec<ApprovalRecordDto>,
    WorkspaceChangesDto,
    Vec<CardSchema>,
) {
    let approvals = vec![
        ApprovalRecordDto {
            challenge: ApprovalChallenge {
                approval_id: "apr-gpui-0001".to_string(),
                task_id: "task-self-pr-001".to_string(),
                lane: ApprovalLane::Guarded,
                channel,
                action: "evolution.apply_patch".to_string(),
                summary: "Promote crates/animus-ui-gpui workbench & register in Cargo.toml"
                    .to_string(),
                diff_sha256: "7a9f2d4b8c1e3056f8a2b1c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708"
                    .to_string(),
                diff_preview: Some(
                    concat!(
                        "diff --git a/Cargo.toml b/Cargo.toml\n",
                        "--- a/Cargo.toml\n",
                        "+++ b/Cargo.toml\n",
                        "@@ -7,3 +7,4 @@ members = [\n",
                        "     \"crates/animus-hook\",\n",
                        "     \"crates/animus-cli\",\n",
                        "+    \"crates/animus-ui-gpui\",\n",
                        " ]\n",
                        "diff --git a/crates/animus-ui-gpui/src/lib.rs b/crates/animus-ui-gpui/src/lib.rs\n",
                        "@@ -0,0 +1,4 @@\n",
                        "+#![forbid(unsafe_code)]\n",
                        "+#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]\n",
                        "+pub mod client;\n",
                        "+pub mod state;\n"
                    )
                    .to_string(),
                ),
                expires_at: now + Duration::minutes(10),
                nonce: "nonce-gpui-0001-b64url".to_string(),
            },
            status: ApprovalStatusDto::Pending,
            decided_by: None,
            decided_at: None,
            reason: None,
        },
        ApprovalRecordDto {
            challenge: ApprovalChallenge {
                approval_id: "apr-acp-0002".to_string(),
                task_id: "task-acp-perm-002".to_string(),
                lane: ApprovalLane::Guarded,
                channel,
                action: "acp.permission.run_command".to_string(),
                summary: "Run cargo test --workspace".to_string(),
                diff_sha256: "1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4d5e6f708192a3b4c5d6e7f8091"
                    .to_string(),
                diff_preview: Some(
                    "{\n  \"tool\": \"run_command\",\n  \"command\": \"cargo test --workspace\",\n  \"cwd\": \"/workspace/animus\"\n}"
                        .to_string(),
                ),
                expires_at: now + Duration::minutes(5),
                nonce: "nonce-acp-0002-b64url".to_string(),
            },
            status: ApprovalStatusDto::Pending,
            decided_by: None,
            decided_at: None,
            reason: None,
        },
    ];

    let workspace_changes = WorkspaceChangesDto {
        cwd: "/workspace/animus".to_string(),
        is_git_repo: true,
        branch: "feat/v0.6-gpui-visual-workbench".to_string(),
        files: vec![
            WorkspaceFileChangeDto {
                path: "Cargo.toml".to_string(),
                status: "M".to_string(),
                additions: 1,
                deletions: 0,
            },
            WorkspaceFileChangeDto {
                path: "crates/animus-ui-gpui/src/theme.rs".to_string(),
                status: "A".to_string(),
                additions: 290,
                deletions: 0,
            },
            WorkspaceFileChangeDto {
                path: "crates/animus-ui-gpui/src/state.rs".to_string(),
                status: "A".to_string(),
                additions: 410,
                deletions: 0,
            },
        ],
    };

    let demo_cards = vec![CardSchema {
        schema_version: "1.0".to_string(),
        title: Some("Tier 1 GenUI Card Preview (All 7 Blocks)".to_string()),
        subtitle: Some("Native GPUI renderer — zero WebView, zero XSS".to_string()),
        blocks: vec![
            CardBlock::Summary {
                headline: "Zero-Downtime Mitosis Ready".to_string(),
                body: "All 4 verification layers passed with 0 dropped requests.".to_string(),
                severity: Some(Severity::Success),
                badges: vec!["E14".into(), "SHA-384".into()],
            },
            CardBlock::KpiRow {
                items: vec![
                    KpiItem {
                        label: "Handover".to_string(),
                        value: "11 ms".to_string(),
                        delta: Some("-4 ms".to_string()),
                        tone: KpiTone::Positive,
                    },
                    KpiItem {
                        label: "Dropped".to_string(),
                        value: "0".to_string(),
                        delta: None,
                        tone: KpiTone::Positive,
                    },
                    KpiItem {
                        label: "KV Cache".to_string(),
                        value: "85.0%".to_string(),
                        delta: Some("+3.2%".to_string()),
                        tone: KpiTone::Positive,
                    },
                ],
            },
            CardBlock::CompareTable {
                columns: vec!["Layer".into(), "Status".into(), "Duration".into()],
                rows: vec![
                    vec!["PrivacyScan".into(), "PASS".into(), "140 ms".into()],
                    vec!["ArchCheck".into(), "PASS".into(), "210 ms".into()],
                    vec!["UnitTests".into(), "PASS".into(), "1840 ms".into()],
                ],
                highlight_column: Some(1),
                caption: Some("Self-PR Verification Matrix".to_string()),
            },
            CardBlock::DiffApproval {
                proposal_id: "apr-gpui-0001".to_string(),
                title: "Register animus-ui-gpui crate".to_string(),
                summary: "Adds native GPUI workbench member to workspace".to_string(),
                lane: ApprovalLane::Guarded,
                files: vec![DiffFileSummary {
                    path: "Cargo.toml".to_string(),
                    additions: 1,
                    deletions: 0,
                    preview: Some("+    \"crates/animus-ui-gpui\",".to_string()),
                }],
                approve_action_id: "approve:apr-gpui-0001".to_string(),
                reject_action_id: "reject:apr-gpui-0001".to_string(),
            },
            CardBlock::DagStatus {
                dag_id: "dag-v06-build".to_string(),
                nodes: vec![
                    DagNodeView {
                        node_id: "n1".to_string(),
                        label: "Privacy".to_string(),
                        kind: DagNodeKind::Code,
                        state: DagNodeState::Succeeded,
                        rework_round: 0,
                    },
                    DagNodeView {
                        node_id: "n2".to_string(),
                        label: "GPUI".to_string(),
                        kind: DagNodeKind::Agent,
                        state: DagNodeState::Succeeded,
                        rework_round: 1,
                    },
                ],
                active_rework_rounds: 1,
            },
            CardBlock::CodeBlock {
                language: Some("rust".to_string()),
                filename: Some("crates/animus-ui-gpui/src/lib.rs".to_string()),
                code: "#![forbid(unsafe_code)]\n#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]".to_string(),
                max_lines: Some(6),
            },
            CardBlock::ActionBar {
                actions: vec![
                    ActionButton {
                        id: "refresh".to_string(),
                        label: "Refresh Snapshot".to_string(),
                        style: ActionStyle::Primary,
                        payload: None,
                        confirm: false,
                    },
                    ActionButton {
                        id: "decay".to_string(),
                        label: "Run Decay".to_string(),
                        style: ActionStyle::Secondary,
                        payload: None,
                        confirm: true,
                    },
                ],
            },
        ],
    }];

    (approvals, workspace_changes, demo_cards)
}
