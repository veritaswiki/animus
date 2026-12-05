//! View 5: Inline Diff Approvals & Workspace Changes Workbench.
//!
//! Connects `/api/v1/workspace/changes` and `/api/v1/approvals/{id}/decide`:
//! - Code-level red/green diff renderer with UTF-8 safe single-line truncation
//!   (`MAX_DIFF_INLINE_CHARS = 512`) so 100KB minified blobs never freeze GPUI.
//! - One-click Approve/Reject + Coyote-Time deferred commit & undo banner.
//! - Embedded native GPUI preview for all 7 Tier 1 [`CardSchema`] blocks.

use animus_protocol::ApprovalLane;
use gpui::{div, px, AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled};

use crate::client::ApprovalStatusDto;
use crate::components::card_renderer::render_card_schema;
use crate::state::{ApprovalActionKind, QueuedDecisionStatus, WorkbenchState};
use crate::text_util::{truncate_diff_line, truncate_middle, MAX_DIFF_INLINE_CHARS};
use crate::theme::{
    empty_state, meta_divider, pulsing_dot, section_heading, status_dot, zero_shift_row,
    TabularNumsExt, Theme, RADIUS_SM,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    FileHeader,
    HunkHeader,
    Addition,
    Deletion,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDiffLine {
    pub kind: DiffLineKind,
    pub display_text: String,
    pub omitted_chars: usize,
}

/// Parses raw unified diff or JSON permission payload into safe display lines.
pub fn parse_diff_lines(raw: &str) -> Vec<ParsedDiffLine> {
    raw.lines()
        .map(|line| {
            let kind = if line.starts_with("diff --git")
                || line.starts_with("--- ")
                || line.starts_with("+++ ")
            {
                DiffLineKind::FileHeader
            } else if line.starts_with("@@") {
                DiffLineKind::HunkHeader
            } else if line.starts_with('+') {
                DiffLineKind::Addition
            } else if line.starts_with('-') {
                DiffLineKind::Deletion
            } else {
                DiffLineKind::Context
            };
            let (display_text, omitted_chars) = truncate_diff_line(line, MAX_DIFF_INLINE_CHARS);
            ParsedDiffLine {
                kind,
                display_text,
                omitted_chars,
            }
        })
        .collect()
}

pub fn render_approvals_diff_view(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let active_approval = state
        .selected_approval_id
        .as_deref()
        .and_then(|id| {
            state
                .snapshot
                .approvals
                .iter()
                .find(|a| a.challenge.approval_id == id)
        })
        .or_else(|| state.snapshot.approvals.first());

    // Left rail (280px): Approvals queue + Workspace changes
    let mut left_rail = div()
        .w(px(280.0))
        .flex_shrink_0()
        .border_r_1()
        .border_color(theme.border_subtle)
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .min_w_0();

    let mut queue_sec = div().flex().flex_col().gap(px(4.0)).child(
        section_heading(
            theme,
            format!("Pending Approvals ({})", state.pending_approvals_count()),
        )
        .px(px(8.0))
        .py(px(4.0))
        .tabular_nums(),
    );

    for rec in &state.snapshot.approvals {
        let selected =
            active_approval.is_some_and(|a| a.challenge.approval_id == rec.challenge.approval_id);
        let dot_c = match rec.status {
            ApprovalStatusDto::Pending => match rec.challenge.lane {
                ApprovalLane::Open => theme.status_ok,
                ApprovalLane::Guarded => theme.status_warn,
                ApprovalLane::Closed => theme.status_err,
            },
            ApprovalStatusDto::Approved => theme.status_ok,
            ApprovalStatusDto::Rejected | ApprovalStatusDto::Expired => theme.text_muted,
        };
        queue_sec = queue_sec.child(
            zero_shift_row(theme, selected)
                .flex_col()
                .items_start()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .w_full()
                        .min_w_0()
                        .child(status_dot(dot_c))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(SharedString::from(rec.challenge.summary.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(rec.challenge.approval_id.clone()))
                        .child(meta_divider(theme))
                        .child(format!("{:?}", rec.status)),
                ),
        );
    }

    let ws = &state.snapshot.workspace_changes;
    let mut ws_sec = div()
        .pt(px(8.0))
        .border_t_1()
        .border_color(theme.border_subtle)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .px(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(section_heading(theme, "Workspace"))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(SharedString::from(
                            if ws.branch.is_empty() {
                                "non-git"
                            } else {
                                &ws.branch
                            }
                            .to_string(),
                        )),
                ),
        );

    for f in &ws.files {
        ws_sec = ws_sec.child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .text_xs()
                .tabular_nums()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_color(theme.accent)
                                .flex_shrink_0()
                                .child(SharedString::from(f.status.clone())),
                        )
                        .child(
                            div()
                                .text_color(theme.text_secondary)
                                .truncate()
                                .child(SharedString::from(f.path.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_color(theme.diff_add_fg)
                                .child(format!("+{}", f.additions)),
                        )
                        .child(
                            div()
                                .text_color(theme.diff_del_fg)
                                .child(format!("-{}", f.deletions)),
                        ),
                ),
        );
    }

    left_rail = left_rail.child(queue_sec).child(ws_sec);

    // Right main viewport: red/green Diff + Coyote-Time banner + Tier 1 CardSchema showcase
    let mut right = div()
        .flex_1()
        .min_w_0()
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(12.0));

    if let Some(rec) = active_approval {
        let ch = &rec.challenge;
        right = right.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .pb(px(8.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(SharedString::from(ch.summary.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .tabular_nums()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(ch.action.clone()))
                                .child(meta_divider(theme))
                                .child(SharedString::from(format!(
                                    "sha256 {}",
                                    truncate_middle(&ch.diff_sha256, 8, 6)
                                ))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(RADIUS_SM))
                                .bg(theme.diff_add_bg)
                                .border_1()
                                .border_color(theme.status_ok)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.diff_add_fg)
                                .child("Approve (A)"),
                        )
                        .child(
                            div()
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(RADIUS_SM))
                                .bg(theme.diff_del_bg)
                                .border_1()
                                .border_color(theme.status_err)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.diff_del_fg)
                                .child("Reject (R)"),
                        ),
                ),
        );

        // Coyote-Time pending undo banner if this approval is queued
        if let Some(queued) = state.decision_queue.get(&ch.approval_id) {
            if let QueuedDecisionStatus::PendingUndo { .. } = queued.status {
                let verb = match queued.decision {
                    ApprovalActionKind::Approve => "Approving",
                    ApprovalActionKind::Reject => "Rejecting",
                };
                right = right.child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(RADIUS_SM))
                        .bg(theme.bg_elevated)
                        .border_1()
                        .border_color(theme.status_warn)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(pulsing_dot(theme.status_warn, 0.9))
                                .child(div().text_xs().text_color(theme.text_primary).child(
                                    format!(
                                        "{verb} {} (Coyote-Time window active)",
                                        ch.approval_id
                                    ),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.accent)
                                .child("Undo (⌘Z)"),
                        ),
                );
            }
        }

        // Red/Green Diff lines
        let diff_raw = ch.diff_preview.as_deref().unwrap_or("(no diff preview)");
        let parsed = parse_diff_lines(diff_raw);
        let mut diff_box = div()
            .flex()
            .flex_col()
            .rounded(px(RADIUS_SM))
            .bg(theme.bg_surface)
            .border_1()
            .border_color(theme.border_subtle)
            .overflow_hidden()
            .min_w_0();

        for line in parsed.iter().take(24) {
            let (bg, fg) = match line.kind {
                DiffLineKind::Addition => (theme.diff_add_bg, theme.diff_add_fg),
                DiffLineKind::Deletion => (theme.diff_del_bg, theme.diff_del_fg),
                DiffLineKind::HunkHeader => (theme.accent_muted, theme.accent),
                DiffLineKind::FileHeader => (theme.bg_elevated, theme.text_primary),
                DiffLineKind::Context => (theme.bg_surface, theme.text_secondary),
            };
            let text = if line.omitted_chars > 0 {
                format!("{} [+{} chars]", line.display_text, line.omitted_chars)
            } else {
                line.display_text.clone()
            };
            diff_box = diff_box.child(
                div()
                    .px(px(10.0))
                    .py(px(2.0))
                    .bg(bg)
                    .text_xs()
                    .text_color(fg)
                    .truncate()
                    .child(SharedString::from(text)),
            );
        }
        right = right.child(diff_box);
    } else {
        right = right.child(empty_state(
            theme,
            "No pending approval selected",
            "Select an item from the queue or run a gated command via ⌘K.",
        ));
    }

    // Native GPUI Tier 1 CardSchema renderer preview
    if let Some(card) = state.snapshot.demo_cards.first() {
        right = right.child(render_card_schema(card, theme));
    }

    div()
        .flex()
        .size_full()
        .min_w_0()
        .child(left_rail)
        .child(right)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_parser_classifies_unified_diff_and_truncates_huge_lines() {
        let huge_add = format!("+{}", "a".repeat(2048));
        let sample = format!("diff --git a/x b/x\n@@ -1,1 +1,2 @@\n-old\n{huge_add}\n ctx");
        let lines = parse_diff_lines(&sample);
        assert_eq!(lines.len(), 5);
        assert_eq!(
            lines.first().map(|l| l.kind),
            Some(DiffLineKind::FileHeader)
        );
        assert_eq!(lines.get(1).map(|l| l.kind), Some(DiffLineKind::HunkHeader));
        assert_eq!(lines.get(2).map(|l| l.kind), Some(DiffLineKind::Deletion));
        if let Some(added) = lines.get(3) {
            assert_eq!(added.kind, DiffLineKind::Addition);
            assert_eq!(added.display_text.chars().count(), MAX_DIFF_INLINE_CHARS);
            assert!(added.omitted_chars > 1500);
        }
    }
}
