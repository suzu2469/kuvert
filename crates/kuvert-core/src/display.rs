//! 画面に出す言葉と、ボタン・キーの並び（モックの ACT 表）。ドメインの外。判断はしない。
//!
//! 文言は design/app.js のまま（日本語、説明文なし）。

use crate::domain::apply_to_source::{ReplyPlan, plan_reply};
use crate::domain::choose_action::build_content;
use crate::domain::queue::{
    ActionKind, AuditEntry, AuthProblem, ConfirmCategory, Content, Item, ItemKind, Operation,
    Preview, Reflection, SnoozeOption, Source, UnconfirmedDraft, actions_for, is_snoozable,
};
use crate::domain::simple_types::Timestamp;
use crate::domain::summarize_inflow::{InflowSummary, Share};
use crate::sample::DailyInflow;
use crate::time::{hm, md};

pub struct SourceText {
    pub name: &'static str,
    /// アプリがグリフに引き当てるアイコンの名前
    pub icon: &'static str,
}

pub fn source_text(source: Source) -> SourceText {
    let (name, icon) = match source {
        Source::GitHub => ("GitHub", "github"),
        Source::Gmail => ("Gmail", "gmail"),
        Source::Slack => ("Slack", "slack"),
        Source::Linear => ("Linear", "linear"),
        Source::ClaudeCode => ("Claude Code", "claude"),
        Source::Hermes => ("Hermes", "hermes"),
    };
    SourceText { name, icon }
}

/// 設定の「送る前の確認」の行の名前（相手に届く操作の行はない。合意 1）
pub fn confirm_category_label(category: ConfirmCategory) -> &'static str {
    match category {
        ConfirmCategory::Agent => "エージェントへの回答",
        ConfirmCategory::Housekeeping => "片付け",
    }
}

/// 項目の詳細に並ぶボタン = 操作 OR スヌーズ OR 開く
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Act(ActionKind),
    Snooze,
    Open,
}

pub struct ButtonText {
    pub label: &'static str,
    pub icon: Option<&'static str>,
    pub key: Option<char>,
    /// 確認ダイアログの進めるボタン
    pub ok_label: &'static str,
    /// 監査ログの「操作」
    pub verb: &'static str,
    /// 主な操作から離して、控えめなボタンにする
    pub quiet: bool,
}

pub fn button_text(button: Button) -> ButtonText {
    let t = |label, icon, key, ok_label, verb| ButtonText {
        label,
        icon,
        key,
        ok_label,
        verb,
        quiet: false,
    };
    match button {
        Button::Act(kind) => match kind {
            ActionKind::Approve => t("承認", Some("check"), None, "承認する", "承認"),
            ActionKind::Merge => t("マージ", Some("merge"), None, "マージする", "マージ"),
            ActionKind::SendReply => t("送信", Some("send"), None, "送信する", "返信"),
            ActionKind::React => t(
                "リアクション",
                Some("thumb"),
                None,
                "付ける",
                "リアクション",
            ),
            ActionKind::Allow => t("許可", Some("check"), None, "許可する", "許可"),
            ActionKind::Deny => t("拒否", Some("x"), Some('d'), "拒否する", "拒否"),
            ActionKind::AllowForSession => ButtonText {
                quiet: true,
                ..t(
                    "このセッションでは常に許可",
                    None,
                    None,
                    "常に許可する",
                    "常に許可",
                )
            },
            ActionKind::AnswerAgent => t("回答する", Some("send"), None, "回答する", "回答"),
            ActionKind::SendInstruction => t("指示を送る", Some("send"), None, "送る", "次の指示"),
            ActionKind::Rerun => t(
                "失敗したジョブを再実行",
                Some("refresh"),
                None,
                "再実行する",
                "再実行",
            ),
            ActionKind::MarkDone => t("完了", Some("done"), Some('e'), "完了にする", "完了"),
            ActionKind::Archive => t(
                "アーカイブ",
                Some("archive"),
                Some('e'),
                "アーカイブする",
                "アーカイブ",
            ),
            ActionKind::ArchiveAll => t(
                "まとめてアーカイブ",
                Some("archive"),
                Some('e'),
                "アーカイブする",
                "アーカイブ",
            ),
        },
        Button::Snooze => t("スヌーズ", Some("clock"), Some('s'), "", "スヌーズ"),
        Button::Open => t("開く", Some("external"), Some('o'), "", ""),
    }
}

