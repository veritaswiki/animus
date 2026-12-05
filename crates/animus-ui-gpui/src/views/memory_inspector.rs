//! View 2: 4-Layer Cognitive Memory Inspector.
//!
//! - L1 Hot Working Attention Frame (`<= 3KB` raw frame + `prefixHash` KV-cache
//!   stability + stacked byte budget bar)
//! - L2 Episodic Causal Graph (causal triples, half-life decay heat, invariant
//!   locks, `/api/v1/memory/decay` trigger)
//! - L3 Progressive Skill Index (L0/L1/L2 progressive disclosure tree)
//! - L4 Writeback Gate Audit Stream (`Attributed` vs `Rejected` + 3-field
//!   `LearningEdge` validation)

use animus_protocol::{AttributionVerdict, CausalMemoryEdge, LearningEdge};
use gpui::prelude::FluentBuilder;
use gpui::{div, px, AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled};

use crate::state::{MemoryLayerTab, WorkbenchState};
use crate::text_util::{format_bytes, truncate_end, truncate_middle};
use crate::theme::{meta_divider, status_dot, TabularNumsExt, Theme, RADIUS_SM};

/// Delegates to `animus_protocol::CausalMemoryEdge::is_protected_invariant` (SSOT).
pub fn is_protected_invariant(edge: &CausalMemoryEdge) -> bool {
    edge.is_protected_invariant()
}

/// Evaluates L4 Writeback Gate eligibility and returns `(passed, reason, LearningEdge)`.
pub fn evaluate_writeback_audit(edge: &CausalMemoryEdge) -> (bool, &'static str, LearningEdge) {
    let le = LearningEdge {
        failure_pattern: edge.symptom.trim().to_string(),
        root_cause: edge.root_cause.trim().to_string(),
        splitter_rule_update: edge.invariant.trim().to_string(),
    };
    if edge.attribution_verdict != AttributionVerdict::Attributed {
        let reason = match edge.attribution_verdict {
            AttributionVerdict::Confounded => "Rejected: confounded",
            AttributionVerdict::NoEntry => "Rejected: no entry",
            AttributionVerdict::Attributed => "Attributed",
        };
        return (false, reason, le);
    }
    if le.failure_pattern.is_empty()
        || le.root_cause.is_empty()
        || le.splitter_rule_update.is_empty()
    {
        return (false, "Rejected: incomplete learning edge", le);
    }
    if !is_protected_invariant(edge)
        && edge.utility_score < animus_protocol::ai_memory::DEFAULT_FEDERATED_MIN_UTILITY
    {
        return (false, "Rejected: utility < 0.50", le);
    }
    if edge.promoted_to_federated {
        (true, "Attributed: promoted", le)
    } else {
        (true, "Attributed: eligible", le)
    }
}

pub fn render_memory_inspector_view(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let frame = &state.snapshot.memory_frame;
    let graph = &state.snapshot.memory_graph;
    let budget_ok = frame.validate_budget();
    let pct = if frame.max_bytes == 0 {
        0.0
    } else {
        (frame.used_bytes as f64 / frame.max_bytes as f64 * 100.0).min(100.0)
    };

    // 0ms layer switcher header
    let tabs = [
        (
            MemoryLayerTab::L1Frame,
            format!("L1 Frame ({})", format_bytes(frame.used_bytes)),
        ),
        (
            MemoryLayerTab::L2Graph,
            format!("L2 Causal Graph ({})", graph.total_edges),
        ),
        (
            MemoryLayerTab::L3Skills,
            format!("L3 Skills ({})", graph.skills.len()),
        ),
        (MemoryLayerTab::L4Gate, "L4 Writeback Gate".to_string()),
    ];

    let mut tab_strip = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(16.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(theme.border_subtle);

    let mut left_tabs = div().flex().items_center().gap(px(6.0));
    for (tab, label) in tabs {
        let active = state.memory_tab == tab;
        left_tabs = left_tabs.child(
            div()
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(RADIUS_SM))
                .bg(if active {
                    theme.bg_selected
                } else {
                    theme.bg_canvas
                })
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(if active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .child(SharedString::from(label)),
        );
    }

    tab_strip = tab_strip.child(left_tabs).child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .tabular_nums()
            .child(status_dot(if budget_ok {
                theme.status_ok
            } else {
                theme.status_err
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .child(if budget_ok {
                        "KV-Cache locked"
                    } else {
                        "KV-Cache drift"
                    }),
            )
            .child(meta_divider(theme))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(truncate_middle(
                        &frame.prefix_hash,
                        8,
                        6,
                    ))),
            ),
    );

    let content: AnyElement = match state.memory_tab {
        MemoryLayerTab::L1Frame => render_l1_frame(state, theme, pct, budget_ok),
        MemoryLayerTab::L2Graph => render_l2_graph(state, theme),
        MemoryLayerTab::L3Skills => render_l3_skills(state, theme),
        MemoryLayerTab::L4Gate => render_l4_gate(state, theme),
    };

    div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .child(tab_strip)
        .child(div().flex_1().p(px(16.0)).min_w_0().child(content))
        .into_any_element()
}

