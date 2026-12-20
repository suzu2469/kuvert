//! 表示のクエリ（絞り込み・検索・並び順）、サンプルの読み込み、画面の状態とワークフローのつなぎ、表示の言葉。
//! design/test/flow.mjs のうち、ワークフローの仕様の外にあるものをここに残す。

use kuvert_core::command::WorkflowError;
use kuvert_core::display::{
    self, Button, button_for_key, buttons, confirm_category_label, confirm_view, edit_count,
    is_ready, key_for, share_text, snooze_label, snooze_when, verb,
};
use kuvert_core::domain::answer_confirmation::ConfirmationAnswer;
use kuvert_core::domain::choose_action::ChooseActionError;
use kuvert_core::domain::queue::{
    ActionKind, Awaiting, ConfirmCategory, EntryState, ItemBody, Question, QuestionAnswer,
    SnoozeOption, Source,
};
use kuvert_core::domain::reconnect_source::ReauthResult;
use kuvert_core::domain::simple_types::{Grace, ItemId, Timestamp};
use kuvert_core::domain::summarize_inflow::Share;
use kuvert_core::domain::visible_items::Sort;
use kuvert_core::engine::MemoryEngine;
use kuvert_core::sample::SampleData;
use kuvert_core::session::{Menu, Mode, View};

type Session = kuvert_core::session::Session<MemoryEngine>;
use kuvert_core::time;

fn session() -> Session {
    Session::sample(SampleData::bundled().unwrap())
}

fn t0(s: &Session) -> Timestamp {
    s.sample_now().unwrap()
}

fn id(s: &str) -> ItemId {
    ItemId::parse(s).unwrap()
}

fn sel(s: &Session) -> &str {
    s.selected().map_or("", ItemId::as_str)
}

fn ids(s: &Session) -> Vec<&str> {
    s.visible().iter().map(|i| i.id().as_str()).collect()
}

fn open(s: &mut Session, item: &str) {
    s.set_filter(None);
    s.open(&id(item));
    assert_eq!(s.current().map(|i| i.id().as_str()), Some(item));
}

#[test]
fn lands_on_the_whole_list_with_hermes_first_then_oldest() {
    let s = session();
    assert_eq!(s.view(), View::Queue);
    assert_eq!(s.mode(), Mode::List);
    assert_eq!(s.sort(), Sort::HermesFirst);
    assert_eq!(
        ids(&s),
        [
            "hm-db",
            "gm-billing",
            "gh-88",
            "gh-305",
            "ln-214",
            "gm-meeting",
            "sl-release",
            "gh-142",
            "cc-migrate"
        ]
    );
    assert_eq!(sel(&s), "hm-db");
    assert_eq!(s.banners(), [Source::Linear], "Linear cannot be fetched");
}

#[test]
fn sample_parses_every_kind_into_its_body() {
    let sample = SampleData::bundled().unwrap();
    let kind = |i: &str| match sample
        .items
        .iter()
        .find(|it| it.id().as_str() == i)
        .unwrap()
        .body()
    {
        ItemBody::Permission { .. } => "permission",
        ItemBody::Review { .. } => "review",
        ItemBody::Thread { .. } => "thread",
        ItemBody::Mail { .. } => "mail",
        ItemBody::Clarify { .. } => "clarify",
        ItemBody::Issue { .. } => "issue",
        ItemBody::Ci { .. } => "ci",
        ItemBody::MergeReady { .. } => "merge",
        ItemBody::Bundle { .. } => "bundle",
        ItemBody::TurnEnded { .. } => "turn",
        ItemBody::AgentStopped { .. } => "stopped",
    };
    for (i, k) in [
        ("cc-migrate", "permission"),
        ("gh-142", "review"),
        ("sl-release", "thread"),
        ("hm-db", "clarify"),
        ("gm-meeting", "mail"),
        ("ln-214", "issue"),
        ("gh-305", "ci"),
        ("gh-88", "merge"),
        ("gm-billing", "bundle"),
    ] {
        assert_eq!(kind(i), k, "{i}");
    }
    let mig = sample
        .items
        .iter()
        .find(|it| it.id().as_str() == "cc-migrate")
        .unwrap();
    assert_eq!(
        mig.destructive().map(|d| d.as_str()),
        Some("DROP TABLE 1 件")
    );
    assert_eq!(mig.notice().props.len(), 5);
    assert_eq!(sample.history.len(), 3);
    assert_eq!(sample.via.len(), 6);
    assert_eq!(sample.daily.len(), 28);
    assert!(
        SampleData::parse("{}").is_err(),
        "a malformed sample is an error, not a panic"
    );
    assert!(
        SampleData::parse(&include_str!("../sample.json").replace("\"github\"", "\"gitlab\""))
            .is_err()
    );
}

