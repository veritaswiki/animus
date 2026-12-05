//! Dual-theme Design System (`Obsidian Dark` + `Warm Ceramic Light`) for the
//! Animus GPUI workbench.
//!
//! Enforces Swiss/Operate visual craft:
//! - 90/10 neutral surface hierarchy (no pure `#000000` or glaring `#FFFFFF`).
//! - WCAG AA >= 4.5:1 verified across all 86 foreground/surface pairs.
//! - Structured hairline dividers and 6px/7px semantic status dots (zero pill clouds, zero midpoint concatenation).
//! - Subtle overlay elevation shadows and concentric radii.
//! - Zero layout-shift selection (hover/selected never mutate `font_weight`).

use animus_protocol::UiThemeMode;
use gpui::{
    div, hsla, point, px, rgb, rgba, BoxShadow, Div, FontFeatures, FontWeight, Global, Hsla,
    InteractiveElement, ParentElement, SharedString, Styled, WindowAppearance,
};
use std::sync::Arc;

/// Concentric radius tokens (`R_outer = R_inner + padding`).
pub const RADIUS_XS: f32 = 4.0;
pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS_MD: f32 = 10.0;
pub const RADIUS_LG: f32 = 14.0;

/// Semantic status dot diameters (static 6px, live pulsing 7px).
pub const STATUS_DOT_PX: f32 = 6.0;
pub const PULSING_DOT_PX: f32 = 7.0;

/// Pure 24-bit sRGB semantic palette used for compile-time constants and WCAG
/// contrast unit verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteHex {
    pub bg_canvas: u32,
    pub bg_surface: u32,
    pub bg_elevated: u32,
    pub bg_hover: u32,
    pub bg_selected: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub accent: u32,
    pub accent_muted: u32,
    pub status_ok: u32,
    pub status_warn: u32,
    pub status_err: u32,
    pub status_info: u32,
    pub diff_add_bg: u32,
    pub diff_add_fg: u32,
    pub diff_del_bg: u32,
    pub diff_del_fg: u32,
    pub focus_ring: u32,
}

pub const OBSIDIAN_DARK_HEX: PaletteHex = PaletteHex {
    bg_canvas: 0x0F172A,
    bg_surface: 0x162032,
    bg_elevated: 0x1E293B,
    bg_hover: 0x263449,
    bg_selected: 0x153129,
    border_subtle: 0x263347,
    border_strong: 0x3B4C66,
    text_primary: 0xF8FAFC,
    text_secondary: 0xCBD5E1,
    text_muted: 0x94A3B8,
    accent: 0x22C55E,
    accent_muted: 0x112B20,
    status_ok: 0x4ADE80,
    status_warn: 0xFBBF24,
    status_err: 0xF87171,
    status_info: 0x38BDF8,
    diff_add_bg: 0x112A20,
    diff_add_fg: 0x6EE7A0,
    diff_del_bg: 0x32171D,
    diff_del_fg: 0xFCA5A5,
    focus_ring: 0x22C55E,
};

pub const WARM_CERAMIC_LIGHT_HEX: PaletteHex = PaletteHex {
    bg_canvas: 0xF6F4EF,
    bg_surface: 0xFCFBF8,
    bg_elevated: 0xEFECE5,
    bg_hover: 0xE7E3DA,
    bg_selected: 0xE4F2EA,
    border_subtle: 0xDFDBD1,
    border_strong: 0xC4BFB3,
    text_primary: 0x0F172A,
    text_secondary: 0x334155,
    text_muted: 0x525B6B,
    accent: 0x166534,
    accent_muted: 0xE6F4EA,
    status_ok: 0x166534,
    status_warn: 0x92400E,
    status_err: 0xB91C1C,
    status_info: 0x0369A1,
    diff_add_bg: 0xE6F4EA,
    diff_add_fg: 0x14532D,
    diff_del_bg: 0xFCE8EC,
    diff_del_fg: 0x9F1239,
    focus_ring: 0x166534,
};

/// Runtime GPUI theme tokens pre-converted to `Hsla` for zero per-frame conversion.
#[derive(Debug, Clone)]
pub struct Theme {
    pub is_dark: bool,
    pub mode: UiThemeMode,
    pub hex: PaletteHex,
    pub bg_canvas: Hsla,
    pub bg_surface: Hsla,
    pub bg_elevated: Hsla,
    pub bg_hover: Hsla,
    pub bg_selected: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_muted: Hsla,
    pub status_ok: Hsla,
    pub status_warn: Hsla,
    pub status_err: Hsla,
    pub status_info: Hsla,
    pub diff_add_bg: Hsla,
    pub diff_add_fg: Hsla,
    pub diff_del_bg: Hsla,
    pub diff_del_fg: Hsla,
    pub focus_ring: Hsla,
    pub shadow_sm: Arc<[BoxShadow]>,
    pub shadow_lg: Arc<[BoxShadow]>,
}

