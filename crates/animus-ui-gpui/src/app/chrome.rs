//! Shell chrome rendering: top bar, connection banner, navigation rail,
//! progressive-disclosure inspector drawer, and toast overlay.

use animus_protocol::{LocusRole, UiThemeMode};
use gpui::{
    div, px, AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};

use crate::state::{ActiveView, ConnectionState, InspectorTarget, ToastSeverity};
use crate::text_util::truncate_middle;
use crate::theme::{meta_divider, status_dot, zero_shift_row, TabularNumsExt, Theme, RADIUS_SM};

use super::AnimusWorkbenchApp;

impl AnimusWorkbenchApp {
    pub(super) fn render_top_bar(&self, theme: &Theme) -> AnyElement {
        let (version_meta, endpoint_meta) = match &self.state.connection {
            ConnectionState::Connected { daemon_version, .. } => {
                let ver = if daemon_version.is_empty() {
                    "connected".to_string()
                } else {
                    format!("v{daemon_version}")
                };
                let addr = if self.state.snapshot.health.bind_addr.is_empty() {
                    self.state.endpoint_label.clone()
                } else {
                    self.state.snapshot.health.bind_addr.clone()
                };
                (ver, addr)
            }
            ConnectionState::Connecting {
                endpoint_label,
                attempt,
                ..
            } => (format!("connecting #{attempt}"), endpoint_label.clone()),
            ConnectionState::Disconnected { endpoint_label, .. } => {
                ("disconnected".to_string(), endpoint_label.clone())
            }
        };

        div()
            .h(px(42.0))
            .px(px(16.0))
            .bg(theme.bg_surface)
            .border_b_1()
            .border_color(theme.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(self.state.active_view.title()),
                    )
                    .child(meta_divider(theme))
                    .child(
                        div()
                            .text_xs()
                            .tabular_nums()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(version_meta)),
                    )
                    .child(meta_divider(theme))
                    .child(
                        div()
                            .text_xs()
                            .tabular_nums()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(endpoint_meta)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child("⌘1–⌘6 Views")
                    .child("⌘K Commands")
                    .child("⌘⇧T Theme"),
            )
            .into_any_element()
    }

    pub(super) fn render_connection_banner(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (dot_color, border_color, summary_text) = match &self.state.connection {
            ConnectionState::Connected { .. } => return None,
            ConnectionState::Connecting {
                endpoint_label,
                attempt,
                ..
            } => (
                theme.status_warn,
                theme.status_warn,
                format!("Connecting to animus-daemon ({endpoint_label}) — attempt #{attempt}"),
            ),
            ConnectionState::Disconnected {
                endpoint_label,
                reason,
                ..
            } => (
                theme.status_err,
                theme.status_err,
                format!("Daemon disconnected ({endpoint_label}): {reason}"),
            ),
        };

        Some(
            div()
                .px(px(16.0))
                .py(px(8.0))
                .bg(theme.bg_elevated)
                .border_b_1()
                .border_color(border_color)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(status_dot(dot_color))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_primary)
                                .truncate()
                                .child(SharedString::from(summary_text)),
                        ),
                )
                .child(
                    div()
                        .id("reconnect-daemon-btn")
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(RADIUS_SM))
                        .bg(theme.bg_surface)
                        .border_1()
                        .border_color(theme.border_strong)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .flex_shrink_0()
                        .hover(|s| s.bg(theme.bg_hover))
                        .on_click(cx.listener(|this, _ev, _win, cx| {
                            this.reconnect(cx);
                        }))
                        .child("Reconnect"),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_nav_rail(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let conn_color = match &self.state.connection {
            ConnectionState::Connected { .. } => theme.status_ok,
            ConnectionState::Connecting { .. } => theme.status_warn,
            ConnectionState::Disconnected { .. } => theme.status_err,
        };
        let channel_label = self.state.connection.channel().as_str();

        let mut nav_items = div().flex().flex_col().gap(px(2.0)).flex_1();
        for view in ActiveView::ALL {
            let active = self.state.active_view == view;
            let badge: Option<String> = match view {
                ActiveView::FieldTopology => Some(
                    self.state
                        .snapshot
                        .field_topology
                        .total_parallel_loci
                        .to_string(),
                ),
                ActiveView::ApprovalsDiff => {
                    let n = self.state.pending_approvals_count();
                    (n > 0).then(|| n.to_string())
                }
                ActiveView::AcpWorkbench => Some(self.state.snapshot.sessions.len().to_string()),
                _ => None,
            };

            nav_items = nav_items.child(
                zero_shift_row(theme, active)
                    .id(SharedString::from(format!("nav-{view:?}")))
                    .justify_between()
                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                        this.state.switch_view(view);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(div().w(px(2.0)).h(px(14.0)).rounded(px(1.0)).bg(if active {
                                theme.accent
                            } else {
                                gpui::hsla(0.0, 0.0, 0.0, 0.0)
                            }))
                            .child(div().text_xs().truncate().child(view.title())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .tabular_nums()
                            .text_color(theme.text_muted)
                            .flex_shrink_0()
                            .child(SharedString::from(
                                badge.unwrap_or_else(|| view.shortcut_hint().to_string()),
                            )),
                    ),
            );
        }

        let theme_label = match self.state.theme_mode {
            UiThemeMode::System => "Theme: System",
            UiThemeMode::Dark => "Theme: Obsidian",
            UiThemeMode::Light => "Theme: Ceramic",
        };

        div()
            .w(px(216.0))
            .flex_shrink_0()
            .bg(theme.bg_surface)
            .border_r_1()
            .border_color(theme.border_subtle)
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_dot(conn_color))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child("Animus"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(channel_label.to_string()))
                            .child(meta_divider(theme))
                            .child(SharedString::from(self.state.connection.label())),
                    ),
            )
            .child(
                div()
                    .id("open-cmd-k")
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .on_click(cx.listener(|this, _ev, _win, cx| {
                        this.palette.open(&this.state);
                        cx.notify();
                    }))
                    .child("Command Palette…")
                    .child("⌘K"),
            )
            .child(nav_items)
            .child(
                div()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("cycle-theme-btn")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(RADIUS_SM))
                            .text_xs()
                            .text_color(theme.text_secondary)
                            .hover(|s| s.bg(theme.bg_hover))
                            .on_click(cx.listener(|this, _ev, _win, cx| {
                                this.state.cycle_theme();
                                cx.notify();
                            }))
                            .child(theme_label),
                    )
                    .child(
                        div()
                            .id("spawn-quick-btn")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(RADIUS_SM))
                            .text_xs()
                            .text_color(theme.text_secondary)
                            .hover(|s| s.bg(theme.bg_hover))
                            .on_click(cx.listener(|this, _ev, _win, cx| {
                                this.state.apply_optimistic_spawn(LocusRole::Fork);
                                cx.notify();
                            }))
                            .child("+ Spawn Fork Locus"),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_inspector_drawer(&self, theme: &Theme) -> Option<AnyElement> {
        if !self.state.inspector_visible {
            return None;
        }
        let target_summary = match &self.state.inspector_target {
            InspectorTarget::None => return None,
            InspectorTarget::FieldLocus { locus_id } => {
                format!("Locus {}", truncate_middle(locus_id, 10, 6))
            }
            InspectorTarget::MitosisRun { run_id } => format!("Mitosis {run_id}"),
            InspectorTarget::MemorySlot { slot_id } => format!("L1 Slot {slot_id}"),
            InspectorTarget::MemoryEdge { edge_id } => format!("L2 Edge {edge_id}"),
            InspectorTarget::MemorySkill { skill_id } => format!("L3 Skill {skill_id}"),
            InspectorTarget::Session { session_id } => format!("Session {session_id}"),
            InspectorTarget::DagNode { node_id } => format!("DAG Node {node_id}"),
            InspectorTarget::SelfPrRun { run_id } => format!("Self-PR {run_id}"),
            InspectorTarget::Approval { approval_id } => format!("Approval {approval_id}"),
            InspectorTarget::AuditEntry { seq } => format!("Audit Entry #{seq}"),
        };

        Some(
            div()
                .w(px(320.0))
                .flex_shrink_0()
                .bg(theme.bg_surface)
                .border_l_1()
                .border_color(theme.border_subtle)
                .p(px(14.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb(px(6.0))
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_secondary)
                                .child("Inspector"),
                        )
                        .child(div().text_xs().text_color(theme.text_muted).child("Esc")),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(SharedString::from(target_summary)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_toasts(&self, theme: &Theme) -> Option<AnyElement> {
        let items = self.state.toasts.items();
        if items.is_empty() {
            return None;
        }
        let mut stack = div()
            .absolute()
            .bottom(px(16.0))
            .right(px(16.0))
            .flex()
            .flex_col()
            .gap(px(6.0));
        for t in items {
            let dot_c = match t.severity {
                ToastSeverity::Info => theme.status_info,
                ToastSeverity::Success => theme.status_ok,
                ToastSeverity::Warn => theme.status_warn,
                ToastSeverity::Error => theme.status_err,
            };
            stack = stack.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_strong)
                    .shadow(theme.shadow_sm.to_vec())
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(status_dot(dot_c))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_primary)
                            .child(SharedString::from(t.message.clone())),
                    ),
            );
        }
        Some(stack.into_any_element())
    }
}
