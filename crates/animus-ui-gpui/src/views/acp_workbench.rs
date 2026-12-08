//! View 3: Multi-ACP Live Console.
//!
//! Displays multi-agent sessions (`Antigravity`, `ClaudeCode`, `Codex`, `Pi`),
//! collapsible Thinking & Tool activity timelines, one-click control bar
//! (`Prompt`, `Steer`, `Interrupt`, `Cancel`, `Rollover`), `[animus-meter]`
//! context watermark with 85% `context_rollover` threshold, and Multi-Host
//! Mesh topology.

use animus_protocol::{
    AcpProviderKind, MeshAgentStatus, MeshTransportKind, DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD,
};
use gpui::prelude::FluentBuilder;
use gpui::{div, px, AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled};

use crate::state::WorkbenchState;
use crate::text_util::{format_compact_count, truncate_end};
use crate::theme::{
    empty_state, meta_divider, section_heading, status_dot, zero_shift_row, TabularNumsExt, Theme,
    RADIUS_SM,
};

pub fn provider_short_label(provider: AcpProviderKind) -> &'static str {
    match provider {
        AcpProviderKind::Antigravity => "AGY",
        AcpProviderKind::ClaudeCode => "Claude",
        AcpProviderKind::Codex => "Codex",
        AcpProviderKind::Pi => "Pi",
        AcpProviderKind::OpenCode => "OpenCode",
        AcpProviderKind::OpenAiCompat => "OpenAI",
        AcpProviderKind::Custom => "Custom",
    }
}

