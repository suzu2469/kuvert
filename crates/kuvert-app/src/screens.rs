//! Sidebar and the four views: queue (list, then one item), audit log,
//! inflow metrics and settings. Everything reads from the session.

use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::prelude::*;
use gpui_kit::*;
use kuvert_core::display::{
    Button, InflowPage, Tone, auth_problem_text, button_label, button_text, buttons,
    confirm_category_label, edit_count, is_ready, key_for, reflection_text, share_text,
    source_text, verb,
};
use kuvert_core::domain::queue::{
    ActionKind, ConfirmCategory, Connection, EntryState, Item, ItemBody, Question, QuestionAnswer,
    ReactionPick, SlackReaction, Source, UnconfirmedDraft, actions_for, unanswered_count,
};
use kuvert_core::domain::simple_types::{Grace, Timestamp};
use kuvert_core::domain::visible_items::Sort;
use kuvert_core::session::{Mode, View};

use crate::app::{Core, system_now};
use crate::live::recommended;
use kuvert_core::domain::queue::Reflection;
use kuvert_runtime::runtime::HermesState;

/// The "now" relative times are written against: the sample's fixed now, or the clock.
fn shown_now(s: &Core) -> Timestamp {
    s.sample_now().unwrap_or_else(system_now)
}
use kuvert_core::time::{fmt_long, fmt_short, hm, wait_text};