#[test]
fn j_k_move_and_open_follows_in_detail() {
    let mut s = session();
    s.step(1);
    assert_eq!(sel(&s), "gm-billing");
    s.step(-1);
    s.step(-1);
    assert_eq!(sel(&s), "hm-db", "stops at the top");
    s.step(1);
    s.open(&id("gh-88"));
    assert_eq!(s.mode(), Mode::Detail);
    assert_eq!(s.position(), Some((3, 9)));
    s.step(1);
    assert_eq!((s.mode(), sel(&s)), (Mode::Detail, "gh-305"));
    s.back();
    assert_eq!((s.mode(), sel(&s)), (Mode::List, "gh-305"));
}

#[test]
fn filter_search_and_sort() {
    let mut s = session();
    s.set_filter(Some(Source::GitHub));
    assert_eq!(ids(&s), ["gh-88", "gh-305", "gh-142"]);
    assert!(
        s.banners().is_empty(),
        "banner only for the filtered source"
    );
    assert_eq!(sel(&s), "gh-88");
    s.set_filter(Some(Source::Linear));
    assert_eq!(s.banners(), [Source::Linear]);
    s.set_filter(None);
    assert_eq!(s.visible().len(), 9);

    s.set_query(" db ".into());
    assert_eq!(ids(&s), ["hm-db", "gh-305"]);
    assert_eq!(sel(&s), "hm-db", "selection follows the visible list");
    s.set_query("該当なし".into());
    assert!(s.visible().is_empty() && s.selected().is_none());
    s.set_query("migrate".into());
    assert_eq!(
        ids(&s),
        Vec::<&str>::new(),
        "the untrusted body (command) is not searched"
    );
    s.set_query(String::new());

    s.set_sort(Sort::Newest);
    assert_eq!(s.visible()[0].id().as_str(), "cc-migrate");
    s.set_sort(Sort::Oldest);
    assert_eq!(s.visible()[0].id().as_str(), "gm-billing");
    s.set_sort(Sort::BySource);
    assert_eq!(
        ids(&s),
        [
            "gh-142",
            "gh-305",
            "gh-88",
            "gm-meeting",
            "gm-billing",
            "sl-release",
            "ln-214",
            "cc-migrate",
            "hm-db"
        ]
    );
}

#[test]
fn choosing_commits_and_selects_the_next_visible_item() {
    let mut s = session();
    let now = t0(&s);
    open(&mut s, "gh-142");
    s.choose_action(ActionKind::Approve, &now).unwrap();
    assert!(
        matches!(s.db().awaiting(), Awaiting::Showing(_)),
        "approve always asks"
    );
    assert_eq!((s.mode(), sel(&s)), (Mode::Detail, "gh-142"));
    s.answer_confirmation(ConfirmationAnswer::Proceed, &now)
        .unwrap();
    assert_eq!(s.db().queue().len(), 8);
    assert_eq!(
        (s.mode(), sel(&s)),
        (Mode::Detail, "cc-migrate"),
        "stays in detail on the item now at the same place"
    );
    let p = s.pending().unwrap();
    assert_eq!(p.item().id().as_str(), "gh-142");
    assert_eq!(p.ends_at(), now.plus_secs(10));
    assert_eq!(verb(p.operation()), "承認");
}

#[test]
fn committing_the_last_visible_item_returns_to_the_list() {
    let mut s = session();
    let now = t0(&s);
    s.set_filter(Some(Source::Hermes));
    s.open(&id("hm-db"));
    s.open_snooze_menu();
    assert_eq!(s.menu(), &Menu::Snooze(id("hm-db")));
    s.snooze(SnoozeOption::InOneHour, &now).unwrap();
    assert_eq!(s.menu(), &Menu::Closed);
    assert_eq!((s.mode(), s.selected()), (Mode::List, None));
}