/// 元のページを開けるか（モックの「開く」があった種類）
pub fn opens_source(kind: ItemKind) -> bool {
    match kind {
        ItemKind::Review
        | ItemKind::Mail
        | ItemKind::Issue
        | ItemKind::Ci
        | ItemKind::MergeReady
        | ItemKind::Bundle => true,
        ItemKind::Permission
        | ItemKind::Thread
        | ItemKind::Clarify
        | ItemKind::TurnEnded
        | ItemKind::AgentStopped => false,
    }
}

/// 項目のボタン: 種類で選べる操作（主な操作が先頭）、スヌーズ、開く
pub fn buttons(item: &Item) -> Vec<Button> {
    let kind = item.kind();
    actions_for(kind)
        .iter()
        .map(|k| Button::Act(*k))
        .chain(is_snoozable(kind).then_some(Button::Snooze))
        .chain(opens_source(kind).then_some(Button::Open))
        .collect()
}

/// ボタンに出すキー。主な操作は A
pub fn key_for(item: &Item, button: Button) -> Option<char> {
    if buttons(item).first() == Some(&button) {
        Some('a')
    } else {
        button_text(button).key
    }
}

/// キーで押すボタン（A = 主な操作。ほかは表のキー。主な操作も表のキーで押せる）
pub fn button_for_key(item: &Item, key: char) -> Option<Button> {
    let all = buttons(item);
    if key == 'a' {
        return all.first().copied();
    }
    all.into_iter().find(|b| button_text(*b).key == Some(key))
}

/// ボタンの文字
pub fn button_label(item: &Item, button: Button) -> String {
    match (button, item.source()) {
        (Button::Open, Source::Slack) => "Slack で開く".to_string(),
        _ => button_text(button).label.to_string(),
    }
}

/// 再認証が必要な理由（合意 C8）
pub fn auth_problem_text(problem: &AuthProblem) -> String {
    match problem {
        AuthProblem::TokenRejected(code) => format!("トークンが無効（{code}）"),
        AuthProblem::ScopeMissing(scope) => format!("権限が足りない（{scope}）"),
    }
}

/// 今押せるか（送信は空でない下書き、回答は選択肢すべて。判断は「操作の中身を作る」と同じ）
pub fn is_ready(item: &Item, button: Button) -> bool {
    match button {
        Button::Act(kind) => build_content(item, kind).is_ok(),
        Button::Snooze | Button::Open => true,
    }
}

pub fn snooze_label(option: SnoozeOption) -> &'static str {
    match option {
        SnoozeOption::InOneHour => "1 時間後",
        SnoozeOption::Tonight => "今夜",
        SnoozeOption::TomorrowMorning => "明日の朝",
        SnoozeOption::NextWeek => "来週",
    }
}

/// スヌーズのメニューの右側（16:00、20:00、12/16 9:00）
pub fn snooze_when(option: SnoozeOption, until: Timestamp) -> String {
    match option {
        SnoozeOption::InOneHour | SnoozeOption::Tonight => hm(until.millis()),
        SnoozeOption::TomorrowMorning | SnoozeOption::NextWeek => {
            format!("{} {}", md(until.millis()), hm(until.millis()))
        }
    }
}

/// 監査ログの「操作」
pub fn verb(operation: &Operation) -> String {
    match operation {
        Operation::Act { kind, .. } => button_text(Button::Act(*kind)).verb.to_string(),
        Operation::SnoozeUntil { option, .. } => format!("スヌーズ（{}）", snooze_label(*option)),
    }
}

/// 監査ログの「外部への反映」。Hermes にも Slack にも送らない操作は「反映しない」
pub fn reflection_text(entry: &AuditEntry) -> &'static str {
    match (plan_reply(entry), entry.reflection()) {
        (ReplyPlan::NoSend, _) => "反映しない",
        (ReplyPlan::SendToHermes(_) | ReplyPlan::SendToSlack(_), Reflection::NotReflected) => {
            "送信待ち"
        }
        (ReplyPlan::SendToHermes(_) | ReplyPlan::SendToSlack(_), Reflection::Reflected) => "届いた",
        (ReplyPlan::SendToHermes(_) | ReplyPlan::SendToSlack(_), Reflection::SendFailed) => {
            "送れなかった"
        }
        (ReplyPlan::SendToHermes(_) | ReplyPlan::SendToSlack(_), Reflection::NotAnswerable) => {
            "答えられなかった"
        }
        (ReplyPlan::SendToHermes(_) | ReplyPlan::SendToSlack(_), Reflection::Unconfirmed) => {
            "届いたか分からない"
        }
    }
}

