//! View 1: Polycentric Field & Living Mitosis Live Topology Canvas.
//!
//! Visualizes all 7 [`LocusRole`] states (`Prime`, `ActingPrime`, `Shadow`,
//! `Fork`, `Draining`, `Standby`, `Retired`), Fencing Epoch progression, the
//! 7-stage Living Mitosis hot-swap pipeline with `droppedRequests == 0`
//! heartbeat, and inline confirmation flows for Spawn / Promote / Retire /
//! Mitosis.

use animus_protocol::{LocusRole, MitosisStage, NoemaLocusDescriptor};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled,
};

use crate::state::{InlineConfirmAction, WorkbenchState};
use crate::text_util::truncate_middle;
use crate::theme::{
    meta_separator, pulsing_dot, status_dot, TabularNumsExt, Theme, RADIUS_SM,
};

pub const MITOSIS_PIPELINE_STAGES: [(MitosisStage, &str, &str); 7] = [
    (MitosisStage::Preparing, "01", "PREPARE"),
    (MitosisStage::ShadowSpawning, "02", "SHADOW"),
    (MitosisStage::CheckpointStreaming, "03", "CKPT NSRP"),
    (MitosisStage::ShadowVerifying, "04", "VERIFY"),
    (MitosisStage::ShadowActingPrime, "05", "ACTING PRIME"),
    (MitosisStage::PrimaryUpgrading, "06", "UPGRADE"),
    (MitosisStage::PrimaryReclaimed, "07", "RECLAIM"),
];

pub fn role_label(role: LocusRole) -> &'static str {
    match role {
        LocusRole::Prime => "PRIME",
        LocusRole::ActingPrime => "ACTING PRIME",
        LocusRole::Shadow => "SHADOW",
        LocusRole::Fork => "FORK",
        LocusRole::Draining => "DRAINING",
        LocusRole::Standby => "STANDBY",
        LocusRole::Retired => "RETIRED",
    }
}

pub fn role_color(role: LocusRole, theme: &Theme) -> Hsla {
    match role {
        LocusRole::Prime => theme.accent,
        LocusRole::ActingPrime | LocusRole::Draining => theme.status_warn,
        LocusRole::Shadow => theme.status_info,
        LocusRole::Fork => theme.status_ok,
        LocusRole::Standby | LocusRole::Retired => theme.text_muted,
    }
}

