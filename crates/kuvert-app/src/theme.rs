//! Tone UI tokens (design/vendor/tone/tone.css), light and dark, plus the
//! Japanese font per platform.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

/// Windows `Yu Gothic UI`, macOS `Hiragino Sans`: Japanese faces, so kanji
/// never fall back to a Simplified Chinese font.
#[cfg(target_os = "macos")]
pub const FONT: &str = "Hiragino Sans";
#[cfg(not(target_os = "macos"))]
pub const FONT: &str = "Yu Gothic UI";
#[cfg(target_os = "macos")]
pub const MONO: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub const MONO: &str = "Consolas";

/// `--tone-text-*` at the 15px UI size.
pub const TEXT_SM: f32 = 13.;
pub const TEXT_CAPTION: f32 = 14.;
pub const TEXT_BASE: f32 = 15.;
pub const TEXT_LG: f32 = 17.;
pub const TEXT_2XL: f32 = 25.;

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Hsla,
    pub surface: Hsla,
    pub subtle: Hsla,
    pub sidebar: Hsla,
    pub popover: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub ink: Hsla,
    pub ink2: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub border: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    pub border_control: Hsla,
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub on_primary: Hsla,
    pub danger: Hsla,
    pub scrim: Hsla,
}

/// `0xRRGGBB` with alpha.
fn c(hex: u32, a: f32) -> Hsla {
    let mut x: Hsla = rgb(hex).into();
    x.a = a;
    x
}

fn light() -> Pal {
    Pal {
        bg: c(0xfafaf9, 1.),
        surface: c(0xffffff, 1.),
        subtle: c(0xf7f7f5, 1.),
        sidebar: c(0xf7f7f5, 1.),
        popover: c(0xffffff, 1.),
        hover: c(0x1a1a17, 0.045),
        selected: c(0x1a1a17, 0.06),
        ink: c(0x1a1a17, 1.),
        ink2: c(0x383733, 1.),
        muted: c(0x504f4a, 1.),
        faint: c(0x63625d, 1.),
        border: c(0xe8e8e3, 1.),
        border_subtle: c(0x1a1a17, 0.055),
        border_strong: c(0xd2d1cb, 1.),
        border_control: c(0x8a8881, 1.),
        primary: c(0x1a1a17, 1.),
        primary_hover: c(0x2e2e2a, 1.),
        on_primary: c(0xfdfdfc, 1.),
        danger: c(0xce2d32, 1.),
        scrim: c(0x111110, 0.24),
    }
}

fn dark() -> Pal {
    Pal {
        bg: c(0x111110, 1.),
        surface: c(0x191918, 1.),
        subtle: c(0x141413, 1.),
        sidebar: c(0x141413, 1.),
        popover: c(0x1e1e1c, 1.),
        hover: c(0xf0f0ec, 0.065),
        selected: c(0xeeeeec, 0.1),
        ink: c(0xf0f0ec, 1.),
        ink2: c(0xd2d0c9, 1.),
        muted: c(0xb3b1a9, 1.),
        faint: c(0x929088, 1.),
        border: c(0x252522, 1.),
        border_subtle: c(0xf0f0ec, 0.06),
        border_strong: c(0x43423d, 1.),
        border_control: c(0x6e6c65, 1.),
        primary: c(0xf0f0ec, 1.),
        primary_hover: c(0xddddd8, 1.),
        on_primary: c(0x111110, 1.),
        danger: c(0xcb3c41, 1.),
        scrim: c(0x000000, 0.58),
    }
}

pub fn pal(is_dark: bool) -> Pal {
    if is_dark { dark() } else { light() }
}

/// Point the component library (text inputs) at the same tokens and font.
pub fn apply(is_dark: bool, cx: &mut App) {
    let mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    let p = pal(is_dark);
    let t = Theme::global_mut(cx);
    t.font_family = FONT.into();
    t.font_size = px(TEXT_BASE);
    t.mono_font_family = MONO.into();
    t.radius = px(10.);
    t.radius_lg = px(16.);
    t.shadow = false;
    let k = &mut t.colors;
    k.background = p.surface;
    k.foreground = p.ink;
    k.muted_foreground = p.faint;
    k.border = p.border_strong;
    k.input = p.border_strong;
    k.ring = p.border_control;
    k.caret = p.ink;
    k.selection = if is_dark {
        c(0xeeeeec, 0.2)
    } else {
        c(0x1a1a17, 0.14)
    };
    k.primary = p.primary;
    k.primary_foreground = p.on_primary;
    k.popover = p.popover;
    k.accent = p.hover;
    k.title_bar = p.sidebar;
    k.title_bar_border = p.border;
}
