//! View 4: DAG Workflow & Self-PR Self-Evolution Board.
//!
//! Renders heterogeneous DAG topological wave swimlanes, inline failure
//! compensation rails (`UnitReworkTicket` -> `LearningEdge`), the 4-layer
//! Self-PR verification gate matrix (`PrivacyScan`, `ArchCheck`,
//! `UnitAndContractTests`, `ShadowReplay`), and the fail-closed UI visual
//! blind-audit evidence panel — strictly Zero-Pill and flat hairline layout.

use animus_protocol::{
    ApprovalLane, AttributionVerdict, DagNodeKind, DagNodeState, VerificationLayerKind,
    REQUIRED_VERIFICATION_LAYERS,
};
use gpui::{div, px, AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled};

use crate::state::WorkbenchState;
use crate::text_util::{truncate_end, truncate_middle};
use crate::theme::{meta_divider, section_heading, status_dot, TabularNumsExt, Theme, RADIUS_SM};

pub fn layer_label(layer: VerificationLayerKind) -> &'static str {
    match layer {
        VerificationLayerKind::PrivacyScan => "L1 PrivacyScan",
        VerificationLayerKind::ArchCheck => "L2 ArchCheck",
        VerificationLayerKind::UnitAndContractTests => "L3 UnitAndContractTests",
        VerificationLayerKind::ShadowReplay => "L4 ShadowReplay",
    }
}

