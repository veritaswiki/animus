//! Zero-dependency `Cmd+K` command palette with 0ms instant view switching,
//! bilingual fuzzy matching, and high-frequency daemon control actions.

use animus_protocol::{LocusRole, UiThemeMode};
use gpui::prelude::FluentBuilder;
use gpui::{div, px, AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled};

use crate::state::{ActiveView, WorkbenchState};
use crate::theme::{meta_separator, zero_shift_row, Theme, RADIUS_LG, RADIUS_SM};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandCategory {
    Navigate,
    FieldMitosis,
    MemoryEvolution,
    SessionAcp,
    PreferencesOps,
}

impl CommandCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Navigate => "Navigate",
            Self::FieldMitosis => "Field & Mitosis",
            Self::MemoryEvolution => "Memory & Self-PR",
            Self::SessionAcp => "Multi-ACP",
            Self::PreferencesOps => "Preferences & Ops",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    SwitchView(ActiveView),
    SpawnLocus(LocusRole),
    TriggerMitosis,
    MemoryDecay,
    AcpRollover,
    ToggleTheme,
    SetTheme(UiThemeMode),
    ToggleInspector,
    RefreshSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCommand {
    pub id: String,
    pub category: CommandCategory,
    pub title: String,
    pub subtitle: Option<String>,
    pub shortcut_hint: Option<&'static str>,
    pub keywords: String,
    pub action: PaletteAction,
}

/// Compact `Copy` index reference into [`CommandPaletteState::catalog`] avoiding per-keystroke
/// `PaletteCommand` heap clones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScoredCommandRef {
    pub index: usize,
    pub score: i32,
}

#[derive(Debug, Clone)]
struct PreindexedCommand {
    title_lower: Box<str>,
    haystack_lower: Box<str>,
}

const SCORE_PREFIX_MATCH: i32 = 120;
const SCORE_SUBSTRING_BASE: i32 = 80;
const SCORE_MAX_POS_PENALTY: usize = 40;
const SCORE_KEYWORD_MATCH: i32 = 35;
const SCORE_CONSECUTIVE_CHAR: i32 = 15;
const SCORE_SUBSEQ_CHAR: i32 = 6;

#[derive(Debug, Clone, Default)]
pub struct CommandPaletteState {
    pub is_open: bool,
    pub query: String,
    pub selected_index: usize,
    pub catalog: Vec<PaletteCommand>,
    pub filtered: Vec<ScoredCommandRef>,
    index: Vec<PreindexedCommand>,
    query_lower_buf: String,
}

impl CommandPaletteState {
    pub fn new() -> Self {
        let mut s = Self::default();
        s.rebuild_catalog(None);
        s
    }

    pub fn open(&mut self, state: &WorkbenchState) {
        self.is_open = true;
        self.query.clear();
        self.selected_index = 0;
        self.rebuild_catalog(Some(state));
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.query.clear();
        self.selected_index = 0;
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.selected_index = 0;
        self.refilter();
    }

    pub fn push_char(&mut self, ch: char) {
        self.query.push(ch);
        self.selected_index = 0;
        self.refilter();
    }

    /// Appends a multi-character IME commit in a single `refilter()` pass.
    pub fn push_str(&mut self, text: &str) {
        self.query.push_str(text);
        self.selected_index = 0;
        self.refilter();
    }

    pub fn pop_char(&mut self) {
        self.query.pop();
        self.selected_index = 0;
        self.refilter();
    }

    pub fn move_next(&mut self) {
        if !self.filtered.is_empty() {
            self.selected_index = (self.selected_index + 1) % self.filtered.len();
        }
    }

    pub fn move_prev(&mut self) {
        if !self.filtered.is_empty() {
            self.selected_index =
                (self.selected_index + self.filtered.len() - 1) % self.filtered.len();
        }
    }

    pub fn selected_action(&self) -> Option<PaletteAction> {
        let idx = self.filtered.get(self.selected_index)?.index;
        self.catalog.get(idx).map(|c| c.action.clone())
    }