#[test]
fn undo_restores_the_item_and_selects_it() {
    let mut s = session();
    let now = t0(&s);
    let before = s.db().queue().to_vec();
    open(&mut s, "ln-214");
    s.choose_action(ActionKind::MarkDone, &now).unwrap();
    s.undo(&now.plus_millis(500)).unwrap();
    assert_eq!(s.db().queue(), &before[..]);
    assert_eq!(sel(&s), "ln-214");
    assert_eq!(s.db().log()[0].state(), EntryState::Undone);
    assert_eq!(s.processed(), 0);
    assert!(
        s.undo(&now.plus_millis(600)).is_err(),
        "nothing left to undo"
    );
}

#[test]
fn tick_finalizes_after_the_configured_grace_and_wakes_snoozed_items() {
    let mut s = session();
    let now = t0(&s);
    s.set_grace(Grace::ThirtySeconds);
    open(&mut s, "ln-214");
    s.choose_action(ActionKind::MarkDone, &now).unwrap();
    assert!(!s.tick(&now.plus_secs(29)));
    assert!(s.pending().is_some(), "the setting lengthened the window");
    assert!(s.tick(&now.plus_secs(30)));
    assert!(s.pending().is_none());
    assert_eq!(s.db().log()[0].state(), EntryState::Finalized);

    open(&mut s, "gh-305");
    s.open_snooze_menu();
    s.snooze(SnoozeOption::InOneHour, &now).unwrap();
    s.tick(&now.plus_secs(30));
    assert!(s.db().find_in_queue(&id("gh-305")).is_none());
    assert_eq!(s.db().snoozed().len(), 1);
    assert!(s.tick(&now.plus_secs(3600)), "the snooze is over");
    assert!(s.db().find_in_queue(&id("gh-305")).is_some());
}

#[test]
fn reply_and_meeting_actions_always_ask_and_settings_have_no_rows_for_them() {
    let mut s = session();
    let now = t0(&s);
    for cat in ConfirmCategory::ALL {
        s.set_confirm(cat, false);
    }
    let labels: Vec<&str> = ConfirmCategory::ALL
        .iter()
        .map(|c| confirm_category_label(*c))
        .collect();
    assert_eq!(labels, ["エージェントへの回答", "片付け"]);
    for (item, kind) in [
        ("gm-meeting", ActionKind::SendReply),
        ("sl-release", ActionKind::React),
        ("gh-142", ActionKind::Approve),
        ("gh-88", ActionKind::Merge),
    ] {
        open(&mut s, item);
        if kind == ActionKind::React {
            s.pick_reaction("+1");
        }
        s.choose_action(kind, &now).unwrap();
        assert!(matches!(s.db().awaiting(), Awaiting::Showing(_)), "{item}");
        s.answer_confirmation(ConfirmationAnswer::Cancel, &now)
            .unwrap();
    }
    assert!(s.db().log().is_empty());
}

#[test]
fn destructive_allow_shows_the_destructive_row() {
    let mut s = session();
    let now = t0(&s);
    open(&mut s, "cc-migrate");
    s.choose_action(ActionKind::AllowForSession, &now).unwrap();
    let Awaiting::Showing(preview) = s.db().awaiting() else {
        panic!("destructive allow asks");
    };
    let view = confirm_view(preview);
    assert_eq!(view.title, "このセッションでは常に許可");
    assert!(view.rows.iter().any(|(_, v)| v == "DROP TABLE 1 件"));
    assert_eq!(view.ok_label, "常に許可する");
    s.answer_confirmation(ConfirmationAnswer::Cancel, &now)
        .unwrap();
    s.choose_action(ActionKind::Allow, &now).unwrap();
    let Awaiting::Showing(preview) = s.db().awaiting() else {
        panic!("destructive allow asks");
    };
    assert_eq!(
        confirm_view(preview).title,
        "マイグレーションの実行を許可する"
    );
}