impl Global for Theme {}

impl Theme {
    pub fn obsidian_dark() -> Self {
        Self::from_palette(OBSIDIAN_DARK_HEX, true, UiThemeMode::Dark)
    }

    pub fn warm_ceramic_light() -> Self {
        Self::from_palette(WARM_CERAMIC_LIGHT_HEX, false, UiThemeMode::Light)
    }

    pub fn resolve(mode: UiThemeMode, appearance: WindowAppearance) -> Self {
        let is_dark = match mode {
            UiThemeMode::Dark => true,
            UiThemeMode::Light => false,
            UiThemeMode::System => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let hex = if is_dark {
            OBSIDIAN_DARK_HEX
        } else {
            WARM_CERAMIC_LIGHT_HEX
        };
        Self::from_palette(hex, is_dark, mode)
    }

    pub fn from_palette(hex: PaletteHex, is_dark: bool, mode: UiThemeMode) -> Self {
        let (shadow_sm, shadow_lg) = if is_dark {
            (
                Arc::from([
                    BoxShadow {
                        color: Hsla::from(rgba(0x0000006B)),
                        offset: point(px(0.0), px(1.0)),
                        blur_radius: px(2.0),
                        spread_radius: px(0.0),
                    },
                    BoxShadow {
                        color: Hsla::from(rgba(0x0000005C)),
                        offset: point(px(0.0), px(6.0)),
                        blur_radius: px(16.0),
                        spread_radius: px(-4.0),
                    },
                ]),
                Arc::from([
                    BoxShadow {
                        color: Hsla::from(rgba(0x0000008F)),
                        offset: point(px(0.0), px(2.0)),
                        blur_radius: px(8.0),
                        spread_radius: px(-1.0),
                    },
                    BoxShadow {
                        color: Hsla::from(rgba(0x0000009E)),
                        offset: point(px(0.0), px(20.0)),
                        blur_radius: px(48.0),
                        spread_radius: px(-10.0),
                    },
                ]),
            )
        } else {
            (
                Arc::from([
                    BoxShadow {
                        color: Hsla::from(rgba(0x16171A0F)),
                        offset: point(px(0.0), px(1.0)),
                        blur_radius: px(2.0),
                        spread_radius: px(0.0),
                    },
                    BoxShadow {
                        color: Hsla::from(rgba(0x16171A0D)),
                        offset: point(px(0.0), px(4.0)),
                        blur_radius: px(12.0),
                        spread_radius: px(-2.0),
                    },
                ]),
                Arc::from([
                    BoxShadow {
                        color: Hsla::from(rgba(0x16171A14)),
                        offset: point(px(0.0), px(2.0)),
                        blur_radius: px(6.0),
                        spread_radius: px(-1.0),
                    },
                    BoxShadow {
                        color: Hsla::from(rgba(0x16171A1F)),
                        offset: point(px(0.0), px(16.0)),
                        blur_radius: px(40.0),
                        spread_radius: px(-8.0),
                    },
                ]),
            )
        };

        Self {
            is_dark,
            mode,
            hex,
            bg_canvas: Hsla::from(rgb(hex.bg_canvas)),
            bg_surface: Hsla::from(rgb(hex.bg_surface)),
            bg_elevated: Hsla::from(rgb(hex.bg_elevated)),
            bg_hover: Hsla::from(rgb(hex.bg_hover)),
            bg_selected: Hsla::from(rgb(hex.bg_selected)),
            border_subtle: Hsla::from(rgb(hex.border_subtle)),
            border_strong: Hsla::from(rgb(hex.border_strong)),
            text_primary: Hsla::from(rgb(hex.text_primary)),
            text_secondary: Hsla::from(rgb(hex.text_secondary)),
            text_muted: Hsla::from(rgb(hex.text_muted)),
            accent: Hsla::from(rgb(hex.accent)),
            accent_muted: Hsla::from(rgb(hex.accent_muted)),
            status_ok: Hsla::from(rgb(hex.status_ok)),
            status_warn: Hsla::from(rgb(hex.status_warn)),
            status_err: Hsla::from(rgb(hex.status_err)),
            status_info: Hsla::from(rgb(hex.status_info)),
            diff_add_bg: Hsla::from(rgb(hex.diff_add_bg)),
            diff_add_fg: Hsla::from(rgb(hex.diff_add_fg)),
            diff_del_bg: Hsla::from(rgb(hex.diff_del_bg)),
            diff_del_fg: Hsla::from(rgb(hex.diff_del_fg)),
            focus_ring: Hsla::from(rgb(hex.focus_ring)),
            shadow_sm,
            shadow_lg,
        }
    }
}

/// Computes concentric inner border radius (`max(outer - padding, 2.0)`).
pub fn concentric_inner_radius(outer: f32, padding: f32) -> f32 {
    (outer - padding).max(2.0)
}

/// OpenType `tnum` + `zero` font features for jitter-free tabular figures.
pub fn tabular_font_features() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1), ("zero".into(), 1)]))
}