fn render_l1_frame(state: &WorkbenchState, theme: &Theme, pct: f64, budget_ok: bool) -> AnyElement {
    let frame = &state.snapshot.memory_frame;
    let bar_fill_px = ((pct / 100.0) * 320.0).clamp(4.0, 320.0) as f32;

    let mut body = div().flex().flex_col().gap(px(12.0)).min_w_0().child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .tabular_nums()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(format!(
                                "{} / {} ({:.1}%)",
                                format_bytes(frame.used_bytes),
                                format_bytes(frame.max_bytes),
                                pct
                            )),
                    )
                    .child(meta_divider(theme))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(format!("Evicted {}", frame.evicted_count)),
                    ),
            )
            .child(
                div()
                    .w(px(320.0))
                    .h(px(8.0))
                    .rounded(px(4.0))
                    .bg(theme.bg_elevated)
                    .overflow_hidden()
                    .child(div().w(px(bar_fill_px)).h_full().bg(if budget_ok {
                        theme.accent
                    } else {
                        theme.status_err
                    })),
            ),
    );

    for slot in &frame.slots {
        let prefix_tag = if slot.stable_prefix {
            "Prefix"
        } else {
            "Dynamic"
        };
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .px(px(4.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .tabular_nums()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(status_dot(if slot.stable_prefix {
                                    theme.accent
                                } else {
                                    theme.status_info
                                }))
                                .child(
                                    div()
                                        .w(px(56.0))
                                        .text_color(theme.text_muted)
                                        .child(prefix_tag),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .child(SharedString::from(slot.slot_id.clone())),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .text_color(theme.text_muted)
                                .child(format!("P{}", slot.priority))
                                .child(format!("U={:.2}", slot.utility_score))
                                .child(format!("{} B", slot.byte_len)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(truncate_end(&slot.content, 240))),
                ),
        );
    }

    body.into_any_element()
}

fn render_l2_graph(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let graph = &state.snapshot.memory_graph;
    let mut list = div().flex().flex_col().gap(px(8.0)).min_w_0().child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_xs()
            .tabular_nums()
            .text_color(theme.text_muted)
            .child(format!("Edges {}", graph.total_edges))
            .child(meta_divider(theme))
            .child(format!("Federated {}", graph.federated_edges))
            .child(meta_divider(theme))
            .child(format!("Avg Utility {:.2}", graph.avg_utility)),
    );

    for edge in &graph.edges {
        let locked = is_protected_invariant(edge);
        let dot_c = if edge.attribution_verdict == AttributionVerdict::Confounded {
            theme.status_err
        } else if locked {
            theme.status_warn
        } else {
            theme.status_ok
        };
        list = list.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .px(px(4.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .tabular_nums()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(status_dot(dot_c))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .child(SharedString::from(edge.edge_id.clone())),
                                )
                                .when(locked, |el| {
                                    el.child(meta_divider(theme)).child(
                                        div().text_color(theme.status_warn).child("Invariant lock"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .text_color(theme.text_muted)
                                .child(format!("U={:.2}", edge.utility_score))
                                .child(format!("Hits {}", edge.hit_count))
                                .child(format!("Prevented {}", edge.prevented_failures)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(format!(
                            "{} -> {} -> {}",
                            truncate_end(&edge.symptom, 72),
                            truncate_end(&edge.root_cause, 72),
                            truncate_end(&edge.invariant, 72)
                        ))),
                ),
        );
    }

    list.into_any_element()
}

fn render_l3_skills(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let mut tree = div().flex().flex_col().gap(px(8.0)).min_w_0();
    for skill in &state.snapshot.memory_graph.skills {
        let tier_color = match skill.tier_loaded {
            2 => theme.status_ok,
            1 => theme.accent,
            _ => theme.text_muted,
        };
        let mut node = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(RADIUS_SM))
            .bg(theme.bg_surface)
            .border_1()
            .border_color(theme.border_subtle)
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .tabular_nums()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_dot(tier_color))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .child(SharedString::from(skill.name.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .text_color(theme.text_muted)
                            .child(format!("Tier L{}", skill.tier_loaded))
                            .child(format!("Uses {}", skill.usage_count)),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(skill.l0_summary.clone())),
            );

        if let Some(outline) = &skill.l1_outline {
            node = node.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .bg(theme.bg_elevated)
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(truncate_end(outline, 180))),
            );
        }
        if let Some(uri) = &skill.l2_uri {
            node = node.child(
                div()
                    .text_xs()
                    .text_color(theme.accent)
                    .truncate()
                    .child(SharedString::from(format!("L2 URI: {uri}"))),
            );
        }
        tree = tree.child(node);
    }
    tree.into_any_element()
}

