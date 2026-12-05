//! Main GPUI desktop shell (`AnimusWorkbenchApp`):
//! - Left minimalist navigation rail (6 live views + live/connecting/disconnected
//!   indicator + theme switcher + `Cmd+K` trigger)
//! - Central active view stage (0ms instant switch)
//! - Right progressive-disclosure inspector (shown on demand, no nested cards)
//! - Bottom Toast / Coyote-Time overlay + `Cmd+K` command palette overlay

use std::sync::Arc;

use animus_protocol::{Channel, LocusRole, UiThemeMode};
use futures_util::StreamExt;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AnyElement, Context, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Task, Window,
};
use tokio::sync::mpsc;

use crate::client::{
    DaemonClient, DaemonEndpoint, SseEventEnvelope, SseFrameParser, SseSequenceCheck,
};
use crate::command_palette::{render_command_palette, CommandPaletteState, PaletteAction};
use crate::state::{
    ActiveTransportKind, ActiveView, ConnectionState, InlineConfirmAction, InspectorTarget,
    ToastSeverity, WorkbenchState, WorkspaceSnapshot,
};
use crate::text_util::truncate_middle;
use crate::theme::{meta_divider, status_dot, zero_shift_row, TabularNumsExt, Theme, RADIUS_SM};
use crate::views::{
    acp_workbench::render_acp_workbench_view, approvals_diff::render_approvals_diff_view,
    dag_evolution::render_dag_evolution_view, field_topology::render_field_topology_view,
    memory_inspector::render_memory_inspector_view,
    security_observability::render_security_observability_view,
};

enum DaemonUiUpdate {
    SnapshotLoaded {
        generation: u64,
        snapshot: Box<WorkspaceSnapshot>,
        transport: ActiveTransportKind,
        daemon_version: String,
        harness_id: String,
    },
    StreamEvent {
        generation: u64,
        envelope: SseEventEnvelope,
    },
    Disconnected {
        generation: u64,
        reason: String,
    },
}

pub struct AnimusWorkbenchApp {
    pub state: WorkbenchState,
    pub palette: CommandPaletteState,
    pub focus_handle: FocusHandle,
    endpoint: DaemonEndpoint,
    tokio_rt: Option<Arc<tokio::runtime::Runtime>>,
    connection_generation: u64,
    active_worker: Option<tokio::task::JoinHandle<()>>,
    _ui_stream_task: Option<Task<()>>,
}

impl Drop for AnimusWorkbenchApp {
    fn drop(&mut self) {
        if let Some(handle) = self.active_worker.take() {
            handle.abort();
        }
    }
}

impl AnimusWorkbenchApp {
    pub fn new(endpoint: DaemonEndpoint, cx: &mut Context<Self>) -> Self {
        let channel = endpoint.spec.channel;
        let state = WorkbenchState::new(channel, endpoint.http_base_url.clone());
        let palette = CommandPaletteState::new();
        let focus_handle = cx.focus_handle();
        let tokio_rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .ok()
            .map(Arc::new);

        let mut app = Self {
            state,
            palette,
            focus_handle,
            endpoint,
            tokio_rt,
            connection_generation: 0,
            active_worker: None,
            _ui_stream_task: None,
        };
        app.start_daemon_connection(cx);
        app
    }

