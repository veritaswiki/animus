//! Native GPUI renderer for all 7 Tier 1 [`CardSchema`] / [`CardBlock`]
//! variants (`Summary`, `KpiRow`, `CompareTable`, `DiffApproval`, `DagStatus`,
//! `CodeBlock`, `ActionBar`).
//!
//! Zero WebView, zero HTML injection, strict Zero-Pill metadata discipline, and
//! `min_w_0()` break-ui truncation resilience.

use animus_protocol::{
    ActionStyle, ApprovalLane, CardBlock, CardSchema, DagNodeKind, DagNodeState, KpiTone, Severity,
};
use gpui::prelude::FluentBuilder;
use gpui::{div, px, AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled};

use crate::text_util::{truncate_diff_line, truncate_end, MAX_DIFF_INLINE_CHARS};
use crate::theme::{meta_divider, status_dot, TabularNumsExt, Theme, RADIUS_MD, RADIUS_SM};

/// Returns a human-readable discriminant label for every `CardBlock` variant.
pub fn block_kind_label(block: &CardBlock) -> &'static str {
    match block {
        CardBlock::Summary { .. } => "summary",
        CardBlock::KpiRow { .. } => "kpi_row",
        CardBlock::CompareTable { .. } => "compare_table",
        CardBlock::DiffApproval { .. } => "diff_approval",
        CardBlock::DagStatus { .. } => "dag_status",
        CardBlock::CodeBlock { .. } => "code_block",
        CardBlock::ActionBar { .. } => "action_bar",
    }
}

/// Renders a complete Tier 1 [`CardSchema`] natively in GPUI.
pub fn render_card_schema(card: &CardSchema, theme: &Theme) -> AnyElement {
    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(14.0))
        .rounded(px(RADIUS_MD))
        .bg(theme.bg_surface)
        .border_1()
        .border_color(theme.border_subtle)
        .min_w_0();

    if card.title.is_some() || card.subtitle.is_some() {
        let mut header = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .pb(px(8.0))
            .border_b_1()
            .border_color(theme.border_subtle)
            .min_w_0();
        if let Some(title) = &card.title {
            header = header.child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .truncate()
                    .child(SharedString::from(title.clone())),
            );
        }
        if let Some(subtitle) = &card.subtitle {
            header = header.child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(SharedString::from(subtitle.clone())),
            );
        }
        container = container.child(header);
    }

    for block in &card.blocks {
        container = container.child(render_card_block(block, theme));
    }

    container.into_any_element()
}