/// 確認ダイアログに出すもの
pub struct ConfirmView {
    pub title: String,
    pub rows: Vec<(String, String)>,
    /// 確定する本文（返信）。見せた中身そのもの
    pub body: Option<String>,
    pub ok_label: &'static str,
    pub destructive: Option<String>,
}

pub fn confirm_view(preview: &Preview) -> ConfirmView {
    let item = preview.item();
    let button = Button::Act(preview.kind());
    let primary = actions_for(item.kind()).first() == Some(&preview.kind());
    let destructive = item.destructive().map(|d| d.as_str().to_string());
    let (title, rows) = match (&item.notice().confirm, primary) {
        (Some(c), true) => (c.title.clone(), c.rows.clone()),
        (Some(_), false) | (None, true) | (None, false) => {
            let label = button_label(item, button);
            let mut rows = vec![
                ("操作".to_string(), label.clone()),
                ("対象".to_string(), item.notice().reference.clone()),
            ];
            if let Content::Reaction(r) = preview.content() {
                rows.push(("絵文字".to_string(), format!("{} {}", r.emoji(), r.name())));
            }
            if let Some(d) = &destructive {
                rows.push(("破壊的変更".to_string(), d.clone()));
            }
            (label, rows)
        }
    };
    let body = match preview.content() {
        Content::ReplyBody(text) => Some(text.as_str().to_string()),
        Content::Instruction(text) => Some(text.as_str().to_string()),
        Content::NoContent | Content::AgentAnswers(_) | Content::Reaction(_) => None,
    };
    ConfirmView {
        title,
        rows,
        body,
        ok_label: button_text(button).ok_label,
        destructive,
    }
}

/// 下書きを編集した文字数（取り込みの文面からのレーベンシュタイン距離）
pub fn edit_count(draft: &UnconfirmedDraft) -> usize {
    levenshtein(draft.original(), draft.text())
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    if a == b {
        return 0;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(sub);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// 割合の表示。割合なし（流入が 0 件）は「—」（合意 5）
pub fn share_text(share: Share) -> String {
    match share {
        Share::Percent(p) => format!("{}%", p.value()),
        Share::NoShare => "—".to_string(),
    }
}

/// 下書きの口調（表示の設定。動作は変えない）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Polite,
    Brief,
}

impl Tone {
    pub fn label(self) -> &'static str {
        match self {
            Tone::Polite => "丁寧",
            Tone::Brief => "簡潔",
        }
    }
}

pub struct SourceRow {
    pub source: Source,
    /// 1 日平均、小数1桁（`11.4`）
    pub per_day: String,
    pub total: u64,
    pub share: Share,
}

/// 流入の画面
pub struct InflowPage {
    /// `11/18 – 12/15 · 28 日`
    pub range: String,
    pub summary: InflowSummary,
    pub baseline_inbox_zero_min: u32,
    /// 日ごと: (合計 / 最大, 要対応 / 合計)
    pub bars: Vec<(f32, f32)>,
    /// 0・7・14・21・27 日目の日付
    pub axis: Vec<String>,
    pub per_source: Vec<SourceRow>,
}

pub fn inflow_page(
    summary: InflowSummary,
    daily: &[DailyInflow],
    baseline_inbox_zero_min: u32,
) -> InflowPage {
    let max = daily
        .iter()
        .map(|d| d.count.total)
        .max()
        .unwrap_or(0)
        .max(1);
    let range = match (daily.first(), daily.last()) {
        (Some(a), Some(b)) => format!(
            "{} – {} · {} 日",
            md(a.date.millis()),
            md(b.date.millis()),
            daily.len()
        ),
        _ => String::new(),
    };
    let days = summary.days.max(1) as f64;
    let per_source = summary
        .per_source()
        .iter()
        .map(|(source, s)| SourceRow {
            source: *source,
            per_day: format!("{:.1}", s.total as f64 / days),
            total: s.total,
            share: s.share,
        })
        .collect();
    InflowPage {
        range,
        bars: daily
            .iter()
            .map(|d| {
                let needs = if d.count.total == 0 {
                    0.0
                } else {
                    d.count.needs as f32 / d.count.total as f32
                };
                (d.count.total as f32 / max as f32, needs)
            })
            .collect(),
        axis: [0, 7, 14, 21, 27]
            .iter()
            .filter_map(|&i| daily.get(i).map(|d| md(d.date.millis())))
            .collect(),
        per_source,
        summary,
        baseline_inbox_zero_min,
    }
}