    pub fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.state.begin_reconnect();
        self.start_daemon_connection(cx);
        cx.notify();
    }

    fn start_daemon_connection(&mut self, cx: &mut Context<Self>) {
        self.connection_generation = self.connection_generation.saturating_add(1);
        let generation = self.connection_generation;

        if let Some(prev) = self.active_worker.take() {
            prev.abort();
        }

        let Some(rt) = self.tokio_rt.clone() else {
            self.state
                .mark_disconnected("Failed to initialize background Tokio runtime");
            return;
        };

        let (tx, mut rx) = mpsc::unbounded_channel::<DaemonUiUpdate>();
        let endpoint = self.endpoint.clone();
        let channel = endpoint.spec.channel;

        let worker = rt.spawn(async move {
            run_daemon_session(endpoint, channel, generation, tx).await;
        });
        self.active_worker = Some(worker);

        self._ui_stream_task = Some(cx.spawn(async move |this, cx| {
            while let Some(update) = rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.apply_daemon_update(update);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn apply_daemon_update(&mut self, update: DaemonUiUpdate) {
        match update {
            DaemonUiUpdate::SnapshotLoaded {
                generation,
                snapshot,
                transport,
                daemon_version,
                harness_id,
            } if generation == self.connection_generation => {
                self.state
                    .apply_live_snapshot(*snapshot, transport, daemon_version, harness_id);
            }
            DaemonUiUpdate::StreamEvent {
                generation,
                envelope,
            } if generation == self.connection_generation => {
                self.state.apply_stream_event(&envelope);
            }
            DaemonUiUpdate::Disconnected { generation, reason }
                if generation == self.connection_generation =>
            {
                self.state.mark_disconnected(reason);
            }
            _ => {}
        }
    }

    pub fn execute_palette_action(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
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
                self.reconnect(cx);
                self.state
                    .toasts
                    .push(ToastSeverity::Info, "Reconnecting to animus-daemon…");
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
                        self.execute_palette_action(action, cx);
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

    fn render_connection_banner(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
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

    fn render_nav_rail(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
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

async fn run_daemon_session(
    endpoint: DaemonEndpoint,
    channel: Channel,
    generation: u64,
    tx: mpsc::UnboundedSender<DaemonUiUpdate>,
) {
    let client = match DaemonClient::new(endpoint.clone()) {
        Ok(c) => c,
        Err(err) => {
            let _ = tx.send(DaemonUiUpdate::Disconnected {
                generation,
                reason: err.to_string(),
            });
            return;
        }
    };

    let snapshot = match client.fetch_live_snapshot(channel).await {
        Ok(snap) => snap,
        Err(err) => {
            let _ = tx.send(DaemonUiUpdate::Disconnected {
                generation,
                reason: err.to_string(),
            });
            return;
        }
    };

    let daemon_version = snapshot.health.version.clone();
    let harness_id = snapshot.health.harness_id.clone();
    if tx
        .send(DaemonUiUpdate::SnapshotLoaded {
            generation,
            snapshot: Box::new(snapshot),
            transport: ActiveTransportKind::LoopbackHttp,
            daemon_version,
            harness_id,
        })
        .is_err()
    {
        return;
    }

    let resp = match client.subscribe_events().await {
        Ok(r) => r,
        Err(err) => {
            let _ = tx.send(DaemonUiUpdate::Disconnected {
                generation,
                reason: format!("SSE stream unavailable: {err}"),
            });
            return;
        }
    };

    let mut parser = SseFrameParser::new();
    let mut byte_stream = resp.bytes_stream();
    while let Some(chunk_res) = byte_stream.next().await {
        let bytes = match chunk_res {
            Ok(b) => b,
            Err(err) => {
                let _ = tx.send(DaemonUiUpdate::Disconnected {
                    generation,
                    reason: format!("SSE stream error: {err}"),
                });
                return;
            }
        };
        let chunk_text = String::from_utf8_lossy(&bytes);
        let frames = parser.push_chunk(&chunk_text);
        let mut needs_resync = false;
        for (envelope, seq_check) in frames {
            if matches!(seq_check, SseSequenceCheck::GapDetected { .. }) {
                needs_resync = true;
            }
            if tx
                .send(DaemonUiUpdate::StreamEvent {
                    generation,
                    envelope,
                })
                .is_err()
            {
                return;
            }
        }
        if needs_resync {
            if let Ok(fresh) = client.fetch_live_snapshot(channel).await {
                let daemon_version = fresh.health.version.clone();
                let harness_id = fresh.health.harness_id.clone();
                if tx
                    .send(DaemonUiUpdate::SnapshotLoaded {
                        generation,
                        snapshot: Box::new(fresh),
                        transport: ActiveTransportKind::LoopbackHttp,
                        daemon_version,
                        harness_id,
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }

    let _ = tx.send(DaemonUiUpdate::Disconnected {
        generation,
        reason: "Daemon SSE stream closed".to_string(),
    });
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
                            .child(SharedString::from(version_meta)),
                    )
                    .child(meta_divider(&theme))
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
            );

        let connection_banner = self.render_connection_banner(&theme, cx);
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
                    .when_some(connection_banner, |el, banner| el.child(banner))
                    .child(div().flex_1().min_w_0().child(stage_view)),
            )
            .when_some(inspector, |el, drawer| el.child(drawer))
            .when_some(toasts, |el, overlay| el.child(overlay))
            .when(self.palette.is_open, |el| {
                el.child(render_command_palette(&self.palette, &theme))
            })
    }
}
