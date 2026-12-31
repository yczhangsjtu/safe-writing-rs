use gpui::{App, Hsla, SharedString};
use gpui_kit::component::theme::{Theme, ThemeColor, ThemeMode};

pub const FONT_FAMILY: &str = "LXGW WenKai GB";

pub fn is_dark_theme(theme_name: &str) -> bool {
    !theme_name.eq_ignore_ascii_case("light")
}

pub fn apply_theme(theme_name: &str, cx: &mut App) {
    let mode = if is_dark_theme(theme_name) {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = SharedString::from(FONT_FAMILY);
}

pub fn colors(cx: &App) -> ThemeColor {
    Theme::global(cx).colors
}

pub fn rgba_hex(hex: u32) -> Hsla {
    gpui::rgb(hex).into()
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg_primary: Hsla,
    pub bg_card: Hsla,
    pub bg_modal: Hsla,
    pub text_primary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub hover_bg: Hsla,
    pub selected_bg: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub border_faint: Hsla,
}

fn with_alpha(hex: u32, a: f32) -> Hsla {
    let mut h: Hsla = gpui::rgb(hex).into();
    h.a = a;
    h
}

/// Matches the original Tauri `src/styles/global.css` Obsidian-inspired variables.
pub fn palette(cx: &App) -> Palette {
    let dark = matches!(Theme::global(cx).mode, ThemeMode::Dark);
    if dark {
        Palette {
            bg_primary: gpui::rgb(0x0d0d0d).into(),
            bg_card: gpui::rgb(0x1a1a1a).into(),
            bg_modal: gpui::rgb(0x282828).into(),
            text_primary: gpui::rgb(0xe0e0e0).into(),
            text_muted: gpui::rgb(0x909090).into(),
            accent: gpui::rgb(0xa78bfa).into(),
            accent_text: gpui::rgb(0x1e1e1e).into(),
            hover_bg: with_alpha(0xffffff, 0.05),
            selected_bg: with_alpha(0xa78bfa, 0.18),
            danger: gpui::rgb(0xf87171).into(),
            success: gpui::rgb(0x4ade80).into(),
            border_faint: with_alpha(0xffffff, 0.06),
        }
    } else {
        Palette {
            bg_primary: gpui::rgb(0xf5f5f5).into(),
            bg_card: gpui::rgb(0xffffff).into(),
            bg_modal: gpui::rgb(0xffffff).into(),
            text_primary: gpui::rgb(0x1e1e1e).into(),
            text_muted: gpui::rgb(0x6b6b6b).into(),
            accent: gpui::rgb(0x7c3aed).into(),
            accent_text: gpui::rgb(0xffffff).into(),
            hover_bg: with_alpha(0x000000, 0.04),
            selected_bg: with_alpha(0x7c3aed, 0.12),
            danger: gpui::rgb(0xdc2626).into(),
            success: gpui::rgb(0x16a34a).into(),
            border_faint: with_alpha(0x000000, 0.06),
        }
    }
}