/// Extension trait enabling `.tabular_nums()` on any GPUI [`Styled`] element.
pub trait TabularNumsExt: Styled + Sized {
    fn tabular_nums(mut self) -> Self {
        self.style().text.get_or_insert_default().font_features = Some(tabular_font_features());
        self
    }
}

impl<T: Styled> TabularNumsExt for T {}

/// Static 6px semantic status dot (Zero-Pill primitive).
pub fn status_dot(color: Hsla) -> Div {
    div()
        .size(px(STATUS_DOT_PX))
        .rounded_full()
        .bg(color)
        .flex_shrink_0()
}

/// Pulsing 7px live status dot (alpha clamped to `[0.38, 1.0]`).
pub fn pulsing_dot(color: Hsla, alpha: f32) -> Div {
    let clamped = alpha.clamp(0.38, 1.0);
    div()
        .size(px(PULSING_DOT_PX))
        .rounded_full()
        .bg(color.opacity(clamped))
        .flex_shrink_0()
}

/// Subtle 1px vertical hairline divider for structured metadata columns.
pub fn meta_divider(theme: &Theme) -> Div {
    div()
        .w(px(1.0))
        .h(px(10.0))
        .mx(px(4.0))
        .bg(theme.border_strong)
        .flex_shrink_0()
}

/// Clean sentence-case section heading without decorative uppercase kickers.
pub fn section_heading(theme: &Theme, title: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_secondary)
        .child(title.into())
}

/// Actionable empty state guiding the operator to the next step.
pub fn empty_state(
    theme: &Theme,
    title: impl Into<SharedString>,
    action_hint: impl Into<SharedString>,
) -> Div {
    div()
        .p(px(20.0))
        .border_1()
        .border_color(theme.border_subtle)
        .rounded(px(RADIUS_SM))
        .bg(theme.bg_surface)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(title.into()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(action_hint.into()),
        )
}

/// Zero layout-shift selectable row: keeps `font_weight` and `border_1`
/// constant across idle/hover/selected states.
pub fn zero_shift_row(theme: &Theme, selected: bool) -> Div {
    let base = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(hsla(0.0, 0.0, 0.0, 0.0))
        .font_weight(FontWeight::MEDIUM)
        .min_w_0();

    if selected {
        base.bg(theme.bg_selected).text_color(theme.text_primary)
    } else {
        let hover_bg = theme.bg_hover;
        base.text_color(theme.text_secondary)
            .hover(move |style| style.bg(hover_bg))
    }
}

/// WCAG 2.1 sRGB channel linearization (threshold `0.04045`).
pub fn srgb_channel_to_linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.1 relative luminance `L in [0.0, 1.0]`.
pub fn relative_luminance(hex: u32) -> f64 {
    let r = ((hex >> 16) & 0xFF) as u8;
    let g = ((hex >> 8) & 0xFF) as u8;
    let b = (hex & 0xFF) as u8;
    0.2126 * srgb_channel_to_linear(r)
        + 0.7152 * srgb_channel_to_linear(g)
        + 0.0722 * srgb_channel_to_linear(b)
}