    pub fn rebuild_catalog(&mut self, _state: Option<&WorkbenchState>) {
        let mut cmds = Vec::with_capacity(18);
        for view in ActiveView::ALL {
            cmds.push(PaletteCommand {
                id: format!("nav.{view:?}"),
                category: CommandCategory::Navigate,
                title: format!("Go to {}", view.title()),
                subtitle: Some("0ms instant view switch".to_string()),
                shortcut_hint: Some(view.shortcut_hint()),
                keywords: format!("{} navigate view 视图 切换", view.title().to_lowercase()),
                action: PaletteAction::SwitchView(view),
            });
        }

        cmds.extend([
            PaletteCommand {
                id: "field.spawn.fork".to_string(),
                category: CommandCategory::FieldMitosis,
                title: "Spawn Locus (Fork)".to_string(),
                subtitle: Some("POST /api/v1/field/loci/spawn".to_string()),
                shortcut_hint: None,
                keywords: "spawn locus fork noema field 派生 节点 拓扑".to_string(),
                action: PaletteAction::SpawnLocus(LocusRole::Fork),
            },
            PaletteCommand {
                id: "field.spawn.shadow".to_string(),
                category: CommandCategory::FieldMitosis,
                title: "Spawn Locus (Shadow)".to_string(),
                subtitle: Some("POST /api/v1/field/loci/spawn".to_string()),
                shortcut_hint: None,
                keywords: "spawn shadow standby noema 影子 备节点".to_string(),
                action: PaletteAction::SpawnLocus(LocusRole::Shadow),
            },
            PaletteCommand {
                id: "field.mitosis".to_string(),
                category: CommandCategory::FieldMitosis,
                title: "Trigger Living Mitosis (7-Stage Hot Swap)".to_string(),
                subtitle: Some("POST /api/v1/field/mitosis · droppedRequests == 0".to_string()),
                shortcut_hint: None,
                keywords: "mitosis upgrade hot swap 有丝分裂 热切 零停机".to_string(),
                action: PaletteAction::TriggerMitosis,
            },
            PaletteCommand {
                id: "memory.decay".to_string(),
                category: CommandCategory::MemoryEvolution,
                title: "Run Memory Decay & Prune".to_string(),
                subtitle: Some("POST /api/v1/memory/decay".to_string()),
                shortcut_hint: None,
                keywords: "memory decay prune half-life 记忆 衰减 剪枝".to_string(),
                action: PaletteAction::MemoryDecay,
            },
            PaletteCommand {
                id: "acp.rollover".to_string(),
                category: CommandCategory::SessionAcp,
                title: "ACP Context Rollover".to_string(),
                subtitle: Some("POST /api/v1/sessions/{id}/rollover".to_string()),
                shortcut_hint: None,
                keywords: "acp rollover context handoff 上下文 滚转".to_string(),
                action: PaletteAction::AcpRollover,
            },
            PaletteCommand {
                id: "prefs.theme.toggle".to_string(),
                category: CommandCategory::PreferencesOps,
                title: "Cycle Theme (System / Obsidian Dark / Warm Ceramic Light)".to_string(),
                subtitle: Some("PATCH /api/v1/preferences".to_string()),
                shortcut_hint: Some("⌘⇧T"),
                keywords: "theme dark light obsidian ceramic 主题 暗色 浅色".to_string(),
                action: PaletteAction::ToggleTheme,
            },
            PaletteCommand {
                id: "prefs.inspector.toggle".to_string(),
                category: CommandCategory::PreferencesOps,
                title: "Toggle Right Inspector Drawer".to_string(),
                subtitle: Some("Progressive disclosure panel".to_string()),
                shortcut_hint: Some("⌘⇧\\"),
                keywords: "inspector drawer panel 检查器 侧栏".to_string(),
                action: PaletteAction::ToggleInspector,
            },
            PaletteCommand {
                id: "ops.refresh".to_string(),
                category: CommandCategory::PreferencesOps,
                title: "Refresh Daemon Snapshot".to_string(),
                subtitle: Some("Re-sync /api/v1/* endpoints".to_string()),
                shortcut_hint: Some("⌘R"),
                keywords: "refresh reload sync 刷新 同步".to_string(),
                action: PaletteAction::RefreshSnapshot,
            },
        ]);

        self.index.clear();
        self.index.reserve(cmds.len());
        for cmd in &cmds {
            let title_l = cmd.title.to_lowercase();
            let kw_l = cmd.keywords.to_lowercase();
            let mut hay = String::with_capacity(title_l.len() + 1 + kw_l.len());
            hay.push_str(&title_l);
            hay.push(' ');
            hay.push_str(&kw_l);
            self.index.push(PreindexedCommand {
                title_lower: title_l.into_boxed_str(),
                haystack_lower: hay.into_boxed_str(),
            });
        }
        self.catalog = cmds;
        self.refilter();
    }

