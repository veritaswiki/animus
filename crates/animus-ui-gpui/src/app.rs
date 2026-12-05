//! Main GPUI desktop shell (`AnimusWorkbenchApp`):
//! - Left minimalist navigation rail (6 live views + live/offline indicator +
//!   theme switcher + `Cmd+K` trigger)
//! - Central active view stage (0ms instant switch)
//! - Right progressive-disclosure inspector (shown on demand, no nested cards)
//! - Bottom Toast / Coyote-Time overlay + `Cmd+K` command palette overlay

use animus_protocol::{Channel, LocusRole, UiThemeMode};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AnyElement, Context, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window,
};

use crate::command_palette::{render_command_palette, CommandPaletteState, PaletteAction};
use crate::state::{
    ActiveView, ConnectionState, InlineConfirmAction, InspectorTarget, ToastSeverity,
    WorkbenchState,
};
use crate::text_util::truncate_middle;
use crate::theme::{meta_divider, status_dot, zero_shift_row, TabularNumsExt, Theme, RADIUS_SM};
use crate::views::{
    acp_workbench::render_acp_workbench_view, approvals_diff::render_approvals_diff_view,
    dag_evolution::render_dag_evolution_view, field_topology::render_field_topology_view,
    memory_inspector::render_memory_inspector_view,
    security_observability::render_security_observability_view,
};

pub struct AnimusWorkbenchApp {
    pub state: WorkbenchState,
    pub palette: CommandPaletteState,
    pub focus_handle: FocusHandle,
}

impl AnimusWorkbenchApp {
    pub fn new(channel: Channel, cx: &mut Context<Self>) -> Self {
        let state = WorkbenchState::offline_demo(
            channel,
            "Local daemon offline; showing live-schema demo snapshot.",
        );
        let palette = CommandPaletteState::new();
        let focus_handle = cx.focus_handle();
        Self {
            state,
            palette,
            focus_handle,
        }
    }