#[test]
fn send_needs_a_draft_and_the_dialog_shows_the_edited_text() {
    let mut s = session();
    let now = t0(&s);
    open(&mut s, "gm-meeting");
    let draft = |s: &Session| s.current().unwrap().draft().unwrap().clone();
    assert_eq!(edit_count(&draft(&s)), 0);
    s.edit_draft("  \n".into());
    assert!(!is_ready(
        s.current().unwrap(),
        Button::Act(ActionKind::SendReply)
    ));
    assert_eq!(
        s.choose_action(ActionKind::SendReply, &now),
        Err(WorkflowError::ChooseAction(ChooseActionError::BlankReply))
    );
    let original = draft(&s).original().to_string();
    s.edit_draft(format!("{original}\n追伸です"));
    assert_eq!(edit_count(&draft(&s)), 5);
    s.choose_action(ActionKind::SendReply, &now).unwrap();
    let Awaiting::Showing(preview) = s.db().awaiting() else {
        panic!("send always asks");
    };
    let view = confirm_view(preview);
    assert_eq!(view.title, "メールを送る");
    assert!(view.body.unwrap().ends_with("追伸です"));
    s.answer_confirmation(ConfirmationAnswer::Proceed, &now)
        .unwrap();
    assert_eq!(verb(s.pending().unwrap().operation()), "返信");
    assert_eq!(
        (s.mode(), sel(&s)),
        (Mode::Detail, "sl-release"),
        "the next item opens"
    );
}

#[test]
fn answer_waits_for_every_choice() {
    let mut s = session();
    let now = t0(&s);
    open(&mut s, "hm-db");
    assert_eq!(
        s.choose_action(ActionKind::AnswerAgent, &now),
        Err(WorkflowError::ChooseAction(
            ChooseActionError::UnansweredQuestions
        ))
    );
    s.answer_question(0, QuestionAnswer::Pick(1));
    s.answer_question(1, QuestionAnswer::Pick(0));
    s.answer_question(2, QuestionAnswer::Write("特になし".into()));
    let item = s.current().unwrap();
    assert!(matches!(&item.questions()[2], Question::Free { text, .. } if text == "特になし"));
    assert!(is_ready(item, Button::Act(ActionKind::AnswerAgent)));
    s.choose_action(ActionKind::AnswerAgent, &now).unwrap();
    assert_eq!(verb(s.pending().unwrap().operation()), "回答");
}

#[test]
fn snooze_menu_offers_tonight_only_before_eight() {
    let s = session();
    let now = t0(&s);
    let labels: Vec<String> = s
        .snooze_options(now)
        .into_iter()
        .map(|(o, until)| format!("{} {}", snooze_label(o), snooze_when(o, until)))
        .collect();
    assert_eq!(
        labels,
        [
            "1 時間後 16:00",
            "今夜 20:00",
            "明日の朝 12/16 9:00",
            "来週 12/21 9:00"
        ]
    );
    let late = now.plus_secs(5 * 3600);
    let offered: Vec<SnoozeOption> = s.snooze_options(late).into_iter().map(|(o, _)| o).collect();
    assert!(!offered.contains(&SnoozeOption::Tonight));
    assert_eq!(offered.len(), 3);
}

#[test]
fn snooze_is_logged_with_the_option() {
    let mut s = session();
    let now = t0(&s);
    open(&mut s, "ln-214");
    s.open_snooze_menu();
    s.snooze(SnoozeOption::TomorrowMorning, &now).unwrap();
    assert_eq!(verb(s.db().log()[0].operation()), "スヌーズ（明日の朝）");
    open(&mut s, "gm-billing");
    s.open_snooze_menu();
    assert_eq!(s.menu(), &Menu::Closed, "a bundle cannot be snoozed");
}

#[test]
fn clearing_everything_reaches_inbox_zero() {
    let mut s = session();
    let mut now = t0(&s);
    while let Some(item) = s.current() {
        now = now.plus_millis(100);
        let snoozable = buttons(item).contains(&Button::Snooze);
        if snoozable {
            s.open_snooze_menu();
            s.snooze(SnoozeOption::InOneHour, &now).unwrap();
        } else {
            let Some(Button::Act(kind)) = button_for_key(item, 'e') else {
                panic!("E archives the bundle");
            };
            s.choose_action(kind, &now).unwrap();
        }
    }
    s.tick(&now.plus_secs(10));
    assert!(s.db().queue().is_empty() && s.visible().is_empty());
    assert_eq!((s.mode(), s.selected()), (Mode::List, None));
    assert_eq!(s.processed(), 9);
    assert!(
        s.db()
            .log()
            .iter()
            .all(|e| e.state() == EntryState::Finalized)
    );
}