pub fn render_dag_evolution_view(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let max_wave = state
        .snapshot
        .dag_nodes
        .iter()
        .map(|n| n.wave)
        .max()
        .unwrap_or(0);

    // Section A: DAG topological wave swimlanes (hairline vertical dividers, no card walls)
    let mut swimlanes = div()
        .flex()
        .border_b_1()
        .border_color(theme.border_subtle)
        .min_w_0();

    for wave in 0..=max_wave {
        let wave_nodes: Vec<_> = state
            .snapshot
            .dag_nodes
            .iter()
            .filter(|n| n.wave == wave)
            .collect();
        let mut col = div()
            .flex_1()
            .min_w_0()
            .p(px(12.0))
            .border_r_1()
            .border_color(theme.border_subtle)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .tabular_nums()
                    .child(section_heading(theme, format!("Wave {wave}")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(format!("{} nodes", wave_nodes.len())),
                    ),
            );

        for node in wave_nodes {
            let dot_c = match node.state {
                DagNodeState::Succeeded => theme.status_ok,
                DagNodeState::Running => theme.accent,
                DagNodeState::GateFailed => theme.status_warn,
                DagNodeState::CircuitBroken => theme.status_err,
                DagNodeState::Pending | DagNodeState::Skipped => theme.text_muted,
            };
            let kind_str = match node.kind {
                DagNodeKind::Code => "Code",
                DagNodeKind::Agent => "Agent",
            };
            let lane_str = match node.lane {
                ApprovalLane::Open => "Open",
                ApprovalLane::Guarded => "Guarded",
                ApprovalLane::Closed => "Closed",
            };

            let mut row = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(theme.border_subtle.opacity(0.6))
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(status_dot(dot_c))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .truncate()
                                        .child(SharedString::from(node.label.clone())),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .tabular_nums()
                                .text_color(theme.text_muted)
                                .flex_shrink_0()
                                .child(kind_str)
                                .child(format!("{}/3", node.attempts)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(node.node_id.clone()))
                        .child(meta_divider(theme))
                        .child(lane_str),
                );

            // Inline compensation rail when rework tickets or learning edges exist
            if !node.rework_tickets.is_empty() {
                let first_gate = node
                    .rework_tickets
                    .first()
                    .map_or("gate", |t| t.failed_gate.as_str());
                let rail_color = if node.state == DagNodeState::CircuitBroken {
                    theme.status_err
                } else {
                    theme.status_warn
                };
                row = row.child(
                    div()
                        .ml(px(10.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(RADIUS_SM))
                        .bg(theme.bg_surface)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(status_dot(rail_color))
                        .child(SharedString::from(format!(
                            "Compensation: {} rework(s) on {first_gate}{}",
                            node.rework_tickets.len(),
                            if node.learning_edge.is_some() {
                                " (LearningEdge extracted)"
                            } else {
                                ""
                            }
                        ))),
                );
            }
            col = col.child(row);
        }
        swimlanes = swimlanes.child(col);
    }

    // Section B: Self-PR 4-Layer Verification Gate Matrix + UI Visual Blind-Audit Panel
    let active_run = state
        .selected_run_id
        .as_deref()
        .and_then(|id| {
            state
                .snapshot
                .self_improve
                .runs
                .iter()
                .find(|r| r.run_id == id)
        })
        .or_else(|| state.snapshot.self_improve.runs.first());

    let mut bottom = div().flex().flex_1().min_w_0();

    if let Some(run) = active_run {
        let mut matrix = div()
            .flex_1()
            .min_w_0()
            .p(px(16.0))
            .border_r_1()
            .border_color(theme.border_subtle)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .truncate()
                            .child(SharedString::from(run.defect.title.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_xs()
                            .tabular_nums()
                            .flex_shrink_0()
                            .child(status_dot(if run.all_gates_passed() {
                                theme.status_ok
                            } else {
                                theme.status_warn
                            }))
                            .child(
                                div()
                                    .text_color(if run.all_gates_passed() {
                                        theme.status_ok
                                    } else {
                                        theme.status_warn
                                    })
                                    .child(if run.all_gates_passed() {
                                        "4/4 gates passed"
                                    } else {
                                        "Gates pending"
                                    }),
                            )
                            .child(meta_divider(theme))
                            .child(
                                div()
                                    .text_color(theme.text_muted)
                                    .child(format!("{:?}", run.stage)),
                            ),
                    ),
            );

        for req_layer in REQUIRED_VERIFICATION_LAYERS {
            let res = run
                .verification_layers
                .iter()
                .find(|l| l.layer == req_layer);
            let (dot_c, status_txt, dur_txt, summary_txt) = match res {
                Some(r) if r.passed => (
                    theme.status_ok,
                    "PASS",
                    format!("{}ms", r.duration_ms),
                    r.summary.clone(),
                ),
                Some(r) => (
                    theme.status_err,
                    "FAIL",
                    format!("{}ms", r.duration_ms),
                    r.summary.clone(),
                ),
                None => (
                    theme.text_muted,
                    "MISSING",
                    "—".to_string(),
                    "Not executed".to_string(),
                ),
            };
            matrix = matrix.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .py(px(6.0))
                    .border_b_1()
                    .border_color(theme.border_subtle)
                    .text_xs()
                    .tabular_nums()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .w(px(176.0))
                            .flex_shrink_0()
                            .child(status_dot(dot_c))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .child(layer_label(req_layer)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(54.0))
                            .flex_shrink_0()
                            .text_color(dot_c)
                            .child(status_txt),
                    )
                    .child(
                        div()
                            .w(px(58.0))
                            .flex_shrink_0()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(dur_txt)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme.text_secondary)
                            .truncate()
                            .child(SharedString::from(truncate_end(&summary_txt, 90))),
                    ),
            );
        }

        let diff_short = run
            .diff_sha256
            .as_deref()
            .map(|h| truncate_middle(h, 8, 6))
            .unwrap_or_else(|| "none".to_string());
        let verdict_str = match run.attribution_verdict {
            AttributionVerdict::Attributed => "Attributed",
            AttributionVerdict::Confounded => "Confounded",
            AttributionVerdict::NoEntry => "NoEntry",
        };
        matrix = matrix.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(4.0))
                .text_xs()
                .tabular_nums()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!("diffSha256 {diff_short}")))
                .child(meta_divider(theme))
                .child(format!("Verdict {verdict_str}"))
                .child(meta_divider(theme))
                .child(format!(
                    "Revert {:.1}% -> {:.1}%",
                    run.revert_rate_before * 100.0,
                    run.revert_rate_after.unwrap_or(run.revert_rate_before) * 100.0
                )),
        );

        bottom = bottom.child(matrix);

        // UI Visual Blind-Audit Evidence Panel
        let mut audit_panel = div()
            .w(px(330.0))
            .flex_shrink_0()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_heading(theme, "Visual Blind-Audit Evidence"));

        if let Some(va) = state.snapshot.visual_audits.get(&run.run_id) {
            audit_panel =
                audit_panel
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_xs()
                            .child(status_dot(if va.passed {
                                theme.status_ok
                            } else {
                                theme.status_err
                            }))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .child(SharedString::from(format!(
                                        "{} @ {}",
                                        va.reviewer_model, va.reasoning_level
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .tabular_nums()
                            .text_color(theme.text_secondary)
                            .child(SharedString::from(format!(
                                "Viewports: {}",
                                va.viewports.join(", ")
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .text_xs()
                            .text_color(theme.text_secondary)
                            .child(SharedString::from(format!("Themes: {}", va.themes.join("/"))))
                            .child(SharedString::from(format!("Locales: {}", va.locales.join("/")))),
                    )
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(RADIUS_SM))
                            .bg(theme.bg_surface)
                            .border_1()
                            .border_color(theme.border_subtle)
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.0))
                            .text_xs()
                            .tabular_nums()
                            .text_color(theme.text_primary)
                            .child(format!("P0 {}", va.p0_count))
                            .child(format!("P1 {}", va.p1_count))
                            .child(format!("P2 {}", va.p2_count))
                            .child(format!("Round {}/3", va.iteration_round))
                            .child(format!(
                                "break-ui: {}",
                                if va.break_ui_checked { "Pass" } else { "Fail" }
                            )),
                    );
        } else {
            audit_panel = audit_panel.child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child("No UI visual blind-audit artifact attached to this run."),
            );
        }

        bottom = bottom.child(audit_panel);
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .child(swimlanes)
        .child(bottom)
        .into_any_element()
}