    fn refilter(&mut self) {
        self.query_lower_buf.clear();
        let trimmed = self.query.trim();
        if trimmed.is_empty() {
            self.filtered.clear();
            self.filtered.reserve(self.catalog.len());
            for idx in 0..self.catalog.len() {
                self.filtered.push(ScoredCommandRef { index: idx, score: 0 });
            }
            return;
        }
        if trimmed.is_ascii() {
            for b in trimmed.bytes() {
                self.query_lower_buf.push(b.to_ascii_lowercase() as char);
            }
        } else {
            for ch in trimmed.chars() {
                for lc in ch.to_lowercase() {
                    self.query_lower_buf.push(lc);
                }
            }
        }

        // Stack-allocated token slice for up to 8 query words (zero Vec allocation on 99.9% queries).
        let mut stack_tokens: [&str; 8] = [""; 8];
        let mut tok_count = 0usize;
        let mut overflow_tokens: Vec<&str> = Vec::new();
        for tok in self.query_lower_buf.split_whitespace() {
            if tok_count < stack_tokens.len() {
                stack_tokens[tok_count] = tok;
                tok_count += 1;
            } else {
                if overflow_tokens.is_empty() {
                    overflow_tokens.extend_from_slice(&stack_tokens);
                }
                overflow_tokens.push(tok);
            }
        }
        let tokens: &[&str] = if overflow_tokens.is_empty() {
            &stack_tokens[..tok_count]
        } else {
            &overflow_tokens
        };

        self.filtered.clear();
        for (idx, entry) in self.index.iter().enumerate() {
            if let Some(score) =
                fuzzy_score_preindexed(tokens, &entry.title_lower, &entry.haystack_lower)
            {
                self.filtered.push(ScoredCommandRef { index: idx, score });
            }
        }

        self.filtered
            .sort_unstable_by(|a, b| b.score.cmp(&a.score).then_with(|| a.index.cmp(&b.index)));
        if self.selected_index >= self.filtered.len() {
            self.selected_index = 0;
        }
    }
}

/// Zero-allocation multi-token fuzzy scorer operating on pre-lowercased slices.
fn fuzzy_score_preindexed(tokens: &[&str], title_l: &str, hay_l: &str) -> Option<i32> {
    let mut total = 0i32;

    for token in tokens {
        if title_l.starts_with(token) {
            total += SCORE_PREFIX_MATCH;
        } else if let Some(pos) = title_l.find(token) {
            total += SCORE_SUBSTRING_BASE - (pos.min(SCORE_MAX_POS_PENALTY) as i32);
        } else if hay_l.contains(token) {
            total += SCORE_KEYWORD_MATCH;
        } else {
            let sub_score = subsequence_score(token, hay_l)?;
            total += sub_score;
        }
    }
    Some(total)
}

/// Deterministic multi-token fuzzy scorer (zero external crates, UTF-8 safe).
pub fn fuzzy_score(tokens: &[&str], title: &str, keywords: &str) -> Option<i32> {
    let title_l = title.to_lowercase();
    let hay = format!("{title_l} {}", keywords.to_lowercase());
    fuzzy_score_preindexed(tokens, &title_l, &hay)
}