#[test]
fn reconnect_clears_the_broken_source() {
    let mut s = session();
    assert_eq!(s.broken_sources(), [Source::Linear]);
    s.reconnect(Source::Linear, ReauthResult::ReauthSucceeded, &t0(&s))
        .unwrap();
    assert!(s.banners().is_empty());
    assert!(s.broken_sources().is_empty());
    assert!(
        s.reconnect(Source::Linear, ReauthResult::ReauthSucceeded, &t0(&s))
            .is_err()
    );
}

#[test]
fn keys_menu_and_views() {
    let mut s = session();
    s.show_keys();
    assert_eq!(s.menu(), &Menu::Keys);
    s.close_menu();
    s.open(&id("gh-142"));
    s.set_view(View::Log);
    assert_eq!(s.view(), View::Log);
    s.set_view(View::Queue);
    assert_eq!(s.mode(), Mode::List, "the queue view lands on the list");
}

#[test]
fn item_keys_and_labels() {
    let s = session();
    let item = |i: &str| s.db().find_in_queue(&id(i)).unwrap();
    let review = item("gh-142");
    assert_eq!(
        buttons(review),
        [
            Button::Act(ActionKind::Approve),
            Button::Act(ActionKind::MarkDone),
            Button::Snooze,
            Button::Open
        ]
    );
    assert_eq!(key_for(review, Button::Act(ActionKind::Approve)), Some('a'));
    assert_eq!(
        key_for(review, Button::Act(ActionKind::MarkDone)),
        Some('e')
    );
    assert_eq!(button_for_key(review, 's'), Some(Button::Snooze));
    assert_eq!(
        buttons(item("ln-214")),
        [
            Button::Act(ActionKind::MarkDone),
            Button::Snooze,
            Button::Open
        ]
    );
    assert_eq!(
        button_for_key(item("cc-migrate"), 'd'),
        Some(Button::Act(ActionKind::Deny))
    );
    assert!(!buttons(item("sl-release")).contains(&Button::Open));
    assert!(!buttons(item("gm-billing")).contains(&Button::Snooze));
    assert_eq!(
        time::wait_text(
            review.received_at().millis(),
            s.sample_now().unwrap().millis()
        ),
        "35 分待ち"
    );
}

#[test]
fn log_never_says_it_sent() {
    let mut s = session();
    let now = t0(&s);
    open(&mut s, "sl-release");
    s.choose_action(ActionKind::SendReply, &now).unwrap();
    s.answer_confirmation(ConfirmationAnswer::Proceed, &now)
        .unwrap();
    let verbs: Vec<String> = s
        .db()
        .log()
        .iter()
        .map(|e| verb(e.operation()))
        .chain(s.history().iter().map(|e| e.verb.clone()))
        .collect();
    for v in verbs {
        for word in ["送りました", "送信しました", "送信済み", "送信完了"] {
            assert!(!v.contains(word));
        }
    }
}

#[test]
fn inflow_matches_the_mock() {
    let s = session();
    let page = s.inflow().unwrap();
    let m = &page.summary;
    assert_eq!(m.days, 28);
    assert_eq!(page.bars.len(), 28);
    assert_eq!(page.range, "11/18 – 12/15 · 28 日");
    assert_eq!(
        (
            m.median_total,
            share_text(m.needs_share),
            m.median_needs,
            m.median_targets
        ),
        (38, "19%".to_string(), 7, 15)
    );
    assert_eq!(page.baseline_inbox_zero_min, 52);
    let gh = &page.per_source[0];
    assert_eq!(
        (gh.per_day.as_str(), gh.total, share_text(gh.share)),
        ("9.1", 256, "28%".to_string())
    );
    let hermes = &page.per_source[5];
    assert_eq!(
        (
            hermes.per_day.as_str(),
            hermes.total,
            share_text(hermes.share)
        ),
        ("0.8", 22, "2%".to_string())
    );
    assert_eq!(page.axis.len(), 5);
    assert_eq!(
        share_text(Share::NoShare),
        "—",
        "no inflow shows a dash (agreement 5)"
    );
    let _ = display::Tone::Polite.label();
}
