//! The parts of the screens that belong to live intake: an item's proposal (with 直す, 後回し,
//! 写して Linear で開く, 作れなかった), and the settings for keys, the model and Hermes.

use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::select::Select;
use gpui_kit::prelude::*;
use gpui_kit::*;
use kuvert_core::display::{auth_problem_text, button_text};
use kuvert_core::domain::queue::{
    ActionKind, Connection, Content, Item, LinearTodo, ProposalState, Source, proposal_of,
};
use kuvert_runtime::runtime::{HermesState, LinkState};
use kuvert_secrets::Secret;

use crate::app::{Core, Kuvert, Msg};
use crate::theme::{MONO, Pal, TEXT_CAPTION, TEXT_SM};
use crate::ui::{Variant, badge, block_title, btn_key, button, icon, switch};

fn meta(p: &Pal, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(TEXT_CAPTION))
        .text_color(p.muted)
        .child(text.into())
}

/// The proposal's content in one or a few lines.
fn content_lines(item: &Item, content: &Content) -> Vec<String> {
    match content {
        Content::NoContent => Vec::new(),
        Content::ReplyBody(t) => vec![t.as_str().to_string()],
        Content::Instruction(t) => vec![t.as_str().to_string()],
        Content::AgentAnswers(a) => a
            .answers()
            .iter()
            .map(|(i, c)| match item.questions().get(*i) {
                Some(q) => format!("{} → {c}", q.prompt()),
                None => c.clone(),
            })
            .collect(),
        Content::Reaction(r) => vec![format!("{} {}", r.emoji(), r.name())],
    }
}

/// The action the proposal recommends (its button is the primary one).
pub(crate) fn recommended(s: &Core, it: &Item) -> Option<ActionKind> {
    match proposal_of(s.db(), it.id()) {
        ProposalState::Proposed(p) => Some(p.kind()),
        ProposalState::NoProposal | ProposalState::ProposalFailed(_) => None,
    }
}

impl Kuvert {
    fn key_button(
        &self,
        id: &str,
        label: &'static str,
        key: Option<char>,
        variant: Variant,
        msg: Msg,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.pal();
        let fg = match variant {
            Variant::Primary => p.on_primary,
            Variant::Secondary => p.ink,
            Variant::Ghost => p.ink2,
        };
        button(SharedString::from(id.to_string()), &p, variant, false)
            .child(label)
            .children(key.map(|k| btn_key(k, fg)))
            .on_click(self.on(msg, cx))
            .into_any_element()
    }

