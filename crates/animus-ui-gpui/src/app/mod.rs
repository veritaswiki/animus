//! Main GPUI desktop shell (`AnimusWorkbenchApp`):
//! - Left minimalist navigation rail (6 live views + live/connecting/disconnected
//!   indicator + theme switcher + `Cmd+K` trigger)
//! - Central active view stage (0ms instant switch)
//! - Right progressive-disclosure inspector (shown on demand, no nested cards)
//! - Bottom Toast / Coyote-Time overlay + `Cmd+K` command palette overlay

mod actions;
mod chrome;
mod daemon_sync;

use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, AnyElement, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Task, Window,
};

use crate::client::DaemonEndpoint;
use crate::command_palette::{render_command_palette, CommandPaletteState};
use crate::state::{ActiveView, WorkbenchState};
use crate::theme::Theme;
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

        let top_bar = self.render_top_bar(&theme);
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