fn subsequence_score(needle: &str, haystack: &str) -> Option<i32> {
    let mut h_chars = haystack.chars().enumerate();
    let mut score = 0i32;
    let mut prev_pos: Option<usize> = None;

    for nc in needle.chars() {
        let mut found = None;
        for (idx, hc) in h_chars.by_ref() {
            if hc == nc {
                found = Some(idx);
                break;
            }
        }
        let pos = found?;
        if prev_pos.is_some_and(|p| p + 1 == pos) {
            score += SCORE_CONSECUTIVE_CHAR;
        } else {
            score += SCORE_SUBSEQ_CHAR;
        }
        prev_pos = Some(pos);
    }
    Some(score)
}

/// Renders the `Cmd+K` overlay modal with dual-layer optical shadow.
pub fn render_command_palette(palette: &CommandPaletteState, theme: &Theme) -> AnyElement {
    let mut list = div().flex().flex_col().gap(px(2.0)).p(px(6.0));
    if palette.filtered.is_empty() {
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(20.0))
                .text_sm()
                .text_color(theme.text_muted)
                .child("No matching commands. Press Esc to close."),
        );
    } else {
        for (idx, item) in palette.filtered.iter().take(10).enumerate() {
            let Some(command) = palette.catalog.get(item.index) else {
                continue;
            };
            let selected = idx == palette.selected_index;
            let row = zero_shift_row(theme, selected)
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .flex_shrink_0()
                                .child(command.category.label()),
                        )
                        .child(meta_separator(theme))
                        .child(
                            div()
                                .text_sm()
                                .text_color(if selected {
                                    theme.text_primary
                                } else {
                                    theme.text_secondary
                                })
                                .truncate()
                                .child(SharedString::from(command.title.clone())),
                        ),
                )
                .when_some(command.shortcut_hint, |el, hint| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .flex_shrink_0()
                            .child(hint),
                    )
                });
            list = list.child(row);
        }
    }

    let query_display = if palette.query.is_empty() {
        "Type a command or view name (e.g. mitosis, decay, ⌘1..⌘6)…".to_string()
    } else {
        palette.query.clone()
    };

    div()
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_start()
        .pt(px(72.0))
        .bg(theme.bg_canvas.opacity(0.68))
        .child(
            div()
                .w(px(560.0))
                .rounded(px(RADIUS_LG))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border_strong)
                .shadow(theme.shadow_lg.to_vec())
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .px(px(14.0))
                        .py(px(12.0))
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if palette.query.is_empty() {
                                    theme.text_muted
                                } else {
                                    theme.text_primary
                                })
                                .child(SharedString::from(query_display)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(RADIUS_SM))
                                .border_1()
                                .border_color(theme.border_subtle)
                                .text_color(theme.text_muted)
                                .child("ESC"),
                        ),
                )
                .child(list),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_protocol::Channel;

    #[test]
    fn command_palette_fuzzy_matches_english_and_chinese_and_wraps_selection() {
        let state = WorkbenchState::offline_demo(Channel::Stable, "offline");
        let mut pal = CommandPaletteState::new();
        pal.open(&state);
        assert!(pal.filtered.len() >= 14);

        pal.set_query("trigger mitosis");
        assert_eq!(
            pal.selected_action(),
            Some(PaletteAction::TriggerMitosis)
        );
        pal.set_query("field mitosis");
        assert_eq!(
            pal.selected_action(),
            Some(PaletteAction::SwitchView(ActiveView::FieldTopology))
        );

        pal.set_query("记忆 衰减");
        assert_eq!(pal.selected_action(), Some(PaletteAction::MemoryDecay));

        pal.set_query("有丝分裂");
        assert_eq!(
            pal.selected_action(),
            Some(PaletteAction::TriggerMitosis)
        );

        pal.set_query("");
        pal.move_prev();
        assert_eq!(pal.selected_index, pal.filtered.len() - 1);
        pal.move_next();
        assert_eq!(pal.selected_index, 0);

        pal.set_query("zzzz-no-match-999");
        assert!(pal.filtered.is_empty());
        assert_eq!(pal.selected_action(), None);
        pal.move_next(); // must not panic on empty list
    }
}