    /// The proposal block under an item's actions.
    pub(crate) fn proposal_block(&self, s: &Core, it: &Item, cx: &Context<Self>) -> Option<Div> {
        let p = self.pal();
        let proposing = self.status.proposing.contains(it.id());
        let remake_failed = self.status.remake_failed.contains(it.id());
        let skip = self.key_button("skip", "後回し", Some('n'), Variant::Ghost, Msg::Skip, cx);
        let card = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(14.))
            .border_1()
            .border_color(p.border)
            .bg(p.surface);
        let state = proposal_of(s.db(), it.id());
        let body = match state {
            ProposalState::NoProposal if proposing => card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(badge(&p, "提案"))
                    .child(meta(&p, "作っています")),
            ),
            ProposalState::NoProposal => {
                if s.sample_now().is_some() {
                    return None;
                }
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1())
                        .child(skip),
                )
            }
            ProposalState::ProposalFailed(_) => card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(badge(&p, "提案"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(TEXT_SM))
                            .text_color(p.danger)
                            .child(icon("alert", 14., p.danger))
                            .child("作れなかった"),
                    )
                    .child(div().flex_1())
                    .child(if proposing {
                        meta(&p, "作っています").into_any_element()
                    } else {
                        self.key_button(
                            "retry-proposal",
                            "もう一度",
                            Some('p'),
                            Variant::Secondary,
                            Msg::RetryProposal,
                            cx,
                        )
                    })
                    .child(skip),
            ),
            ProposalState::Proposed(pr) => {
                let kind = pr.kind();
                let lines = content_lines(it, pr.content());
                // The model's reason (untrusted), wrapped inside the card.
                let rationale = pr.note().rationale.for_display().trim().to_string();
                let linear = match &pr.note().linear_todo {
                    LinearTodo::LinearSteps { comment, state } if it.source() == Source::Linear => {
                        Some((
                            comment.for_display().to_string(),
                            state.for_display().to_string(),
                        ))
                    }
                    LinearTodo::LinearSteps { .. } | LinearTodo::NoLinearTodo => None,
                };
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(badge(&p, "提案"))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(button_text(kuvert_core::display::Button::Act(kind)).label),
                        )
                        .children(
                            (pr.revision() > 0)
                                .then(|| meta(&p, format!("作り直し {}", pr.revision()))),
                        )
                        .child(div().flex_1())
                        .children(proposing.then(|| meta(&p, "作っています")))
                        .children(remake_failed.then(|| {
                            div()
                                .text_size(px(TEXT_CAPTION))
                                .text_color(p.danger)
                                .child("作り直せなかった")
                        })),
                )
                .children((!rationale.is_empty()).then(|| {
                    div()
                        .min_w(px(0.))
                        .text_size(px(TEXT_SM))
                        .line_height(relative(1.6))
                        .text_color(p.ink2)
                        .child(rationale)
                }))
                .children(lines.into_iter().map(|l| {
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(10.))
                        .bg(p.subtle)
                        .text_size(px(TEXT_SM))
                        .child(l)
                }))
                .children(linear.map(|(comment, state)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(block_title(&p, "Linear でやること"))
                        .children((!comment.is_empty()).then(|| {
                            div()
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(10.))
                                .bg(p.subtle)
                                .text_size(px(TEXT_SM))
                                .child(comment)
                        }))
                        .children((!state.is_empty()).then(|| meta(&p, format!("状態: {state}"))))
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(self.key_button(
                            "accept-proposal",
                            "提案どおり",
                            Some('p'),
                            Variant::Primary,
                            Msg::AcceptProposal,
                            cx,
                        ))
                        .child(self.key_button(
                            "correct",
                            "直す",
                            Some('c'),
                            Variant::Secondary,
                            Msg::StartCorrection,
                            cx,
                        ))
                        .children(
                            (it.source() == Source::Linear && it.notice().url.is_some()).then(
                                || {
                                    self.key_button(
                                        "copy-linear",
                                        "写して Linear で開く",
                                        Some('l'),
                                        Variant::Secondary,
                                        Msg::CopyToLinear,
                                        cx,
                                    )
                                },
                            ),
                        )
                        .child(div().flex_1())
                        .child(skip),
                )
            }
        };
        let correcting = self.correcting.as_ref() == Some(it.id());
        Some(body.when(correcting, |d| {
            let empty = self.correction.read(cx).value().trim().is_empty();
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(block_title(&p, "直す"))
                    .child(Textarea::new(&self.correction))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                button("remake", &p, Variant::Primary, empty)
                                    .child("作り直す")
                                    .when(!empty, |b| {
                                        b.on_click(self.on(Msg::SubmitCorrection, cx))
                                    }),
                            )
                            .child(
                                button("remake-cancel", &p, Variant::Ghost, false)
                                    .child("やめる")
                                    .on_click(self.on(Msg::CancelCorrection, cx)),
                            ),
                    ),
            )
        }))
    }

    /// 送れなかった + 再試行, above the queue while any Hermes or Slack reply failed.
    pub(crate) fn failed_banner(&self, cx: &Context<Self>) -> Option<Div> {
        let failed = self.failed_replies(cx);
        let entry = *failed.first()?;
        let p = self.pal();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mx(px(16.))
                .mt(px(12.))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(12.))
                .border_1()
                .border_color(p.danger)
                .child(icon("alert", 16., p.danger))
                .child(
                    div()
                        .text_size(px(TEXT_SM))
                        .text_color(p.danger)
                        .child(format!("送れなかった（{} 件）", failed.len())),
                )
                .child(div().flex_1())
                .child(self.key_button(
                    "retry-reply",
                    "再試行",
                    Some('t'),
                    Variant::Secondary,
                    Msg::RetryReply(entry),
                    cx,
                )),
        )
    }

    // ---------- settings ----------

    pub(crate) fn settings_live(
        &self,
        s: &Core,
        cx: &Context<Self>,
    ) -> Vec<(&'static str, Vec<Div>)> {
        let p = self.pal();
        let st = &self.status;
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
        let name = |n: &str, sub: Option<String>| {
            div()
                .flex()
                .flex_col()
                .child(div().font_weight(FontWeight::MEDIUM).child(n.to_string()))
                .children(sub.map(|v| meta(&p, v)))
                .into_any_element()
        };
        let link = |l: &LinkState| match l {
            LinkState::NoKey => "未設定".to_string(),
            LinkState::Unknown => "設定済み".to_string(),
            LinkState::Ok => "設定済み · 接続済み".to_string(),
            LinkState::Failing(_) => "設定済み · つながらない".to_string(),
        };
        let keys = self
            .key_inputs
            .iter()
            .map(|(secret, input)| {
                let (label, state) = match secret {
                    Secret::AnthropicApiKey => ("Anthropic API キー", link(&st.claude)),
                    Secret::LinearApiKey => ("Linear API キー", link(&st.linear)),
                    Secret::SlackUserToken => {
                        let state = match &st.slack {
                            LinkState::Failing(m) if m == "other-account" => {
                                "設定済み · 別のワークスペース・ユーザー".to_string()
                            }
                            other => link(other),
                        };
                        let who = s
                            .db()
                            .slack_account()
                            .map(|a| format!(" · {} · {}", a.team_name, a.user_name))
                            .unwrap_or_default();
                        ("Slack ユーザートークン", format!("{state}{who}"))
                    }
                    Secret::HermesWebhookSecret => ("", String::new()),
                };
                let set = match secret {
                    Secret::AnthropicApiKey => st.anthropic_key,
                    Secret::LinearApiKey => st.linear_key,
                    Secret::SlackUserToken => st.slack_key,
                    Secret::HermesWebhookSecret => false,
                };
                let source = match secret {
                    Secret::LinearApiKey => Some(Source::Linear),
                    Secret::SlackUserToken => Some(Source::Slack),
                    Secret::AnthropicApiKey | Secret::HermesWebhookSecret => None,
                };
                let problem = source.and_then(|src| match s.db().sources().get(src) {
                    Connection::NeedsReauth(o) => Some((src, auth_problem_text(&o.problem))),
                    Connection::Connected => None,
                });
                let reauth = problem.is_some();
                row(
                    name(label, Some(state)),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(reauth.then(|| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(TEXT_SM))
                                .text_color(p.danger)
                                .child(icon("alert", 14., p.danger))
                                .child("再認証が必要")
                                .children(problem.as_ref().map(|(_, why)| meta(&p, why.clone())))
                        }))
                        .children(problem.as_ref().map(|(src, _)| {
                            button(
                                SharedString::from(format!("reconnect-key-{}", secret.account())),
                                &p,
                                Variant::Secondary,
                                false,
                            )
                            .child("再接続")
                            .on_click(self.on(Msg::Reconnect(*src), cx))
                        }))
                        .child(div().w(px(260.)).child(Input::new(input)))
                        .child(
                            button(
                                SharedString::from(format!("save-{}", secret.account())),
                                &p,
                                Variant::Secondary,
                                false,
                            )
                            .child(if set { "置き換える" } else { "保存" })
                            .on_click(self.on(Msg::SaveKey(*secret), cx)),
                        )
                        .children(set.then(|| {
                            button(
                                SharedString::from(format!("delete-{}", secret.account())),
                                &p,
                                Variant::Ghost,
                                false,
                            )
                            .child("削除")
                            .on_click(self.on(Msg::DeleteKey(*secret), cx))
                        }))
                        .into_any_element(),
                )
            })
            .collect();
        let model = vec![row(
            name("モデル", None),
            div()
                .w(px(260.))
                .child(Select::new(&self.model_select).menu_width(px(260.)))
                .into_any_element(),
        )];
        let hermes_state = match &st.hermes {
            HermesState::Off => None,
            HermesState::Ready { version } => Some((false, version.clone())),
            HermesState::TooOld { version } => {
                Some((true, format!("{version} · v1.0.0 以上が必要")))
            }
            HermesState::NoCommand { .. } => Some((true, "hermes が見つからない".to_string())),
            HermesState::PortBusy { .. } => Some((true, "受け口を開けない".to_string())),
        };
        let copy = |id: &str, text: String| {
            button(
                SharedString::from(id.to_string()),
                &p,
                Variant::Secondary,
                false,
            )
            .child(icon("copy", 14., p.ink))
            .child("コピー")
            .on_click(self.on(Msg::Copy(text), cx))
        };
        let mut hermes = vec![
            row(
                name(
                    "Hermes と連携",
                    hermes_state.as_ref().map(|(_, t)| t.clone()),
                ),
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(
                        hermes_state
                            .as_ref()
                            .filter(|(bad, _)| *bad)
                            .map(|_| icon("alert", 14., p.danger)),
                    )
                    .child(
                        switch("hermes-on", &p, st.hermes_enabled)
                            .on_click(self.on(Msg::SetHermes(!st.hermes_enabled), cx)),
                    )
                    .into_any_element(),
            ),
            row(
                name("hermes コマンド", None),
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(260.)).child(Input::new(&self.hermes_command)))
                    .child(
                        button("hermes-command-save", &p, Variant::Secondary, false)
                            .child("保存")
                            .on_click(self.on(Msg::SaveHermesCommand, cx)),
                    )
                    .into_any_element(),
            ),
        ];
        if st.hermes_enabled {
            hermes.push(row(
                name("Webhook の URL", Some(st.webhook_url.clone())),
                copy("copy-webhook-url", st.webhook_url.clone()).into_any_element(),
            ));
            if let Some(secret) = &st.webhook_secret {
                hermes.push(row(
                    name("Webhook の secret", Some("•".repeat(16))),
                    copy("copy-webhook-secret", secret.clone()).into_any_element(),
                ));
            }
        }
        let _ = MONO;
        vec![("Hermes", hermes), ("API キー", keys), ("提案", model)]
    }
}