pub fn render_card_block(block: &CardBlock, theme: &Theme) -> AnyElement {
    match block {
        CardBlock::Summary {
            headline,
            body,
            severity,
            badges,
        } => {
            let dot_color = match severity.unwrap_or(Severity::Info) {
                Severity::Info => theme.status_info,
                Severity::Success => theme.status_ok,
                Severity::Warning => theme.status_warn,
                Severity::Error => theme.status_err,
            };
            let mut badge_row = div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .flex_shrink_0();
            for b in badges {
                badge_row = badge_row.child(
                    div()
                        .text_xs()
                        .tabular_nums()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(b.clone())),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(10.0))
                .rounded(px(RADIUS_SM))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border_subtle)
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(status_dot(dot_color))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .truncate()
                                        .child(SharedString::from(headline.clone())),
                                ),
                        )
                        .when(!badges.is_empty(), |el| el.child(badge_row)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(truncate_end(body, 280))),
                )
                .into_any_element()
        }
        CardBlock::KpiRow { items } => {
            let mut row = div()
                .flex()
                .flex_wrap()
                .border_t_1()
                .border_b_1()
                .border_color(theme.border_subtle)
                .min_w_0();
            for (idx, item) in items.iter().enumerate() {
                let tone_color = match item.tone {
                    KpiTone::Neutral => theme.text_secondary,
                    KpiTone::Positive => theme.status_ok,
                    KpiTone::Warning => theme.status_warn,
                    KpiTone::Negative => theme.status_err,
                };
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(px(110.0))
                        .py(px(8.0))
                        .px(px(10.0))
                        .when(idx > 0, |el| {
                            el.border_l_1().border_color(theme.border_subtle)
                        })
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(item.label.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .tabular_nums()
                                        .text_color(theme.text_primary)
                                        .child(SharedString::from(item.value.clone())),
                                )
                                .when_some(item.delta.clone(), |el, delta| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(tone_color)
                                            .child(SharedString::from(delta)),
                                    )
                                }),
                        ),
                );
            }
            row.into_any_element()
        }
        CardBlock::CompareTable {
            columns,
            rows,
            highlight_column,
            caption,
        } => {
            let mut table = div().flex().flex_col().gap(px(4.0)).min_w_0();
            if let Some(cap) = caption {
                table = table.child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(cap.clone())),
                );
            }
            let mut header_row = div()
                .flex()
                .gap(px(8.0))
                .py(px(4.0))
                .border_b_1()
                .border_color(theme.border_subtle);
            for col in columns {
                header_row = header_row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(SharedString::from(col.clone())),
                );
            }
            table = table.child(header_row);

            for r in rows.iter().take(20) {
                let mut row_el = div()
                    .flex()
                    .gap(px(8.0))
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(theme.border_subtle.opacity(0.5));
                for (col_idx, cell) in r.iter().enumerate() {
                    let is_hl = *highlight_column == Some(col_idx);
                    row_el = row_el.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .tabular_nums()
                            .text_color(if is_hl {
                                theme.accent
                            } else {
                                theme.text_secondary
                            })
                            .truncate()
                            .child(SharedString::from(cell.clone())),
                    );
                }
                table = table.child(row_el);
            }
            table.into_any_element()
        }
        CardBlock::DiffApproval {
            proposal_id,
            title,
            summary,
            lane,
            files,
            ..
        } => {
            let lane_color = match lane {
                ApprovalLane::Open => theme.status_ok,
                ApprovalLane::Guarded => theme.status_warn,
                ApprovalLane::Closed => theme.status_err,
            };
            let mut body = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(theme.border_subtle)
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(status_dot(lane_color))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(SharedString::from(title.clone())),
                        )
                        .child(meta_divider(theme))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(proposal_id.clone())),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(summary.clone())),
                );

            for file in files.iter().take(6) {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .text_xs()
                        .min_w_0()
                        .child(
                            div()
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(SharedString::from(file.path.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .tabular_nums()
                                .child(
                                    div()
                                        .text_color(theme.diff_add_fg)
                                        .child(format!("+{}", file.additions)),
                                )
                                .child(
                                    div()
                                        .text_color(theme.diff_del_fg)
                                        .child(format!("-{}", file.deletions)),
                                ),
                        ),
                );
            }
            body.into_any_element()
        }
        CardBlock::DagStatus {
            dag_id,
            nodes,
            active_rework_rounds,
        } => {
            let mut row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .min_w_0();
            for node in nodes {
                let color = match node.state {
                    DagNodeState::Succeeded => theme.status_ok,
                    DagNodeState::Running => theme.accent,
                    DagNodeState::GateFailed => theme.status_warn,
                    DagNodeState::CircuitBroken => theme.status_err,
                    DagNodeState::Pending | DagNodeState::Skipped => theme.text_muted,
                };
                let kind_tag = match node.kind {
                    DagNodeKind::Code => "Code",
                    DagNodeKind::Agent => "Agent",
                };
                row = row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .border_1()
                        .border_color(theme.border_subtle)
                        .child(status_dot(color))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_primary)
                                .child(SharedString::from(node.label.clone())),
                        )
                        .child(meta_divider(theme))
                        .child(div().text_xs().text_color(theme.text_muted).child(kind_tag)),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .tabular_nums()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!("DAG {dag_id}")))
                        .child(meta_divider(theme))
                        .child(format!("Rework rounds: {active_rework_rounds}")),
                )
                .child(row)
                .into_any_element()
        }
        CardBlock::CodeBlock {
            language,
            filename,
            code,
            max_lines,
        } => {
            let header = filename
                .clone()
                .or_else(|| language.clone())
                .unwrap_or_else(|| "code".to_string());
            let limit = max_lines.unwrap_or(16);
            let mut lines_box = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p(px(8.0))
                .rounded(px(RADIUS_SM))
                .bg(theme.bg_canvas)
                .border_1()
                .border_color(theme.border_subtle)
                .min_w_0();

            for line in code.lines().take(limit) {
                let (display, omitted) = truncate_diff_line(line, MAX_DIFF_INLINE_CHARS);
                let text = if omitted > 0 {
                    format!("{display} [+{omitted} chars]")
                } else {
                    display
                };
                lines_box = lines_box.child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .truncate()
                        .child(SharedString::from(text)),
                );
            }

            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(header)),
                )
                .child(lines_box)
                .into_any_element()
        }
        CardBlock::ActionBar { actions } => {
            let mut bar = div().flex().flex_wrap().gap(px(8.0));
            for action in actions {
                let (bg, fg, border) = match action.style {
                    ActionStyle::Primary => (theme.accent_muted, theme.accent, theme.accent),
                    ActionStyle::Secondary => {
                        (theme.bg_elevated, theme.text_primary, theme.border_strong)
                    }
                    ActionStyle::Danger => (theme.diff_del_bg, theme.status_err, theme.status_err),
                    ActionStyle::Ghost => {
                        (theme.bg_surface, theme.text_secondary, theme.border_subtle)
                    }
                };
                bar = bar.child(
                    div()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(RADIUS_SM))
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(SharedString::from(action.label.clone())),
                );
            }
            bar.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_snapshot::DemoSnapshot;
    use animus_protocol::Channel;

    #[test]
    fn card_renderer_covers_all_7_tier1_block_variants() {
        let snap = DemoSnapshot::build(Channel::Stable);
        let card = snap.demo_cards.first();
        assert!(card.is_some());
        if let Some(c) = card {
            let labels: Vec<&'static str> = c.blocks.iter().map(block_kind_label).collect();
            assert_eq!(
                labels,
                vec![
                    "summary",
                    "kpi_row",
                    "compare_table",
                    "diff_approval",
                    "dag_status",
                    "code_block",
                    "action_bar",
                ]
            );
        }
    }
}