    pub fn execute_palette_action(&mut self, action: PaletteAction) {
        match action {
            PaletteAction::SwitchView(v) => self.state.switch_view(v),
            PaletteAction::SpawnLocus(role) => {
                self.state.apply_optimistic_spawn(role);
            }
            PaletteAction::TriggerMitosis => {
                self.state.switch_view(ActiveView::FieldTopology);
                self.state.inline_confirm = Some(InlineConfirmAction::TriggerMitosis);
            }
            PaletteAction::MemoryDecay => {
                self.state.switch_view(ActiveView::MemoryInspector);
                self.state.inline_confirm = Some(InlineConfirmAction::RunMemoryDecay);
                self.state
                    .toasts
                    .push(ToastSeverity::Info, "Queued memory decay preview");
            }
            PaletteAction::AcpRollover => {
                self.state.switch_view(ActiveView::AcpWorkbench);
                if let Some(sid) = self.state.selected_session_id.clone() {
                    self.state.inline_confirm =
                        Some(InlineConfirmAction::RolloverSession { session_id: sid });
                }
            }
            PaletteAction::ToggleTheme => {
                let next = self.state.cycle_theme();
                self.state
                    .toasts
                    .push(ToastSeverity::Info, format!("Theme -> {next:?}"));
            }
            PaletteAction::SetTheme(mode) => {
                self.state.theme_mode = mode;
                self.state.snapshot.preferences.theme = mode;
            }
            PaletteAction::ToggleInspector => {
                self.state.inspector_visible = !self.state.inspector_visible;
            }
            PaletteAction::RefreshSnapshot => {
                self.state
                    .toasts
                    .push(ToastSeverity::Success, "Snapshot synchronized");
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let cmd = event.keystroke.modifiers.platform || event.keystroke.modifiers.control;

        if cmd && key.eq_ignore_ascii_case("k") {
            if self.palette.is_open {
                self.palette.close();
            } else {
                self.palette.open(&self.state);
            }
            cx.notify();
            return;
        }

        if self.palette.is_open {
            match key {
                "escape" => self.palette.close(),
                "down" => self.palette.move_next(),
                "up" => self.palette.move_prev(),
                "backspace" => self.palette.pop_char(),
                "enter" => {
                    if let Some(action) = self.palette.selected_action() {
                        self.palette.close();
                        self.execute_palette_action(action);
                    }
                }
                _ => {
                    if let Some(ch_str) = &event.keystroke.key_char {
                        for ch in ch_str.chars() {
                            if !ch.is_control() {
                                self.palette.push_char(ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }

        if cmd {
            match key {
                "1" => self.state.switch_view(ActiveView::FieldTopology),
                "2" => self.state.switch_view(ActiveView::MemoryInspector),
                "3" => self.state.switch_view(ActiveView::AcpWorkbench),
                "4" => self.state.switch_view(ActiveView::DagEvolution),
                "5" => self.state.switch_view(ActiveView::ApprovalsDiff),
                "6" => self.state.switch_view(ActiveView::SecurityObservability),
                "t" if event.keystroke.modifiers.shift => {
                    self.state.cycle_theme();
                }
                "\\" if event.keystroke.modifiers.shift => {
                    self.state.inspector_visible = !self.state.inspector_visible;
                }
                _ => return,
            }
            cx.notify();
        } else if key == "escape" {
            if self.state.inline_confirm.is_some() {
                self.state.inline_confirm = None;
                cx.notify();
            } else if self.state.inspector_visible
                && self.state.inspector_target != InspectorTarget::None
            {
                self.state.inspector_target = InspectorTarget::None;
                cx.notify();
            }
        }
    }

    fn render_nav_rail(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let conn_color = match &self.state.connection {
            ConnectionState::Connected { .. } => theme.status_ok,
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => {
                theme.status_warn
            }
            ConnectionState::OfflineDemo { .. } => theme.status_info,
        };
        let channel_label = self.state.snapshot.health.channel.as_str();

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

    fn render_inspector_drawer(&self, theme: &Theme) -> Option<AnyElement> {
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
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .child("Esc"),
                        ),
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

    fn render_toasts(&self, theme: &Theme) -> Option<AnyElement> {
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

impl Focusable for AnimusWorkbenchApp {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AnimusWorkbenchApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::resolve(self.state.theme_mode, window.appearance());

        let stage_view: AnyElement = match self.state.active_view {
            ActiveView::FieldTopology => render_field_topology_view(&self.state, &theme),
            ActiveView::MemoryInspector => render_memory_inspector_view(&self.state, &theme),
            ActiveView::AcpWorkbench => render_acp_workbench_view(&self.state, &theme),
            ActiveView::DagEvolution => render_dag_evolution_view(&self.state, &theme),
            ActiveView::ApprovalsDiff => render_approvals_diff_view(&self.state, &theme),
            ActiveView::SecurityObservability => {
                render_security_observability_view(&self.state, &theme)
            }
        };

        let top_bar = div()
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
                    .child(meta_divider(&theme))
                    .child(
                        div()
                            .text_xs()
                            .tabular_nums()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(format!(
                                "v{}",
                                self.state.snapshot.health.version
                            ))),
                    )
                    .child(meta_divider(&theme))
                    .child(
                        div()
                            .text_xs()
                            .tabular_nums()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(
                                self.state.snapshot.health.bind_addr.clone(),
                            )),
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
            );

        let inspector = self.render_inspector_drawer(&theme);
        let toasts = self.render_toasts(&theme);

        div()
            .relative()
            .size_full()
            .flex()
            .bg(theme.bg_canvas)
            .text_color(theme.text_primary)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(self.render_nav_rail(&theme, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(top_bar)
                    .child(div().flex_1().min_w_0().child(stage_view)),
            )
            .when_some(inspector, |el, drawer| el.child(drawer))
            .when_some(toasts, |el, overlay| el.child(overlay))
            .when(self.palette.is_open, |el| {
                el.child(render_command_palette(&self.palette, &theme))
            })
    }
}
