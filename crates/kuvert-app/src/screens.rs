//! Sidebar and the four views: queue (list, then one item), audit log,
//! inflow metrics and settings. Everything reads from the core state.

use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::prelude::*;
use gpui_kit::*;
use kuvert_core::time::{fmt_long, fmt_short, hm, wait_text};
use kuvert_core::{
    Body, Command, ConfirmCat, Item, LogState, Mode, Question, Setting, Settings, Sort, SourceId,
    SourceState, State, Tone, View,
};

use crate::app::Kuvert;
use crate::theme::{MONO, Pal, TEXT_2XL, TEXT_BASE, TEXT_CAPTION, TEXT_LG, TEXT_SM};
use crate::ui::{
    Variant, badge, block_title, btn_key, button, icon, icon_button, kbd, section_title, segment,
    segmented, switch,
};

const BAR_H: f32 = 52.;

/// The 52px header bar every view starts with.
fn head(p: &Pal) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .h(px(BAR_H))
        .border_b_1()
        .border_color(p.border)
}

fn head_title(label: &'static str) -> Div {
    div()
        .text_size(px(TEXT_BASE))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

fn meta(p: &Pal, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(TEXT_SM))
        .text_color(p.muted)
        .child(text.into())
}

impl Kuvert {
    fn on(
        &self,
        cmd: Command,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &ClickEvent, window, cx| this.send(cmd.clone(), window, cx))
    }

    /// Create the text inputs the open item shows (they need `&mut`).
    pub(crate) fn prepare_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.core.read(cx);
        if s.view() != View::Queue || s.mode() != Mode::Detail {
            return;
        }
        let Some(it) = s.current().cloned() else {
            return;
        };
        match &it.body {
            Body::Thread { draft, .. } | Body::Mail { draft, .. } => {
                self.draft_input(&it.id, &draft.text, window, cx);
            }
            Body::Clarify { questions } => {
                for (q, question) in questions.iter().enumerate() {
                    if matches!(question, Question::Free { .. }) {
                        self.free_input(&it.id, q, window, cx);
                    }
                }
            }
            _ => {}
        }
    }

    // ---------- sidebar ----------

    pub(crate) fn sidebar(&self, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let s = self.core.read(cx);
        let nav = |id: &'static str,
                   ic: &'static str,
                   label: &'static str,
                   on: bool,
                   count: Option<usize>,
                   alert: bool| {
            let hover = p.hover;
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .px(px(8.))
                .rounded(px(10.))
                .text_size(px(TEXT_CAPTION))
                .cursor_pointer()
                .text_color(if on { p.ink } else { p.ink2 })
                .when(on, |d| d.bg(p.selected).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.hover(move |st| st.bg(hover)))
                .child(icon(ic, 16., if on { p.ink } else { p.muted }))
                .child(div().flex_1().truncate().child(label))
                .when(alert, |d| d.child(icon("alert", 14., p.danger)))
                .children(count.filter(|n| *n > 0).map(|n| {
                    div()
                        .text_size(px(TEXT_SM))
                        .text_color(p.muted)
                        .child(n.to_string())
                }))
        };
        let view = s.view();
        let filter = s.filter();
        let views = [
            (
                View::Queue,
                "nav-queue",
                "queue",
                "キュー",
                Some(s.count(None)),
            ),
            (View::Log, "nav-log", "log", "監査ログ", None),
            (View::Metrics, "nav-metrics", "chart", "流入", None),
            (View::Settings, "nav-settings", "settings", "設定", None),
        ];
        let broken: Vec<SourceId> = s.broken_sources().map(|x| x.id).collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(240.))
            .h_full()
            .gap(px(24.))
            .py(px(12.))
            .px(px(8.))
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(8.))
                    .text_size(px(TEXT_BASE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("kuvert"),
            )
            .child(div().flex().flex_col().gap(px(2.)).children(views.map(
                |(v, id, ic, label, count)| {
                    let on = view == v && (v != View::Queue || filter.is_none());
                    let click = if v == View::Queue {
                        self.on(Command::SetFilter(None), cx)
                    } else {
                        self.on(Command::SetView(v), cx)
                    };
                    nav(id, ic, label, on, count, false).on_click(click)
                },
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .px(px(8.))
                            .pb(px(4.))
                            .text_size(px(TEXT_SM))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.muted)
                            .child("ソース"),
                    )
                    .children(SourceId::ALL.map(|src| {
                        let spec = src.spec();
                        let on = view == View::Queue && filter == Some(src);
                        nav(
                            spec.icon,
                            spec.icon,
                            spec.name,
                            on,
                            Some(s.count(Some(src))),
                            broken.contains(&src),
                        )
                        .on_click(self.on(Command::SetFilter(Some(src)), cx))
                    })),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .child(badge(&p, "サンプル"))
                    .child(div().flex_1())
                    .child(
                        icon_button("theme", &p, if self.dark { "sun" } else { "moon" }).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_theme(cx)),
                        ),
                    )
                    .child(
                        icon_button("keys", &p, "keyboard")
                            .on_click(self.on(Command::ShowKeys, cx)),
                    ),
            )
    }

    // ---------- main ----------

    pub(crate) fn main(&self, cx: &Context<Self>) -> AnyElement {
        let p = self.pal();
        let title = match self.core.read(cx).view() {
            View::Queue => "キュー",
            View::Log => "監査ログ",
            View::Metrics => "流入",
            View::Settings => "設定",
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(head(&p).px(px(32.)).child(head_title(title)))
            .into_any_element()
    }
}