pub fn render_acp_workbench_view(state: &WorkbenchState, theme: &Theme) -> AnyElement {
    let active_session = state
        .selected_session_id
        .as_deref()
        .and_then(|id| state.snapshot.sessions.iter().find(|s| s.session_id == id))
        .or_else(|| state.snapshot.sessions.first());

    // Left session rail (256px)
    let mut session_list = div()
        .w(px(256.0))
        .flex_shrink_0()
        .border_r_1()
        .border_color(theme.border_subtle)
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            section_heading(
                theme,
                format!("ACP Sessions ({})", state.snapshot.sessions.len()),
            )
            .px(px(8.0))
            .py(px(4.0))
            .tabular_nums(),
        );

    for sess in &state.snapshot.sessions {
        let selected = active_session.is_some_and(|a| a.session_id == sess.session_id);
        let util = sess.meter.utilization_ratio();
        let dot_c =
            if sess.meter.rollover_recommended || util >= DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD {
                theme.status_err
            } else if util >= 0.70 {
                theme.status_warn
            } else {
                theme.status_ok
            };
        let title = sess.title.as_deref().unwrap_or(&sess.session_id);
        session_list = session_list.child(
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
                                .child(SharedString::from(title.to_string())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_xs()
                        .tabular_nums()
                        .text_color(theme.text_muted)
                        .child(provider_short_label(sess.provider))
                        .child(format!("Turn {}", sess.turn))
                        .child(format!("{:.0}%", util * 100.0)),
                ),
        );
    }

    // Center live timeline + [animus-meter] + control bar
    let mut center = div().flex_1().min_w_0().flex().flex_col();

    if let Some(sess) = active_session {
        let util = sess.meter.utilization_ratio();
        let cache_pct = sess.meter.cache_hit_ratio() * 100.0;
        let bar_w = (util * 240.0).clamp(4.0, 240.0) as f32;

        // Session header + Mesh summary
        center = center.child(
            div()
                .px(px(16.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(SharedString::from(
                                    sess.title
                                        .clone()
                                        .unwrap_or_else(|| sess.session_id.clone()),
                                )),
                        )
                        .child(meta_divider(theme))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.accent)
                                .child(provider_short_label(sess.provider)),
                        )
                        .child(meta_divider(theme))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(SharedString::from(sess.cwd.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .text_xs()
                        .tabular_nums()
                        .text_color(theme.text_muted)
                        .flex_shrink_0()
                        .child(format!("{} hosts", state.snapshot.mesh_hosts.online_hosts))
                        .child(format!("{} agents", state.snapshot.mesh_hosts.total_agents)),
                ),
        );

        // Stream content: collapsible Thinking + Tool timeline + messages
        let mut timeline = div()
            .flex_1()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .min_w_0();

        if let Some(stream) = state.snapshot.session_streams.get(&sess.session_id) {
            if let Some(summary) = &stream.thinking_summary {
                timeline = timeline.child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(RADIUS_SM))
                        .bg(theme.bg_surface)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .child(status_dot(theme.status_info))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .child("Thinking"),
                                )
                                .child(meta_divider(theme))
                                .child(
                                    div()
                                        .text_color(theme.text_secondary)
                                        .truncate()
                                        .child(SharedString::from(summary.clone())),
                                ),
                        )
                        .when(!stream.thinking_collapsed, |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_secondary)
                                    .child(SharedString::from(stream.thinking_text.clone())),
                            )
                        }),
                );
            }

            if !stream.tool_steps.is_empty() {
                let mut tool_box = div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .bg(theme.bg_surface)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        section_heading(
                            theme,
                            format!("Tool Timeline ({} steps)", stream.tool_steps.len()),
                        )
                        .tabular_nums(),
                    );
                for step in &stream.tool_steps {
                    let sc = match step.status.as_str() {
                        "completed" => theme.status_ok,
                        "failed" => theme.status_err,
                        "awaiting_approval" => theme.status_warn,
                        _ => theme.accent,
                    };
                    tool_box = tool_box.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_xs()
                            .tabular_nums()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(status_dot(sc))
                                    .child(
                                        div()
                                            .text_color(theme.text_muted)
                                            .child(SharedString::from(step.category.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_color(theme.text_primary)
                                            .truncate()
                                            .child(SharedString::from(step.title.clone())),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(theme.text_muted)
                                    .flex_shrink_0()
                                    .child(format!("{}ms", step.duration_ms)),
                            ),
                    );
                }
                timeline = timeline.child(tool_box);
            }
        }

        for msg in &sess.messages {
            let role_label = if msg.role == "user" {
                "Operator"
            } else {
                "Agent"
            };
            let role_dot = if msg.role == "user" {
                theme.accent
            } else {
                theme.status_info
            };
            timeline = timeline.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(theme.border_subtle)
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
                                    .child(status_dot(role_dot))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_secondary)
                                            .child(role_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(theme.text_muted)
                                    .child(format!("Turn {}", msg.turn)),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.text_primary)
                            .child(SharedString::from(truncate_end(&msg.text, 320))),
                    ),
            );
        }

        // Multi-Host Mesh topology strip
        let mut mesh_strip = div()
            .pt(px(8.0))
            .border_t_1()
            .border_color(theme.border_subtle)
            .flex()
            .flex_wrap()
            .gap(px(8.0));
        for host in &state.snapshot.mesh_hosts.hosts {
            let transport = match host.transport {
                MeshTransportKind::Local => "Local",
                MeshTransportKind::RelayWs => "Relay WS",
                MeshTransportKind::DirectA2a => "Direct A2A",
            };
            let ready_agents = host
                .agents
                .iter()
                .filter(|a| a.status == MeshAgentStatus::Ready)
                .count();
            mesh_strip = mesh_strip.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .bg(theme.bg_surface)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .tabular_nums()
                    .child(status_dot(if host.online {
                        theme.status_ok
                    } else {
                        theme.status_err
                    }))
                    .child(
                        div()
                            .text_color(theme.text_primary)
                            .child(SharedString::from(host.hostname.clone())),
                    )
                    .child(meta_divider(theme))
                    .child(div().text_color(theme.text_muted).child(transport))
                    .child(meta_divider(theme))
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(format!("{ready_agents}/{} ready", host.agents.len())),
                    ),
            );
        }
        timeline = timeline.child(mesh_strip);

        // Bottom [animus-meter] + control bar
        let meter_dock = div()
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme.border_subtle)
            .bg(theme.bg_surface)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .tabular_nums()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(240.0))
                                    .h(px(6.0))
                                    .rounded(px(3.0))
                                    .bg(theme.bg_elevated)
                                    .overflow_hidden()
                                    .child(div().w(px(bar_w)).h_full().bg(
                                        if sess.meter.rollover_recommended {
                                            theme.status_err
                                        } else {
                                            theme.accent
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .text_xs()
                                    .text_color(theme.text_secondary)
                                    .child(format!(
                                        "In {}",
                                        format_compact_count(sess.meter.input_tokens)
                                    ))
                                    .child(format!(
                                        "Out {}",
                                        format_compact_count(sess.meter.output_tokens)
                                    ))
                                    .child(format!("Cache {:.0}%", cache_pct)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if sess.meter.rollover_recommended {
                                theme.status_err
                            } else {
                                theme.text_muted
                            })
                            .child(if sess.meter.rollover_recommended {
                                "Rollover recommended (>=85%)"
                            } else {
                                "Rollover threshold: 85%"
                            }),
                    ),
            )
            .child(
                div().flex().items_center().gap(px(8.0)).children(
                    ["Prompt", "Steer", "Interrupt", "Cancel", "Rollover"]
                        .into_iter()
                        .map(|label| {
                            div()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(RADIUS_SM))
                                .bg(theme.bg_elevated)
                                .border_1()
                                .border_color(theme.border_subtle)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(label)
                        }),
                ),
            );

        center = center.child(timeline).child(meter_dock);
    } else {
        center = center.child(div().p(px(16.0)).child(empty_state(
            theme,
            "No active ACP session",
            "Press ⌘K to start or connect a multi-agent session.",
        )));
    }

    div()
        .flex()
        .size_full()
        .min_w_0()
        .child(session_list)
        .child(center)
        .into_any_element()
}
