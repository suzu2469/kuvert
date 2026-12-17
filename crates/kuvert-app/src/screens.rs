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
        let s = self.core.read(cx);
        match (s.view(), s.mode()) {
            (View::Queue, Mode::Detail) if s.current().is_some() => {
                self.detail(s, cx).into_any_element()
            }
            (View::Queue, _) => self.list(s, cx).into_any_element(),
            (View::Log, _) => self.log_page(s).into_any_element(),
            (View::Metrics, _) => self.metrics_page(s).into_any_element(),
            (View::Settings, _) => self.settings_page(s, cx).into_any_element(),
        }
    }

    // ---------- queue: list ----------

    fn list(&self, s: &State, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let xs = s.visible();
        let sel = s.selected().cloned();
        let sort = s.sort();
        let sorts = [
            (Sort::New, "新しい順"),
            (Sort::Old, "古い順"),
            (Sort::Source, "ソース別"),
        ];
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut last = None;
        for it in &xs {
            if sort == Sort::Source && last != Some(it.source) {
                last = Some(it.source);
                rows.push(
                    div()
                        .px(px(12.))
                        .pt(px(12.))
                        .pb(px(4.))
                        .text_size(px(TEXT_SM))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.muted)
                        .child(it.source.spec().name)
                        .into_any_element(),
                );
            }
            rows.push(
                self.row(it, sel.as_ref() == Some(&it.id), s.sample_now(), cx)
                    .into_any_element(),
            );
        }
        let empty = xs.is_empty().then(|| {
            if s.items().is_empty() {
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
                            format!("{} 件を処理 · {}", s.processed(), hm(self.now_ms(cx))),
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
                        segment(label, &p, label, sort == k)
                            .on_click(self.on(Command::SetSort(k), cx))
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
                        let (since, error) = match &src.state {
                            SourceState::Auth { since, error } => (*since, error.clone()),
                            SourceState::Ok => (0, String::new()),
                        };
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
                                    .child(div().font_weight(FontWeight::MEDIUM).child(format!(
                                        "{} から取得できません",
                                        src.id.spec().name
                                    )))
                                    .child(meta(&p, format!("{} から · {}", hm(since), error))),
                            )
                            .child(
                                button(
                                    SharedString::from(format!("reconnect-{}", src.id.spec().icon)),
                                    &p,
                                    Variant::Secondary,
                                    false,
                                )
                                .child("再接続")
                                .on_click(self.on(Command::Reconnect(src.id), cx)),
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
        div()
            .id(SharedString::from(it.id.0.clone()))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .px(px(12.))
            .rounded(px(10.))
            .when(selected, |d| d.bg(p.selected))
            .when(!selected, |d| d.hover(move |st| st.bg(hover)))
            .on_click(self.on(Command::Open(it.id.clone()), cx))
            .child(icon(
                it.source.spec().icon,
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
                            .child(it.title.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(96.))
                            .truncate()
                            .text_size(px(TEXT_SM))
                            .text_color(p.muted)
                            .child(format!("{} · {}", it.reason, it.r#ref)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(TEXT_SM))
                    .text_color(p.muted)
                    .child(fmt_short(it.at, now)),
            )
    }

    // ---------- queue: one item ----------

    fn detail(&self, s: &State, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let it = s.current().expect("detail has an item");
        let now = s.sample_now();
        let (i, n) = s.position().unwrap_or((1, 1));
        let src = it.source.spec();
        let mut crumbs = vec![src.name.to_string()];
        crumbs.extend(it.crumbs.iter().cloned());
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
                    .child(icon_button("back", &p, "left").on_click(self.on(Command::Back, cx)))
                    .child(crumb_row)
                    .child(meta(&p, format!("{i} / {n}")).mr(px(4.)))
                    .child(icon_button("prev", &p, "up").on_click(self.on(Command::Step(-1), cx)))
                    .child(icon_button("next", &p, "down").on_click(self.on(Command::Step(1), cx))),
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
                                                    .child(it.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(icon(src.icon, 16., p.ink))
                                                    .child(it.why.clone())
                                                    .child(div().text_color(p.muted).child(
                                                        format!("· {}", wait_text(it.at, now)),
                                                    )),
                                            )
                                            .child(self.actions(it, cx)),
                                    )
                                    .children(self.body(it, now, cx)),
                            )
                            .child(self.props(it, now)),
                    ),
            )
    }

    fn actions(&self, it: &Item, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let mut main: Vec<AnyElement> = Vec::new();
        let mut tail: Vec<AnyElement> = Vec::new();
        for (k, &a) in it.actions.iter().enumerate() {
            let spec = a.spec();
            let variant = if spec.external || spec.quiet {
                Variant::Ghost
            } else if k == 0 {
                Variant::Primary
            } else {
                Variant::Secondary
            };
            let fg = match variant {
                Variant::Primary => p.on_primary,
                Variant::Secondary => p.ink,
                Variant::Ghost => p.ink2,
            };
            let disabled = !it.ready(a);
            let b = button(spec.verb.to_string() + spec.label, &p, variant, disabled)
                .children(spec.icon.map(|ic| icon(ic, 16., fg)))
                .child(it.action_label(a).to_string())
                .children(it.key_for(a).map(|c| btn_key(c, fg)))
                .when(!disabled, |b| b.on_click(self.on(Command::Run(a), cx)))
                .into_any_element();
            if spec.external {
                tail.push(b);
            } else if spec.quiet {
                tail.insert(0, b);
            } else {
                main.push(b);
            }
        }
        if it.body.questions().is_some() {
            let left = it.unanswered();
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
        let list_row = || {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(32.))
                .text_size(px(TEXT_CAPTION))
        };
        let mut out = Vec::new();
        match &it.body {
            Body::Permission { message, command } => {
                out.push(
                    div()
                        .line_height(relative(1.65))
                        .child(message.clone())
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
                        .child(command.clone())
                        .into_any_element(),
                ));
            }
            Body::Review { body, files } => {
                out.push(block("本文", quote(body)));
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
            Body::Issue { body, .. } | Body::Merge { body } => out.push(block("本文", quote(body))),
            Body::Ci { checks, more } => {
                out.push(block(
                    "チェック",
                    div()
                        .flex()
                        .flex_col()
                        .children(checks.iter().map(|c| {
                            list_row()
                                .child(icon(
                                    if c.ok { "check" } else { "x" },
                                    16.,
                                    if c.ok { p.muted } else { p.danger },
                                ))
                                .child(c.name.clone())
                                .children(
                                    c.note.clone().map(|n| div().text_color(p.muted).child(n)),
                                )
                        }))
                        .when(*more > 0, |d| {
                            d.child(
                                list_row()
                                    .text_color(p.muted)
                                    .child(icon("check", 16., p.muted))
                                    .child(format!("ほか {more} 件成功")),
                            )
                        })
                        .into_any_element(),
                ));
            }
            Body::Bundle { threads } => {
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
                                .child(t.subject.clone())
                                .child(div().text_color(p.muted).child(fmt_short(t.at, now)))
                        }))
                        .into_any_element(),
                ));
            }
            Body::Thread { msgs, .. } | Body::Mail { msgs, .. } => {
                let last = msgs.len().saturating_sub(1);
                out.push(block(
                    "スレッド",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .children(msgs.iter().enumerate().map(|(k, m)| {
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
                                            div().text_color(p.muted).child(fmt_long(m.at, now)),
                                        ),
                                )
                                .child(
                                    div()
                                        .line_height(relative(1.65))
                                        .when(k < last, |d| d.text_color(p.ink2))
                                        .child(m.text.clone()),
                                )
                        }))
                        .into_any_element(),
                ));
                let edits = it.edit_count();
                out.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(block_title(&p, "返信"))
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
                        .children(self.drafts.get(&it.id).map(Textarea::new))
                        .into_any_element(),
                );
            }
            Body::Clarify { questions } => {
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
                                    .on_click(self.on(Command::Choose { q, choice: c }, cx))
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
                            .children(self.free.get(&(it.id.clone(), q)).map(Textarea::new)),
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
            ("ソース".to_string(), it.source.spec().name.to_string()),
            ("受信".to_string(), fmt_long(it.at, now)),
        ];
        rows.extend(it.props.iter().cloned());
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
                let danger = it.destructive.as_deref() == Some(v.as_str());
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

    fn src_cell(&self, s: SourceId) -> AnyElement {
        let p = self.pal();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon(s.spec().icon, 16., p.muted))
            .child(s.spec().name)
            .into_any_element()
    }

    fn log_page(&self, s: &State) -> Div {
        let p = self.pal();
        let now = s.sample_now();
        let rows = s
            .log()
            .iter()
            .map(|e| {
                let (ic, label) = match e.state {
                    LogState::Pending => ("clock", "猶予中"),
                    LogState::Done => ("check", "確定"),
                    LogState::Undone => ("undo", "取り消し"),
                };
                let state = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(e.state == LogState::Pending, |d| {
                        d.font_weight(FontWeight::MEDIUM)
                    })
                    .when(e.state == LogState::Undone, |d| d.text_color(p.muted))
                    .child(icon(ic, 16., p.muted))
                    .child(label);
                vec![
                    fmt_long(e.at, now).into_any_element(),
                    e.verb.clone().into_any_element(),
                    div().truncate().child(e.target.clone()).into_any_element(),
                    self.src_cell(e.source),
                    state.into_any_element(),
                    "なし".into_any_element(),
                ]
            })
            .collect();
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
                    ("外部への反映", 120., false),
                ],
                rows,
            ),
        )
    }

    fn metrics_page(&self, s: &State) -> Div {
        let p = self.pal();
        let m = s.metrics();
        let kpis = [
            (
                "1 日の流入",
                format!("{} 件", m.inflow_median),
                format!("{} 日の中央値", m.days),
            ),
            (
                "要対応の割合",
                format!("{}%", m.needs_pct),
                format!("{} 件 / 日", m.needs_median),
            ),
            (
                "対象単位に束ねた件数",
                format!("{} 件 / 日", m.targets_median),
                format!("束ねる前 {} 件", m.inflow_median),
            ),
            (
                "受信箱ゼロまで",
                format!("{} 分", m.baseline_inbox_zero_min),
                format!("{} 日の中央値", m.days),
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
                    .children(m.bars.iter().map(|(_, _, h, n)| {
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
                    format!("{}%", x.pct).into_any_element(),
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

    fn settings_page(&self, s: &State, cx: &Context<Self>) -> Div {
        let p = self.pal();
        let set: &Settings = s.settings();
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
        let conn = s
            .sources()
            .iter()
            .map(|src| {
                let spec = src.id.spec();
                let status = match src.state {
                    SourceState::Ok => div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(TEXT_SM))
                        .text_color(p.ink2)
                        .child(icon("check", 14., p.ink2))
                        .child("接続済み"),
                    SourceState::Auth { .. } => div()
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
                                SharedString::from(format!("set-reconnect-{}", spec.icon)),
                                &p,
                                Variant::Secondary,
                                false,
                            )
                            .child("再接続")
                            .on_click(self.on(Command::Reconnect(src.id), cx)),
                        ),
                };
                row(
                    name(spec.name, Some(src.via.clone()), Some(spec.icon)),
                    status.into_any_element(),
                )
            })
            .collect();
        let choice = |id: String, opts: Vec<(String, bool, Command)>| {
            segmented(&p)
                .children(opts.into_iter().map(|(label, on, cmd)| {
                    segment(SharedString::from(format!("{id}-{label}")), &p, label, on)
                        .on_click(self.on(cmd, cx))
                }))
                .into_any_element()
        };
        let confirm = ConfirmCat::ALL
            .iter()
            .map(|&cat| {
                let on = set.confirms(cat);
                row(
                    name(cat.label(), None, None),
                    choice(
                        format!("confirm-{cat:?}"),
                        vec![
                            (
                                "毎回確認".into(),
                                on,
                                Command::SetSetting(Setting::Confirm(cat, true)),
                            ),
                            (
                                "確認しない".into(),
                                !on,
                                Command::SetSetting(Setting::Confirm(cat, false)),
                            ),
                        ],
                    ),
                )
            })
            .collect();
        let behaviour = vec![
            row(
                name("片付けたら元のサービスでも既読にする", None, None),
                switch("write-back", &p, set.write_back)
                    .on_click(self.on(Command::SetSetting(Setting::WriteBack(!set.write_back)), cx))
                    .into_any_element(),
            ),
            row(
                name("取り消しの猶予", None, None),
                choice(
                    "grace".into(),
                    Settings::GRACE_CHOICES
                        .iter()
                        .map(|&g| {
                            (
                                format!("{g} 秒"),
                                set.grace_secs == g,
                                Command::SetSetting(Setting::Grace(g)),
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
                        .map(|&t| {
                            (
                                t.label().to_string(),
                                set.tone == t,
                                Command::SetSetting(Setting::Tone(t)),
                            )
                        })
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
                .child(group("接続", conn))
                .child(group("送る前の確認", confirm))
                .child(group("動作", behaviour)),
        )
    }
}