fn render_l4_gate(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let mut stream = div().flex().flex_col().gap(px(8.0)).min_w_0();
    for edge in &state.snapshot.memory_graph.edges {
        let (passed, verdict_label, le) = evaluate_writeback_audit(edge);
        let color = if passed {
            theme.status_ok
        } else {
            theme.status_err
        };
        stream = stream.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .px(px(4.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(status_dot(color))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(color)
                                        .child(verdict_label),
                                ),
                        )
                        .child(
                            div()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(edge.edge_id.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(14.0))
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(format!(
                            "Symptom: {}",
                            truncate_end(&le.failure_pattern, 48)
                        )))
                        .child(SharedString::from(format!(
                            "Root cause: {}",
                            truncate_end(&le.root_cause, 48)
                        )))
                        .child(SharedString::from(format!(
                            "Rule: {}",
                            truncate_end(&le.splitter_rule_update, 48)
                        ))),
                ),
        );
    }
    stream.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_snapshot::DemoSnapshot;
    use animus_protocol::Channel;

    #[test]
    fn writeback_gate_distinguishes_attributed_and_confounded_edges() {
        let snap = DemoSnapshot::build(Channel::Stable);
        let mut passed_count = 0usize;
        let mut rejected_count = 0usize;
        for edge in &snap.memory_graph.edges {
            let (passed, reason, le) = evaluate_writeback_audit(edge);
            assert!(!le.failure_pattern.is_empty());
            assert!(!reason.is_empty());
            if passed {
                passed_count += 1;
            } else {
                rejected_count += 1;
            }
        }
        assert!(passed_count >= 1);
        assert!(rejected_count >= 1);

        // Explicit boundary checks: NoEntry, incomplete LearningEdge, low utility, invariant lock exemption
        let mut base = CausalMemoryEdge {
            edge_id: "edge-test".to_string(),
            symptom: "sym".to_string(),
            root_cause: "rc".to_string(),
            invariant: "inv".to_string(),
            verification: "test".to_string(),
            blast_radius: "ui".to_string(),
            utility_score: 0.40,
            surprise_weight: 0.5,
            prevented_failures: 0,
            hit_count: 1,
            created_at: "2026-12-04T00:00:00Z".to_string(),
            last_used_at: "2026-12-04T00:00:00Z".to_string(),
            attribution_verdict: AttributionVerdict::NoEntry,
            promoted_to_federated: false,
        };
        assert_eq!(evaluate_writeback_audit(&base).1, "Rejected: no entry");

        base.attribution_verdict = AttributionVerdict::Attributed;
        assert_eq!(
            evaluate_writeback_audit(&base).1,
            "Rejected: utility < 0.50"
        );

        base.edge_id = "inv-protected".to_string();
        assert!(is_protected_invariant(&base));
        assert_eq!(evaluate_writeback_audit(&base).1, "Attributed: eligible");

        base.root_cause = "   ".to_string();
        assert_eq!(
            evaluate_writeback_audit(&base).1,
            "Rejected: incomplete learning edge"
        );
    }
}
