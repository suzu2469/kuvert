//! The one modal at a time (confirm, snooze, keys) and the undo toast.

use gpui_kit::prelude::*;
use gpui_kit::*;
use kuvert_core::{ActionId, Command, Overlay};

use crate::app::Kuvert;
use crate::theme::{TEXT_CAPTION, TEXT_LG};
use crate::ui::{Variant, button, icon, kbd};

const KEYS: &[(&[&str], &str)] = &[
    (&["J", "↓"], "次の項目"),
    (&["K", "↑"], "前の項目"),
    (&["Enter"], "開く"),
    (&["Esc"], "キューに戻る"),
    (&["A"], "主な操作"),
    (&["E"], "完了・アーカイブ"),
    (&["S"], "スヌーズ"),
    (&["D"], "拒否"),
    (&["R"], "下書きを編集"),
    (&["Ctrl", "Enter"], "送信・回答"),
    (&["Z"], "取り消す"),
    (&["/"], "絞り込む"),
    (&["G", "Q"], "キュー"),
    (&["G", "L"], "監査ログ"),
    (&["G", "M"], "流入"),
    (&["G", "S"], "設定"),
    (&["?"], "キーボード操作"),
];

impl Kuvert {
    fn dialog(&self, width: f32, title: impl Into<SharedString>) -> Div {
        let p = self.pal();
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .w(px(width))
            .p(px(24.))
            .rounded(px(22.))
            .border_1()
            .border_color(p.border)
            .bg(p.popover)
            .shadow_lg()
            .child(
                div()
                    .text_size(px(TEXT_LG))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.into()),
            )
    }

    pub(crate) fn overlay(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.pal();
        let s = self.core.read(cx);
        let body = match s.overlay() {
            Overlay::None => return None,
            Overlay::Confirm { item, action } => {
                let it = s.item(item)?;
                let spec = it.confirm_spec(*action);
                let draft = (*action == ActionId::Send)
                    .then(|| it.body.draft().map(|d| d.text.clone()))
                    .flatten();
                self.dialog(448., spec.title)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .text_size(px(TEXT_CAPTION))
                            .children(spec.rows.into_iter().map(|(k, v)| {
                                let danger = it.destructive.as_deref() == Some(v.as_str());
                                div()
                                    .flex()
                                    .gap(px(12.))
                                    .child(
                                        div().w(px(96.)).flex_none().text_color(p.muted).child(k),
                                    )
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
                            })),
                    )
                    .children(draft.map(|t| {
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(10.))
                            .bg(p.subtle)
                            .text_size(px(TEXT_CAPTION))
                            .line_height(relative(1.65))
                            .child(t)
                    }))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .mt(px(8.))
                            .child(
                                button("cancel", &p, Variant::Secondary, false)
                                    .child("キャンセル")
                                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                        this.send(Command::Cancel, w, cx)
                                    })),
                            )
                            .child(
                                button("ok", &p, Variant::Primary, false)
                                    .child(action.spec().ok_label)
                                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                        this.send(Command::ConfirmOk, w, cx)
                                    })),
                            ),
                    )
            }
            Overlay::Snooze { .. } => self.dialog(352., "スヌーズ").child(
                div().flex().flex_col().gap(px(2.)).children(
                    s.snooze_options()
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, when))| {
                            button(
                                SharedString::from(format!("snooze-{i}")),
                                &p,
                                Variant::Ghost,
                                false,
                            )
                            .w_full()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(kbd(&p, (i + 1).to_string()))
                                    .child(label),
                            )
                            .child(div().text_color(p.muted).child(when))
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, w, cx| {
                                    this.send(Command::PickSnooze(i), w, cx)
                                },
                            ))
                        }),
                ),
            ),
            Overlay::Keys => self
                .dialog(420., "キーボード操作")
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .text_size(px(TEXT_CAPTION))
                        .children(KEYS.iter().map(|(keys, label)| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(24.))
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .w(px(120.))
                                        .children(keys.iter().map(|k| kbd(&p, *k))),
                                )
                                .child(div().text_color(p.ink2).child(*label))
                        })),
                )
                .child(
                    div().flex().justify_end().child(
                        button("close-keys", &p, Variant::Secondary, false)
                            .child("閉じる")
                            .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                this.send(Command::Cancel, w, cx)
                            })),
                    ),
                ),
        };
        Some(
            div()
                .id("scrim")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.scrim)
                .child(body)
                .into_any_element(),
        )
        .map(|e| div().absolute().inset_0().child(e))
    }

    pub(crate) fn toast(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.pal();
        let s = self.core.read(cx);
        let pending = s.pending()?;
        let entry = s.entry(pending.entry)?;
        let left = pending
            .ends_at_ms
            .saturating_sub(self.now_ms(cx))
            .div_ceil(1000);
        Some(
            div()
                .absolute()
                .bottom(px(24.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .min_w(px(320.))
                        .pl(px(16.))
                        .pr(px(8.))
                        .py(px(8.))
                        .rounded(px(16.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.popover)
                        .shadow_lg()
                        .text_size(px(TEXT_CAPTION))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(entry.verb.clone()),
                                        )
                                        .child(format!("· {}", entry.target)),
                                )
                                .child(div().text_color(p.muted).child(format!("あと {left} 秒"))),
                        )
                        .child(
                            button("undo", &p, Variant::Ghost, false)
                                .child(icon("undo", 16., p.ink2))
                                .child("取り消す")
                                .child(kbd(&p, "Z"))
                                .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                    this.send(Command::Undo, w, cx)
                                })),
                        ),
                ),
        )
    }
}