use crate::app::{Kuvert, Msg};
use crate::theme::{MONO, Pal, TEXT_2XL, TEXT_BASE, TEXT_CAPTION, TEXT_LG, TEXT_SM};
use crate::ui::{
    Variant, badge, block_title, btn_key, button, icon, icon_button, kbd, markdown, section_title,
    segment, segmented, switch,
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

fn ms(t: Timestamp) -> u64 {
    t.millis()
}

impl Kuvert {
    pub(crate) fn on(
        &self,
        msg: Msg,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &ClickEvent, window, cx| this.send(msg.clone(), window, cx))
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
        match it.body() {
            ItemBody::Thread { draft, .. }
            | ItemBody::Mail { draft, .. }
            | ItemBody::TurnEnded { draft, .. }
            | ItemBody::AgentStopped { draft, .. } => {
                if !self.drafts.contains_key(it.id()) {
                    let text = self.initial_draft(it.id(), draft.text(), draft.original(), cx);
                    if text != draft.text() {
                        // The proposal's text becomes the draft (still editable).
                        self.core.update(cx, |s, _| s.edit_draft(text.clone()));
                    }
                    self.draft_input(it.id(), &text, window, cx);
                }
            }
            ItemBody::Clarify { questions } => {
                for (q, question) in questions.iter().enumerate() {
                    if matches!(question, Question::Free { .. }) {
                        self.free_input(it.id(), q, window, cx);
                    }
                }
            }
            _ => {}
        }
    }

    // ---------- sidebar ----------

    pub(crate) fn sidebar(&self, cx: &Context<Self>) -> Div {
        let p = self.pal();
        // Live: only the sources kuvert reads now (Hermes, Linear).
        let sample = self.core.read(cx).sample_now().is_some();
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
        let broken = s.broken_sources();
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
                        self.on(Msg::SetFilter(None), cx)
                    } else {
                        self.on(Msg::SetView(v), cx)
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
                    .children(
                        Source::ALL
                            .into_iter()
                            .filter(|&src| sample || matches!(src, Source::Hermes | Source::Linear))
                            .map(|src| {
                                let text = source_text(src);
                                let on = view == View::Queue && filter == Some(src);
                                nav(
                                    text.icon,
                                    text.icon,
                                    text.name,
                                    on,
                                    Some(s.count(Some(src))),
                                    broken.contains(&src),
                                )
                                .on_click(self.on(Msg::SetFilter(Some(src)), cx))
                            }),
                    ),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .when(sample, |d| d.child(badge(&p, "サンプル")))
                    .child(div().flex_1())
                    .child(
                        icon_button("theme", &p, if self.dark { "sun" } else { "moon" }).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_theme(cx)),
                        ),
                    )
                    .child(
                        icon_button("keys", &p, "keyboard").on_click(self.on(Msg::ShowKeys, cx)),
                    ),
            )
    }

    // ---------- main ----------

    pub(crate) fn main(&self, cx: &Context<Self>) -> AnyElement {
        let s = self.core.read(cx);
        let page = match (s.view(), s.mode()) {
            (View::Queue, Mode::Detail) if s.current().is_some() => {
                self.detail(s, cx).into_any_element()
            }
            (View::Queue, _) => self.list(s, cx).into_any_element(),
            (View::Log, _) => self.log_page(s, cx).into_any_element(),
            (View::Metrics, _) => self.metrics_page(s).into_any_element(),
            (View::Settings, _) => self.settings_page(s, cx).into_any_element(),
        };
        let banner = (s.view() == View::Queue)
            .then(|| self.failed_banner(cx))
            .flatten();
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(banner)
            .child(div().flex_1().min_h(px(0.)).child(page))
            .into_any_element()
    }

    // ---------- queue: list ----------

    fn list(&self, s: &Core, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let xs = s.visible();
        let sel = s.selected().cloned();
        let sort = s.sort();
        let sorts = [
            (Sort::HermesFirst, "Hermes 優先"),
            (Sort::Newest, "新しい順"),
            (Sort::Oldest, "古い順"),
            (Sort::BySource, "ソース別"),
        ];
        let now = ms(shown_now(s));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut last = None;
        for it in &xs {
            if sort == Sort::BySource && last != Some(it.source()) {
                last = Some(it.source());
                rows.push(
                    div()
                        .px(px(12.))
                        .pt(px(12.))
                        .pb(px(4.))
                        .text_size(px(TEXT_SM))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.muted)
                        .child(source_text(it.source()).name)
                        .into_any_element(),
                );
            }
            rows.push(
                self.row(it, sel.as_ref() == Some(it.id()), now, cx)
                    .into_any_element(),
            );
        }
        let empty = xs.is_empty().then(|| {
            if s.db().queue().is_empty() {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .py(px(40.))
                    .child(icon("done", 24., p.muted))
                    .child(
                        div()
                            .text_size(px(TEXT_LG))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("受信箱ゼロ"),
                    )
                    .when(s.processed() > 0, |d| {
                        d.child(meta(
                            &p,
                            format!("{} 件を処理 · {}", s.processed(), hm(ms(self.now(cx)))),
                        ))
                    })
            } else {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .py(px(40.))
                    .child(meta(&p, "一致する項目はありません"))
                    .child(
                        button("reset-filter", &p, Variant::Secondary, false)
                            .child("絞り込みを解除")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, w, cx| this.reset_filter(w, cx)),
                            ),
                    )
            }
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                head(&p)
                    .pl(px(24.))
                    .pr(px(16.))
                    .child(head_title("キュー"))
                    .child(meta(&p, xs.len().to_string()))
                    .child(div().flex_1())
                    .child(
                        div().w(px(256.)).child(
                            Input::new(&self.search)
                                .prefix(icon("search", 16., p.faint))
                                .suffix(kbd(&p, "/")),
                        ),
                    )
                    .child(segmented(&p).children(sorts.map(|(k, label)| {
                        segment(label, &p, label, sort == k).on_click(self.on(Msg::SetSort(k), cx))
                    }))),
            )
            .child(
                div()
                    .id("list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .children(s.banners().into_iter().map(|src| {
                        let (since, error) = match s.db().sources().get(src) {
                            Connection::NeedsReauth(o) => {
                                (ms(o.since), auth_problem_text(&o.problem))
                            }
                            Connection::Connected => (0, String::new()),
                        };
                        let text = source_text(src);
                        div()
                            .mx(px(16.))
                            .mt(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.surface)
                            .child(icon("alert", 16., p.danger))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .flex_wrap()
                                    .items_baseline()
                                    .gap_x(px(12.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(format!("{} から取得できません", text.name)),
                                    )
                                    .child(meta(&p, format!("{} から · {}", hm(since), error))),
                            )
                            .child(
                                button(
                                    SharedString::from(format!("reconnect-{}", text.icon)),
                                    &p,
                                    Variant::Secondary,
                                    false,
                                )
                                .child("再接続")
                                .on_click(self.on(Msg::Reconnect(src), cx)),
                            )
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .px(px(12.))
                            .pt(px(8.))
                            .pb(px(24.))
                            .children(rows),
                    )
                    .children(empty),
            )
    }

    fn row(&self, it: &Item, selected: bool, now: u64, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.pal();
        let hover = p.hover;
        let n = it.notice();
        div()
            .id(SharedString::from(it.id().as_str().to_string()))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .px(px(12.))
            .rounded(px(10.))
            .when(selected, |d| d.bg(p.selected))
            .when(!selected, |d| d.hover(move |st| st.bg(hover)))
            .on_click(self.on(Msg::Open(it.id().clone()), cx))
            .child(icon(
                source_text(it.source()).icon,
                16.,
                if selected { p.ink } else { p.muted },
            ))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_baseline()
                    .gap(px(12.))
                    .child(
                        div()
                            .max_w(relative(0.7))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(n.title.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(96.))
                            .truncate()
                            .text_size(px(TEXT_SM))
                            .text_color(p.muted)
                            .child(format!("{} · {}", n.reason, n.reference)),
                    ),
            )
            .children(it.skipped().then(|| badge(&p, "後回し")))
            .child(
                div()
                    .flex_none()
                    .text_size(px(TEXT_SM))
                    .text_color(p.muted)
                    .child(fmt_short(ms(it.received_at()), now)),
            )
    }

    // ---------- queue: one item ----------

    fn detail(&self, s: &Core, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let Some(it) = s.current() else {
            return div();
        };
        let now = ms(shown_now(s));
        let (i, n) = s.position().unwrap_or((1, 1));
        let src = source_text(it.source());
        let mut crumbs = vec![src.name.to_string()];
        crumbs.extend(it.notice().crumbs.iter().cloned());
        let last = crumbs.len() - 1;
        let crumb_row = div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .gap(px(6.))
            .ml(px(4.))
            .text_size(px(TEXT_CAPTION))
            .text_color(p.muted)
            .children(crumbs.into_iter().enumerate().flat_map(|(k, c)| {
                let sep = (k > 0).then(|| icon("right", 12., p.faint).into_any_element());
                let text = div()
                    .whitespace_nowrap()
                    .when(k == last, |d| d.text_color(p.ink2).truncate())
                    .child(c)
                    .into_any_element();
                sep.into_iter().chain([text])
            }));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                head(&p)
                    .gap(px(4.))
                    .pl(px(12.))
                    .pr(px(16.))
                    .child(icon_button("back", &p, "left").on_click(self.on(Msg::Back, cx)))
                    .child(crumb_row)
                    .child(meta(&p, format!("{i} / {n}")).mr(px(4.)))
                    .child(icon_button("prev", &p, "up").on_click(self.on(Msg::Step(-1), cx)))
                    .child(icon_button("next", &p, "down").on_click(self.on(Msg::Step(1), cx))),
            )
            .child(
                div()
                    .id("detail-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(40.))
                            .max_w(px(1216.))
                            .px(px(32.))
                            .pt(px(32.))
                            .pb(px(48.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(24.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(12.))
                                            .child(
                                                div()
                                                    .text_size(px(TEXT_2XL))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .line_height(relative(1.38))
                                                    .child(it.notice().title.clone()),
                                            )
                                            .child(self.why_now(it, now))
                                            .child(self.actions(s, it, cx)),
                                    )
                                    .children(self.proposal_block(s, it, cx))
                                    .children(self.body(it, now, cx)),
                            )
                            .child(self.props(it, now)),
                    ),
            )
    }

    /// The why-now line under the title: the item's own short reason as data,
    /// then the wait, wrapping as one line of text.
    fn why_now(&self, it: &Item, now: u64) -> Div {
        let p = self.pal();
        let src = source_text(it.source());
        // One line of data: a stored multi-line `why` (older Hermes items) folds into it.
        let why = it
            .notice()
            .why
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let wait = wait_text(ms(it.received_at()), now);
        let (line, wait_from) = if why.is_empty() {
            (wait, 0)
        } else {
            (format!("{why} · {wait}"), why.len())
        };
        let end = line.len();
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .child(icon(src.icon, 16., p.ink)),
            )
            .child(div().flex_1().min_w(px(0.)).line_height(px(24.)).child(
                StyledText::new(line).with_highlights([(
                    wait_from..end,
                    HighlightStyle {
                        color: Some(p.muted),
                        ..Default::default()
                    },
                )]),
            ))
    }

    fn actions(&self, s: &Core, it: &Item, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let mut main: Vec<AnyElement> = Vec::new();
        let mut tail: Vec<AnyElement> = Vec::new();
        let recommended = recommended(s, it);
        for (k, b) in buttons(it).into_iter().enumerate() {
            let text = button_text(b);
            let external = b == Button::Open;
            let primary = match recommended {
                Some(kind) => b == Button::Act(kind),
                None => k == 0,
            };
            let variant = if external || text.quiet {
                Variant::Ghost
            } else if primary {
                Variant::Primary
            } else {
                Variant::Secondary
            };
            let fg = match variant {
                Variant::Primary => p.on_primary,
                Variant::Secondary => p.ink,
                Variant::Ghost => p.ink2,
            };
            let disabled = !is_ready(it, b);
            let el = button(
                SharedString::from(format!("btn-{b:?}")),
                &p,
                variant,
                disabled,
            )
            .children(text.icon.map(|ic| icon(ic, 16., fg)))
            .child(button_label(it, b))
            .children(key_for(it, b).map(|c| btn_key(c, fg)))
            .when(!disabled, |el| el.on_click(self.on(Msg::Press(b), cx)))
            .into_any_element();
            if external {
                tail.push(el);
            } else if text.quiet {
                tail.insert(0, el);
            } else {
                main.push(el);
            }
        }
        if !it.questions().is_empty() {
            let left = unanswered_count(it);
            main.insert(
                1.min(main.len()),
                meta(
                    &p,
                    if left > 0 {
                        format!("未回答 {left}")
                    } else {
                        String::new()
                    },
                )
                .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .pt(px(4.))
            .children(main)
            .when(!tail.is_empty(), |d| d.child(div().flex_1()).children(tail))
    }

    /// The 4 reactions (C4); the picked one is selected. Slack names never leave this set.
    fn reaction_picker(&self, it: &Item, cx: &Context<Self>) -> AnyElement {
        let p = self.pal();
        let picked = match it.reaction() {
            ReactionPick::ReactionPicked(name) => Some(name.clone()),
            ReactionPick::NoReactionPicked => None,
        };
        div()
            .flex()
            .gap(px(8.))
            .children(SlackReaction::ALL.into_iter().map(|r| {
                let on = picked.as_deref() == Some(r.name());
                let hover = p.hover;
                div()
                    .id(SharedString::from(format!("reaction-{}", r.name())))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(40.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if on { p.primary } else { p.border_control })
                    .cursor_pointer()
                    .text_size(px(18.))
                    .when(on, |d| d.bg(p.selected))
                    .when(!on, |d| d.hover(move |st| st.bg(hover)))
                    .on_click(self.on(Msg::PickReaction(r.name()), cx))
                    .child(r.emoji())
            }))
            .into_any_element()
    }

    /// The draft block under a thread, a mail, a turn report or a stop: title, badge, edit count, field.
    fn draft_block(&self, it: &Item, draft: &UnconfirmedDraft, title: &'static str) -> AnyElement {
        let p = self.pal();
        let edits = edit_count(draft);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(block_title(&p, title))
                    .child(badge(&p, "下書き"))
                    .child(div().flex_1())
                    .child(meta(
                        &p,
                        if edits > 0 {
                            format!("編集 {edits} 文字")
                        } else {
                            "未編集".to_string()
                        },
                    )),
            )
            .children(self.drafts.get(it.id()).map(Textarea::new))
            .into_any_element()
    }

    fn body(&self, it: &Item, now: u64, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = self.pal();
        let block = |title: &'static str, content: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(block_title(&p, title))
                .child(content)
                .into_any_element()
        };
        let quote = |text: &str| {
            div()
                .p(px(16.))
                .rounded(px(10.))
                .bg(p.subtle)
                .line_height(relative(1.65))
                .child(text.to_string())
                .into_any_element()
        };
        // Agents' reports and GitHub/Linear bodies arrive as Markdown; mail and chat stay plain.
        let markdown_source = matches!(
            it.source(),
            Source::Hermes | Source::ClaudeCode | Source::GitHub | Source::Linear
        );
        let rich = |key: &str, text: &str| {
            if !markdown_source {
                return quote(text);
            }
            let id = SharedString::from(format!("md-{key}-{}", it.id().as_str()));
            div()
                .min_w(px(0.))
                .p(px(16.))
                .rounded(px(10.))
                .bg(p.subtle)
                .child(markdown(id, text, &p, self.dark))
                .into_any_element()
        };
        let list_row = || {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(32.))
                .text_size(px(TEXT_CAPTION))
        };
        let mut out = Vec::new();
        match it.body() {
            ItemBody::Permission { message, command } => {
                out.push(
                    div()
                        .line_height(relative(1.65))
                        .child(message.for_display().to_string())
                        .into_any_element(),
                );
                out.push(block(
                    "実行するコマンド",
                    div()
                        .px(px(16.))
                        .py(px(12.))
                        .rounded(px(10.))
                        .bg(p.subtle)
                        .font_family(MONO)
                        .text_size(px(TEXT_CAPTION))
                        .child(command.for_display().to_string())
                        .into_any_element(),
                ));
            }
            ItemBody::Review { body, files } => {
                out.push(block("本文", rich("review", body.for_display())));
                out.push(block(
                    "変更したファイル",
                    div()
                        .flex()
                        .flex_col()
                        .children(files.iter().map(|f| {
                            list_row()
                                .font_family(MONO)
                                .text_color(p.ink2)
                                .child(f.clone())
                        }))
                        .into_any_element(),
                ));
            }
            ItemBody::Issue { body, .. } | ItemBody::MergeReady { body } => {
                if !body.for_display().trim().is_empty() {
                    out.push(block("本文", rich("body", body.for_display())))
                }
            }
            ItemBody::Ci {
                checks,
                more_passed,
            } => {
                out.push(block(
                    "チェック",
                    div()
                        .flex()
                        .flex_col()
                        .children(checks.iter().map(|c| {
                            list_row()
                                .child(icon(
                                    if c.passed { "check" } else { "x" },
                                    16.,
                                    if c.passed { p.muted } else { p.danger },
                                ))
                                .child(c.name.clone())
                                .children(
                                    c.note.clone().map(|n| div().text_color(p.muted).child(n)),
                                )
                        }))
                        .when(*more_passed > 0, |d| {
                            d.child(
                                list_row()
                                    .text_color(p.muted)
                                    .child(icon("check", 16., p.muted))
                                    .child(format!("ほか {more_passed} 件成功")),
                            )
                        })
                        .into_any_element(),
                ));
            }
            ItemBody::Bundle { threads } => {
                out.push(block(
                    "スレッド",
                    div()
                        .flex()
                        .flex_col()
                        .children(threads.iter().map(|t| {
                            list_row()
                                .justify_between()
                                .border_b_1()
                                .border_color(p.border_subtle)
                                .child(t.subject.for_display().to_string())
                                .child(div().text_color(p.muted).child(fmt_short(ms(t.at), now)))
                        }))
                        .into_any_element(),
                ));
            }
            ItemBody::Thread {
                messages, draft, ..
            }
            | ItemBody::Mail { messages, draft } => {
                let last = messages.len().saturating_sub(1);
                if let Some(slack) = it.source_ref().slack() {
                    out.push(meta(&p, slack.label.clone()).into_any_element());
                }
                out.push(block(
                    "スレッド",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .children(messages.iter().enumerate().map(|(k, m)| {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(8.))
                                        .text_size(px(TEXT_CAPTION))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(m.from.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_color(p.muted)
                                                .child(fmt_long(ms(m.at), now)),
                                        ),
                                )
                                .child(
                                    div()
                                        .line_height(relative(1.65))
                                        .when(k < last, |d| d.text_color(p.ink2))
                                        .child(m.text.for_display().to_string()),
                                )
                        }))
                        .into_any_element(),
                ));
                out.push(self.draft_block(it, draft, "返信"));
                if actions_for(it.kind()).contains(&ActionKind::React) {
                    out.push(block("リアクション", self.reaction_picker(it, cx)));
                }
            }
            ItemBody::TurnEnded {
                report: text,
                draft,
            }
            | ItemBody::AgentStopped { error: text, draft } => {
                let (title, content) = match it.body() {
                    ItemBody::AgentStopped { .. } => ("エラー", quote(text.for_display())),
                    _ => ("報告", rich("report", text.for_display())),
                };
                out.push(block(title, content));
                out.push(self.draft_block(it, draft, "次の指示"));
            }
            ItemBody::Clarify { questions } => {
                for (q, question) in questions.iter().enumerate() {
                    let legend = div()
                        .font_weight(FontWeight::MEDIUM)
                        .pb(px(4.))
                        .child(question.prompt().to_string());
                    let field = match question {
                        Question::Choice {
                            choices, picked, ..
                        } => div().flex().flex_col().gap(px(4.)).child(legend).children(
                            choices.iter().enumerate().map(|(c, label)| {
                                let on = *picked == Some(c);
                                let hover = p.hover;
                                div()
                                    .id(SharedString::from(format!("q{q}-{c}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .h(px(36.))
                                    .px(px(12.))
                                    .rounded(px(10.))
                                    .cursor_pointer()
                                    .when(on, |d| d.bg(p.selected))
                                    .when(!on, |d| d.hover(move |st| st.bg(hover)))
                                    .on_click(self.on(Msg::Answer(q, QuestionAnswer::Pick(c)), cx))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(16.))
                                            .rounded(px(9999.))
                                            .border_1()
                                            .border_color(if on {
                                                p.primary
                                            } else {
                                                p.border_control
                                            })
                                            .when(on, |d| {
                                                d.child(
                                                    div()
                                                        .size(px(8.))
                                                        .rounded(px(9999.))
                                                        .bg(p.primary),
                                                )
                                            }),
                                    )
                                    .child(label.clone())
                            }),
                        ),
                        Question::Free { .. } => div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(legend)
                            .children(self.free.get(&(it.id().clone(), q)).map(Textarea::new)),
                    };
                    out.push(field.into_any_element());
                }
            }
        }
        out
    }

    fn props(&self, it: &Item, now: u64) -> Div {
        let p = self.pal();
        let mut rows = vec![
            (
                "ソース".to_string(),
                source_text(it.source()).name.to_string(),
            ),
            ("受信".to_string(), fmt_long(ms(it.received_at()), now)),
        ];
        rows.extend(it.notice().props.iter().cloned());
        let destructive = it.destructive().map(|d| d.as_str().to_string());
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(272.))
            .gap(px(10.))
            .pl(px(24.))
            .border_l_1()
            .border_color(p.border)
            .text_size(px(TEXT_CAPTION))
            .children(rows.into_iter().map(|(k, v)| {
                let danger = destructive.as_deref() == Some(v.as_str());
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().w(px(88.)).flex_none().text_color(p.muted).child(k))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(4.))
                            .when(danger, |d| {
                                d.text_color(p.danger)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(icon("alert", 14., p.danger))
                            })
                            .child(v),
                    )
            }))
    }

    // ---------- pages ----------

    fn page(&self, title: &'static str, extra: Option<String>, body: impl IntoElement) -> Div {
        let p = self.pal();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                head(&p)
                    .px(px(32.))
                    .child(head_title(title))
                    .children(extra.map(|e| meta(&p, e))),
            )
            .child(
                div().id(title).flex_1().overflow_y_scroll().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(32.))
                        .max_w(px(1024.))
                        .p(px(32.))
                        .child(body),
                ),
            )
    }

    fn table(&self, cols: &[(&'static str, f32, bool)], rows: Vec<Vec<AnyElement>>) -> Div {
        let p = self.pal();
        let cell = |w: f32, num: bool| {
            let d = div()
                .px(px(12.))
                .py(px(8.))
                .flex()
                .items_center()
                .min_w(px(0.));
            let d = if w > 0. {
                d.w(px(w)).flex_none()
            } else {
                d.flex_1()
            };
            if num { d.justify_end() } else { d }
        };
        div()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .border_1()
            .border_color(p.border)
            .bg(p.surface)
            .overflow_hidden()
            .text_size(px(TEXT_CAPTION))
            .child(
                div()
                    .flex()
                    .bg(p.subtle)
                    .border_b_1()
                    .border_color(p.border)
                    .text_size(px(TEXT_SM))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.muted)
                    .children(cols.iter().map(|&(h, w, num)| cell(w, num).child(h))),
            )
            .children(rows.into_iter().map(|r| {
                div()
                    .flex()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .children(
                        r.into_iter()
                            .zip(cols.iter())
                            .map(|(c, &(_, w, num))| cell(w, num).child(c)),
                    )
            }))
    }

    fn src_cell(&self, s: Source) -> AnyElement {
        let p = self.pal();
        let text = source_text(s);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon(text.icon, 16., p.muted))
            .child(text.name)
            .into_any_element()
    }

    fn log_page(&self, s: &Core, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let now = ms(shown_now(s));
        let state_cell = |state: EntryState| {
            let (ic, label) = match state {
                EntryState::Pending => ("clock", "猶予中"),
                EntryState::Finalized => ("check", "確定"),
                EntryState::Undone => ("undo", "取り消し"),
            };
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .when(state == EntryState::Pending, |d| {
                    d.font_weight(FontWeight::MEDIUM)
                })
                .when(state == EntryState::Undone, |d| d.text_color(p.muted))
                .child(icon(ic, 16., p.muted))
                .child(label)
                .into_any_element()
        };
        // This run's entries, newest first, then the sample's earlier history.
        let live = s.db().log().iter().rev().map(|e| {
            let target = s
                .db()
                .find_anywhere(e.item_id())
                .map(|it| it.notice().reference.clone())
                .unwrap_or_default();
            let reflected = if matches!(
                e.reflection(),
                Reflection::SendFailed | Reflection::Unconfirmed
            ) {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(p.danger)
                    .child(reflection_text(e))
                    .child(
                        button(
                            SharedString::from(format!("log-retry-{}", e.id().value())),
                            &p,
                            Variant::Secondary,
                            false,
                        )
                        .child("再試行")
                        .on_click(self.on(Msg::RetryReply(e.id()), cx)),
                    )
                    .into_any_element()
            } else {
                reflection_text(e).into_any_element()
            };
            vec![
                fmt_long(ms(e.at()), now).into_any_element(),
                verb(e.operation()).into_any_element(),
                div().truncate().child(target).into_any_element(),
                self.src_cell(e.source()),
                state_cell(e.state()),
                reflected,
            ]
        });
        let history = s.history().iter().map(|e| {
            vec![
                fmt_long(ms(e.at), now).into_any_element(),
                e.verb.clone().into_any_element(),
                div().truncate().child(e.target.clone()).into_any_element(),
                self.src_cell(e.source),
                state_cell(e.state),
                "なし".into_any_element(),
            ]
        });
        self.page(
            "監査ログ",
            None,
            self.table(
                &[
                    ("時刻", 120., true),
                    ("操作", 200., false),
                    ("対象", 0., false),
                    ("ソース", 150., false),
                    ("状態", 110., false),
                    ("外部への反映", 170., false),
                ],
                live.chain(history).collect(),
            ),
        )
    }

    fn metrics_page(&self, s: &Core) -> Div {
        match s.inflow() {
            Ok(page) => self.inflow_page(page),
            // No days or an inconsistent day: nothing to summarize.
            Err(_) => self.page("流入", None, div()),
        }
    }

    fn inflow_page(&self, m: InflowPage) -> Div {
        let p = self.pal();
        let sum = &m.summary;
        let kpis = [
            (
                "1 日の流入",
                format!("{} 件", sum.median_total),
                format!("{} 日の中央値", sum.days),
            ),
            (
                "要対応の割合",
                share_text(sum.needs_share),
                format!("{} 件 / 日", sum.median_needs),
            ),
            (
                "対象単位に束ねた件数",
                format!("{} 件 / 日", sum.median_targets),
                format!("束ねる前 {} 件", sum.median_total),
            ),
            (
                "受信箱ゼロまで",
                format!("{} 分", m.baseline_inbox_zero_min),
                format!("{} 日の中央値", sum.days),
            ),
        ];
        let swatch = |c: Hsla, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(12.)).rounded(px(4.)).bg(c))
                .child(label)
        };
        let chart = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(section_title(&p, "日ごとの内訳"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .gap(px(16.))
                            .text_size(px(TEXT_SM))
                            .text_color(p.muted)
                            .child(swatch(p.ink2, "要対応"))
                            .child(swatch(p.border_strong, "そのほか")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(4.))
                    .h(px(160.))
                    .pb(px(4.))
                    .border_b_1()
                    .border_color(p.border)
                    .children(m.bars.iter().map(|(h, n)| {
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .h(relative(*h))
                            .min_h(px(2.))
                            .rounded_t(px(4.))
                            .overflow_hidden()
                            .child(div().flex_1().bg(p.border_strong))
                            .child(div().h(relative(*n)).bg(p.ink2))
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(TEXT_SM))
                    .text_color(p.muted)
                    .children(m.axis.iter().map(|a| div().child(a.clone()))),
            );
        let per = m
            .per_source
            .iter()
            .map(|x| {
                vec![
                    self.src_cell(x.source),
                    x.per_day.clone().into_any_element(),
                    x.total.to_string().into_any_element(),
                    share_text(x.share).into_any_element(),
                ]
            })
            .collect();
        self.page(
            "流入",
            Some(m.range.clone()),
            div()
                .flex()
                .flex_col()
                .gap(px(32.))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .children(kpis.map(|(label, value, sub)| {
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .gap(px(4.))
                                .p(px(20.))
                                .rounded(px(16.))
                                .border_1()
                                .border_color(p.border)
                                .bg(p.surface)
                                .child(meta(&p, label))
                                .child(
                                    div()
                                        .text_size(px(TEXT_2XL))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(value),
                                )
                                .child(meta(&p, sub))
                        })),
                )
                .child(chart)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(section_title(&p, "ソースごと"))
                        .child(self.table(
                            &[
                                ("ソース", 0., false),
                                ("1 日平均", 140., true),
                                ("28 日計", 140., true),
                                ("割合", 120., true),
                            ],
                            per,
                        )),
                ),
        )
    }

    fn settings_page(&self, s: &Core, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let set = s.settings();
        let row = |lead: AnyElement, end: AnyElement| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .min_h(px(56.))
                .px(px(16.))
                .py(px(10.))
                .border_b_1()
                .border_color(p.border_subtle)
                .child(lead)
                .child(div().flex().items_center().gap(px(8.)).child(end))
        };
        let name = |n: &str, via: Option<String>, ic: Option<&str>| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .children(ic.map(|i| icon(i, 16., p.muted)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().font_weight(FontWeight::MEDIUM).child(n.to_string()))
                        .children(via.map(|v| meta(&p, v))),
                )
                .into_any_element()
        };
        let group = |title: &'static str, rows: Vec<Div>| {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(section_title(&p, title))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.surface)
                        .overflow_hidden()
                        .children(rows),
                )
        };
        let live = s.sample_now().is_none();
        let conn = Source::ALL
            .iter()
            .filter(|&&src| !live || matches!(src, Source::Hermes | Source::Linear | Source::Slack))
            .map(|&src| {
                let text = source_text(src);
                let status = match s.db().sources().get(src) {
                    Connection::Connected => div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(TEXT_SM))
                        .text_color(p.ink2)
                        .child(icon("check", 14., p.ink2))
                        .child("接続済み"),
                    Connection::NeedsReauth(_) => div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(TEXT_SM))
                                .text_color(p.danger)
                                .child(icon("alert", 14., p.danger))
                                .child("再認証が必要"),
                        )
                        .child(
                            button(
                                SharedString::from(format!("set-reconnect-{}", text.icon)),
                                &p,
                                Variant::Secondary,
                                false,
                            )
                            .child("再接続")
                            .on_click(self.on(Msg::Reconnect(src), cx)),
                        ),
                };
                let off = live
                    && match src {
                        Source::Hermes => !self.status.hermes_enabled,
                        Source::Linear => !self.status.linear_key,
                        Source::Slack => !self.status.slack_key,
                        Source::GitHub | Source::Gmail | Source::ClaudeCode => false,
                    };
                let status = if off {
                    div()
                        .text_size(px(TEXT_SM))
                        .text_color(p.muted)
                        .child("未設定")
                } else if src == Source::Hermes
                    && let HermesState::TooOld { .. } = self.status.hermes
                {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(TEXT_SM))
                        .text_color(p.danger)
                        .child(icon("alert", 14., p.danger))
                        .child("v1.0.0 以上が必要")
                } else {
                    status
                };
                row(
                    name(text.name, Some(s.via(src).to_string()), Some(text.icon)),
                    status.into_any_element(),
                )
            })
            .collect();
        let choice = |id: String, opts: Vec<(String, bool, Msg)>| {
            segmented(&p)
                .children(opts.into_iter().map(|(label, on, msg)| {
                    segment(SharedString::from(format!("{id}-{label}")), &p, label, on)
                        .on_click(self.on(msg, cx))
                }))
                .into_any_element()
        };
        // Replies, reactions, approvals and merges always ask (agreement 1):
        // only the agent-answer and housekeeping rows remain.
        let confirm = ConfirmCategory::ALL
            .iter()
            .map(|&cat| {
                let on = set.confirms(cat);
                row(
                    name(confirm_category_label(cat), None, None),
                    choice(
                        format!("confirm-{cat:?}"),
                        vec![
                            ("毎回確認".into(), on, Msg::SetConfirm(cat, true)),
                            ("確認しない".into(), !on, Msg::SetConfirm(cat, false)),
                        ],
                    ),
                )
            })
            .collect();
        let write_back = s.write_back();
        let behaviour = vec![
            row(
                name("片付けたら元のサービスでも既読にする", None, None),
                switch("write-back", &p, write_back)
                    .on_click(self.on(Msg::SetWriteBack(!write_back), cx))
                    .into_any_element(),
            ),
            row(
                name("取り消しの猶予", None, None),
                choice(
                    "grace".into(),
                    Grace::ALL
                        .iter()
                        .map(|&g| {
                            (
                                format!("{} 秒", g.seconds()),
                                set.grace() == g,
                                Msg::SetGrace(g),
                            )
                        })
                        .collect(),
                ),
            ),
            row(
                name("下書きの口調", None, None),
                choice(
                    "tone".into(),
                    [Tone::Polite, Tone::Brief]
                        .iter()
                        .map(|&t| (t.label().to_string(), s.tone() == t, Msg::SetTone(t)))
                        .collect(),
                ),
            ),
        ];
        self.page(
            "設定",
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(32.))
                .when(!live, |d| d.child(group("接続", conn)))
                .children(
                    self.settings_live(s, cx)
                        .into_iter()
                        .filter(|_| live)
                        .map(|(title, rows)| group(title, rows)),
                )
                .child(group("送る前の確認", confirm))
                .child(group("動作", behaviour)),
        )
    }
}
