//! Small Tone-styled building blocks: icons, buttons, keycaps, badges,
//! segmented controls, the switch and Markdown text.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::icons;
use crate::theme::{MONO, Pal, TEXT_BASE, TEXT_CAPTION, TEXT_LG, TEXT_SM};

/// Untrusted Markdown (an agent's report, an issue or comment body) as rich
/// text in the Tone look. Images never load, so showing a body never makes
/// kuvert fetch a URL; a link opens only when it is clicked.
pub fn markdown(id: impl Into<ElementId>, text: &str, p: &Pal, is_dark: bool) -> TextView {
    let mut code_block = StyleRefinement::default()
        .pl(px(12.))
        // Room for the language label in the top-right corner.
        .pr(px(44.))
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
        .font_family(MONO)
        .text_size(px(TEXT_SM));
    code_block.overflow.x = Some(Overflow::Scroll);
    let mut table = StyleRefinement::default()
        .rounded(px(8.))
        .border_color(p.border)
        .bg(p.surface);
    table.overflow.x = Some(Overflow::Scroll);
    let style = TextViewStyle {
        paragraph_gap: rems(0.75),
        heading_font_size: Some(Arc::new(|level, _| match level {
            1 => px(20.),
            2 => px(TEXT_LG),
            _ => px(TEXT_BASE),
        })),
        highlight_theme: if is_dark {
            HighlightTheme::default_dark()
        } else {
            HighlightTheme::default_light()
        },
        code_block,
        table,
        table_cell: StyleRefinement::default().px(px(10.)).py(px(6.)),
        inline_code: HighlightStyle {
            background_color: Some(p.selected),
            ..Default::default()
        },
        is_dark,
        ..Default::default()
    };
    TextView::markdown(id, text.to_string())
        .style(style)
        .selectable(true)
        .image_source(|_| ImageSource::from(PathBuf::new()))
        .text_size(px(TEXT_BASE))
        .line_height(relative(1.65))
        .text_color(p.ink)
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(icons::path(name))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Variant {
    Primary,
    Secondary,
    Ghost,
}

/// `.tone-btn` at `data-size="sm"`: 32px high, caption text, 10px radius.
pub fn button(
    id: impl Into<ElementId>,
    p: &Pal,
    variant: Variant,
    disabled: bool,
) -> Stateful<Div> {
    let (bg, fg, border, hover) = match variant {
        Variant::Primary => (p.primary, p.on_primary, p.primary, p.primary_hover),
        Variant::Secondary => (p.surface, p.ink, p.border_strong, p.subtle),
        Variant::Ghost => (transparent_black(), p.ink2, transparent_black(), p.hover),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(32.))
        .px(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(move |s| s.bg(hover))
        })
}

/// Square ghost button holding one icon (`data-size="icon-sm"`).
pub fn icon_button(id: impl Into<ElementId>, p: &Pal, name: &str) -> Stateful<Div> {
    let hover = p.hover;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(name, 16., p.ink2))
}

/// The key letter inside a button: inherits the button colour at 60%.
pub fn btn_key(k: char, color: Hsla) -> Div {
    div()
        .ml(px(2.))
        .text_size(px(TEXT_SM))
        .font_weight(FontWeight::NORMAL)
        .text_color(color.opacity(0.6))
        .child(k.to_ascii_uppercase().to_string())
}

/// `.tone-kbd` keycap.
pub fn kbd(p: &Pal, label: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(20.))
        .h(px(20.))
        .px(px(5.))
        .rounded(px(6.))
        .border_1()
        .border_color(p.border_strong)
        .bg(p.surface)
        .text_size(px(12.))
        .text_color(p.ink2)
        .child(label.into())
}

/// `.tone-badge[data-tone=neutral]`.
pub fn badge(p: &Pal, label: &'static str) -> Div {
    div()
        .flex_none()
        .px(px(8.))
        .h(px(22.))
        .flex()
        .items_center()
        .rounded(px(9999.))
        .bg(p.selected)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.ink2)
        .child(label)
}

/// `.tone-segmented`: a row of mutually exclusive options.
pub fn segmented(p: &Pal) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(10.))
        .bg(p.selected)
}

pub fn segment(
    id: impl Into<ElementId>,
    p: &Pal,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    let hover = p.hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(28.))
        .px(px(12.))
        .rounded(px(8.))
        .text_size(px(TEXT_SM))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .when(on, |d| {
            d.bg(p.surface)
                .text_color(p.ink)
                .border_1()
                .border_color(p.border)
        })
        .when(!on, |d| d.text_color(p.muted).hover(move |s| s.bg(hover)))
        .child(label.into())
}

/// `.tone-switch`.
pub fn switch(id: impl Into<ElementId>, p: &Pal, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .rounded(px(9999.))
        .cursor_pointer()
        .bg(if on { p.primary } else { p.border_strong })
        .when(on, |d| d.justify_end())
        .child(
            div()
                .size(px(16.))
                .rounded(px(9999.))
                .bg(if on { p.on_primary } else { p.surface }),
        )
}

/// A block heading inside the detail (`.block__title`).
pub fn block_title(p: &Pal, label: &'static str) -> Div {
    div()
        .text_size(px(TEXT_SM))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.muted)
        .child(label)
}

/// Section heading on a page.
pub fn section_title(p: &Pal, label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(crate::theme::TEXT_BASE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.ink)
        .child(label.into())
}
