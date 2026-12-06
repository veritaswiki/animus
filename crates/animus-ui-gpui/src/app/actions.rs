//! Command palette dispatch and global keyboard shortcut handlers.

use gpui::{Context, KeyDownEvent, Window};

use crate::command_palette::PaletteAction;
use crate::state::{ActiveView, InlineConfirmAction, InspectorTarget, ToastSeverity};

use super::AnimusWorkbenchApp;

impl AnimusWorkbenchApp {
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

    pub(super) fn handle_key_down(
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
}