pub fn render_field_topology_view(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let topo = &state.snapshot.field_topology;
    let latest_run = topo.mitosis_runs.first();
    let dropped = latest_run.map_or(0, |r| r.dropped_requests);
    let handover_ms = latest_run.map_or(0, |r| r.handover_latency_ms);

    // Top telemetry strip (Zero-Pill, tabular-nums)
    let telemetry_strip = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(theme.border_subtle)
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .min_w_0()
                .overflow_hidden()
                .tabular_nums()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(SharedString::from(format!(
                            "ROOT {}",
                            truncate_middle(&topo.field_root_id, 10, 6)
                        ))),
                )
                .child(meta_separator(theme))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.accent)
                        .child(format!("EPOCH E{}", topo.current_fencing_epoch)),
                )
                .child(meta_separator(theme))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(format!("ACTIVE {}", topo.total_parallel_loci)),
                )
                .child(meta_separator(theme))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(format!("DEPTH D{}", topo.max_lineage_depth)),
                )
                .child(meta_separator(theme))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(topo.protocol.clone())),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .flex_shrink_0()
                .tabular_nums()
                .child(status_dot(if dropped == 0 {
                    theme.status_ok
                } else {
                    theme.status_err
                }))
                .child(
                    div()
                        .text_xs()
                        .text_color(if dropped == 0 {
                            theme.status_ok
                        } else {
                            theme.status_err
                        })
                        .child(format!("DROP {dropped}")),
                )
                .child(meta_separator(theme))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(format!("HANDOVER {handover_ms}ms")),
                ),
        );

    // Living Mitosis 7-stage hot-swap pipeline
    let mut pipeline_row = div()
        .flex()
        .flex_wrap()
        .gap(px(8.0))
        .px(px(16.0))
        .py(px(12.0))
        .border_b_1()
        .border_color(theme.border_subtle);

    for (stage, num, name) in MITOSIS_PIPELINE_STAGES {
        let step_rec = latest_run.and_then(|r| r.steps.iter().find(|s| s.stage == stage));
        let done = step_rec.is_some();
        let dot_c = if done {
            theme.status_ok
        } else {
            theme.text_muted
        };
        let meta = match step_rec {
            Some(s) => format!("E{} · {}ms", s.fencing_epoch, s.duration_ms),
            None => "pending".to_string(),
        };
        pipeline_row = pipeline_row.child(
            div()
                .flex_1()
                .min_w(px(118.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(RADIUS_SM))
                .bg(theme.bg_surface)
                .border_1()
                .border_color(if done {
                    theme.border_strong
                } else {
                    theme.border_subtle
                })
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(status_dot(dot_c))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(format!("{num} {name}")),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .tabular_nums()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(meta)),
                ),
        );
    }

    // Inline confirmation banner if an action is awaiting operator confirmation
    let confirm_banner = state.inline_confirm.as_ref().map(|action| {
        let prompt = match action {
            InlineConfirmAction::PromoteLocus { locus_id } => format!(
                "Confirm Promote {} -> Prime (E{} -> E{})? Press Enter to confirm or Esc to cancel.",
                truncate_middle(locus_id, 10, 6),
                topo.current_fencing_epoch,
                topo.current_fencing_epoch + 1
            ),
            InlineConfirmAction::RetireLocus { locus_id } => format!(
                "Confirm Retire {} & drain active sessions? Press Enter to confirm or Esc to cancel.",
                truncate_middle(locus_id, 10, 6)
            ),
            InlineConfirmAction::TriggerMitosis => {
                "Confirm 7-Stage Living Mitosis hot-swap (keepShadowStandby=true)?".to_string()
            }
            _ => "Confirm operation?".to_string(),
        };
        div()
            .mx(px(16.0))
            .mt(px(10.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(RADIUS_SM))
            .bg(theme.bg_elevated)
            .border_1()
            .border_color(theme.status_warn)
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(pulsing_dot(theme.status_warn, 0.9))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_primary)
                    .child(SharedString::from(prompt)),
            )
    });

    // Polycentric Loci topology list grouped by lineage depth (flat, no nested card walls)
    let mut loci_section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(16.0))
        .min_w_0();

    for locus in &topo.loci {
        loci_section = loci_section.child(render_locus_row(locus, theme));
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .child(telemetry_strip)
        .child(pipeline_row)
        .when_some(confirm_banner, |el, banner| el.child(banner))
        .child(loci_section)
        .into_any_element()
}

fn render_locus_row(locus: &NoemaLocusDescriptor, theme: &Theme) -> AnyElement {
    let accent = role_color(locus.role, theme);
    let dot = if locus.role == LocusRole::Draining {
        pulsing_dot(theme.status_warn, 0.85)
    } else if locus.healthy {
        status_dot(theme.status_ok)
    } else {
        status_dot(theme.status_err)
    };
    let caps_granted = [
        locus.capabilities.can_spawn,
        locus.capabilities.can_promote_prime,
        locus.capabilities.can_read_memory,
        locus.capabilities.can_mutate_code,
        locus.capabilities.can_hot_upgrade,
    ]
    .into_iter()
    .filter(|b| *b)
    .count();

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(RADIUS_SM))
        .bg(theme.bg_surface)
        .border_1()
        .border_color(theme.border_subtle)
        .border_l_2()
        .border_color(accent)
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(dot)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent)
                                .flex_shrink_0()
                                .child(role_label(locus.role)),
                        )
                        .child(meta_separator(theme))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(SharedString::from(truncate_middle(&locus.locus_id, 12, 8))),
                        )
                        .child(meta_separator(theme))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(SharedString::from(truncate_middle(&locus.host_id, 14, 6))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_xs()
                        .tabular_nums()
                        .text_color(theme.text_muted)
                        .child(format!("D{}", locus.lineage_depth))
                        .child(meta_separator(theme))
                        .child(format!("Sessions {}", locus.active_sessions))
                        .child(meta_separator(theme))
                        .child(format!("Ratchet #{}", locus.ratchet_step))
                        .child(meta_separator(theme))
                        .child(format!("Caps {caps_granted}/5")),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(theme.text_secondary)
                .flex_shrink_0()
                .child(format!("E{}", locus.fencing_epoch)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mitosis_pipeline_covers_all_7_stages_and_all_7_locus_roles() {
        assert_eq!(MITOSIS_PIPELINE_STAGES.len(), 7);
        let roles = [
            LocusRole::Prime,
            LocusRole::ActingPrime,
            LocusRole::Shadow,
            LocusRole::Fork,
            LocusRole::Draining,
            LocusRole::Standby,
            LocusRole::Retired,
        ];
        for role in roles {
            assert!(!role_label(role).is_empty());
        }
    }
}