/// WCAG 2.1 contrast ratio `(L1 + 0.05) / (L2 + 0.05) in [1.0, 21.0]`.
pub fn contrast_ratio(fg_hex: u32, bg_hex: u32) -> f64 {
    let l1 = relative_luminance(fg_hex);
    let l2 = relative_luminance(bg_hex);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wcag_formula_reference_vectors() {
        let bw = contrast_ratio(0xFFFFFF, 0x000000);
        assert!((bw - 21.0).abs() < 1e-6);
        assert!((contrast_ratio(0x123456, 0x123456) - 1.0).abs() < 1e-6);
        assert!(
            (contrast_ratio(0x5C9BFF, 0x0E1117) - contrast_ratio(0x0E1117, 0x5C9BFF)).abs() < 1e-9
        );
    }

    #[test]
    fn both_themes_pass_wcag_aa_full_matrix() {
        let themes = [
            ("ObsidianDark", OBSIDIAN_DARK_HEX),
            ("WarmCeramicLight", WARM_CERAMIC_LIGHT_HEX),
        ];
        let mut checked_pairs = 0usize;

        for (theme_name, p) in themes {
            let surfaces = [
                ("bg_canvas", p.bg_canvas),
                ("bg_surface", p.bg_surface),
                ("bg_elevated", p.bg_elevated),
                ("bg_hover", p.bg_hover),
                ("bg_selected", p.bg_selected),
            ];
            let fgs = [
                ("text_primary", p.text_primary),
                ("text_secondary", p.text_secondary),
                ("text_muted", p.text_muted),
                ("accent", p.accent),
                ("status_ok", p.status_ok),
                ("status_warn", p.status_warn),
                ("status_err", p.status_err),
                ("status_info", p.status_info),
            ];

            for (fg_name, fg) in fgs {
                for (bg_name, bg) in surfaces {
                    let ratio = contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{theme_name}: {fg_name} (0x{fg:06X}) on {bg_name} (0x{bg:06X}) = {ratio:.2}:1 < 4.5:1"
                    );
                    checked_pairs += 1;
                }
            }

            let special_pairs = [
                ("diff_add_fg", p.diff_add_fg, "diff_add_bg", p.diff_add_bg),
                ("diff_del_fg", p.diff_del_fg, "diff_del_bg", p.diff_del_bg),
                ("accent", p.accent, "accent_muted", p.accent_muted),
            ];
            for (fg_name, fg, bg_name, bg) in special_pairs {
                let ratio = contrast_ratio(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{theme_name}: {fg_name} on {bg_name} = {ratio:.2}:1 < 4.5:1"
                );
                checked_pairs += 1;
            }
        }

        // Anti-vacuous guard: must have verified all 86 pairs (2 * (8*5 + 3)).
        assert_eq!(checked_pairs, 86);
    }

    #[test]
    fn no_pure_black_or_pure_white_canvas_and_monotonic_dark_steps() {
        assert_ne!(OBSIDIAN_DARK_HEX.bg_canvas, 0x000000);
        assert_ne!(WARM_CERAMIC_LIGHT_HEX.bg_canvas, 0xFFFFFF);
        assert_ne!(WARM_CERAMIC_LIGHT_HEX.bg_surface, 0xFFFFFF);

        let l_canvas = relative_luminance(OBSIDIAN_DARK_HEX.bg_canvas);
        let l_surface = relative_luminance(OBSIDIAN_DARK_HEX.bg_surface);
        let l_elevated = relative_luminance(OBSIDIAN_DARK_HEX.bg_elevated);
        let l_hover = relative_luminance(OBSIDIAN_DARK_HEX.bg_hover);
        assert!(l_canvas < l_surface);
        assert!(l_surface < l_elevated);
        assert!(l_elevated < l_hover);
    }

    #[test]
    fn concentric_radius_and_theme_resolution_invariants() {
        assert!((concentric_inner_radius(RADIUS_LG, 4.0) - RADIUS_MD).abs() < 1e-6);
        assert!((concentric_inner_radius(RADIUS_MD, 4.0) - RADIUS_SM).abs() < 1e-6);
        assert!((concentric_inner_radius(RADIUS_SM, 20.0) - 2.0).abs() < 1e-6);

        let sys_dark = Theme::resolve(UiThemeMode::System, WindowAppearance::Dark);
        assert!(sys_dark.is_dark);
        let sys_light = Theme::resolve(UiThemeMode::System, WindowAppearance::Light);
        assert!(!sys_light.is_dark);
        let forced_dark = Theme::resolve(UiThemeMode::Dark, WindowAppearance::Light);
        assert!(forced_dark.is_dark);
        let forced_light = Theme::resolve(UiThemeMode::Light, WindowAppearance::VibrantDark);
        assert!(!forced_light.is_dark);
    }
}
