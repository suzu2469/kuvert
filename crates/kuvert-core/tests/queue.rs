//! Behaviour of the queue, ported from the domain checks in design/test/flow.mjs.

use kuvert_core::*;

const T0: u64 = 1_000_000;

fn state() -> State {
    State::new(Sample::bundled())
}

fn id(s: &str) -> ItemId {
    ItemId(s.to_string())
}

fn sel(s: &State) -> &str {
    s.selected().map_or("", |i| i.0.as_str())
}

fn open(s: &mut State, item: &str) {
    s.dispatch(Command::SetFilter(None), T0);
    s.dispatch(Command::Open(id(item)), T0);
    assert_eq!(s.current().map(|i| i.id.0.as_str()), Some(item));
}

fn live_log(s: &State) -> Vec<&LogEntry> {
    s.log().iter().filter(|e| e.live).collect()
}

#[test]
fn lands_on_the_whole_list_with_the_newest_selected() {
    let s = state();
    assert_eq!(s.visible().len(), 9);
    assert_eq!(s.view(), View::Queue);
    assert_eq!(s.mode(), Mode::List);
    assert_eq!(sel(&s), "cc-migrate");
    assert_eq!(s.banners().len(), 1, "Linear cannot be fetched");
}

#[test]
fn sample_parses_every_kind_into_its_body() {
    let s = state();
    let kind = |i: &str| match &s.item(&id(i)).unwrap().body {
        Body::Permission { .. } => "permission",
        Body::Review { .. } => "review",
        Body::Thread { .. } => "thread",
        Body::Mail { .. } => "mail",
        Body::Clarify { .. } => "clarify",
        Body::Issue { .. } => "issue",
        Body::Ci { .. } => "ci",
        Body::Merge { .. } => "merge",
        Body::Bundle { .. } => "bundle",
    };
    let pairs = [
        ("cc-migrate", "permission"),
        ("gh-142", "review"),
        ("sl-release", "thread"),
        ("hm-db", "clarify"),
        ("gm-meeting", "mail"),
        ("ln-214", "issue"),
        ("gh-305", "ci"),
        ("gh-88", "merge"),
        ("gm-billing", "bundle"),
    ];
    for (i, k) in pairs {
        assert_eq!(kind(i), k, "{i}");
    }
    let mig = s.item(&id("cc-migrate")).unwrap();
    assert_eq!(mig.destructive.as_deref(), Some("DROP TABLE 1 件"));
    assert_eq!(mig.props.len(), 5);
    let ci = s.item(&id("gh-305")).unwrap();
    assert!(
        matches!(&ci.body, Body::Ci { checks, more: 7 } if checks.iter().filter(|c| !c.ok).count() == 2)
    );
    let clarify = s.item(&id("hm-db")).unwrap().body.questions().unwrap();
    assert!(matches!(clarify[2], Question::Free { .. }));
    assert_eq!(s.log().len(), 3);
    assert!(s.log().iter().all(|e| !e.live));
    assert_eq!(s.sources().len(), 6);
    assert!(
        Sample::parse("{}").is_err(),
        "a malformed sample is an error, not a panic"
    );
}

#[test]
fn j_k_move_and_open_follows_in_detail() {
    let mut s = state();
    s.dispatch(Command::Step(1), T0);
    assert_eq!(sel(&s), "gh-142");
    s.dispatch(Command::Step(-1), T0);
    s.dispatch(Command::Step(-1), T0);
    assert_eq!(sel(&s), "cc-migrate", "stops at the top");
    s.dispatch(Command::Step(1), T0);
    s.dispatch(Command::Open(id("gh-142")), T0);
    assert_eq!(s.mode(), Mode::Detail);
    assert_eq!(s.position(), Some((2, 9)));
    s.dispatch(Command::Step(1), T0);
    assert_eq!((s.mode(), sel(&s)), (Mode::Detail, "sl-release"));
    s.dispatch(Command::Back, T0);
    assert_eq!((s.mode(), sel(&s)), (Mode::List, "sl-release"));
}

#[test]
fn confirm_gating_follows_the_settings() {
    let mut s = state();
    open(&mut s, "gh-142");
    s.dispatch(Command::Run(ActionId::Approve), T0);
    assert_eq!(
        s.overlay(),
        &Overlay::Confirm {
            item: id("gh-142"),
            action: ActionId::Approve
        }
    );
    let spec = s.current().unwrap().confirm_spec(ActionId::Approve);
    assert!(
        spec.rows.iter().any(|(_, v)| v == "mika-dev"),
        "shows who is notified"
    );
    s.dispatch(Command::Cancel, T0);

    // approvals set to 確認しない: commits directly
    s.dispatch(
        Command::SetSetting(Setting::Confirm(ConfirmCat::Approve, false)),
        T0,
    );
    s.dispatch(Command::SetView(View::Queue), T0);
    open(&mut s, "gh-142");
    s.dispatch(Command::Run(ActionId::Approve), T0);
    assert_eq!(s.overlay(), &Overlay::None);
    assert_eq!(live_log(&s)[0].verb, "承認");

    // agent answers default to 確認しない: deny goes straight through...
    open(&mut s, "cc-migrate");
    s.dispatch(
        Command::SetSetting(Setting::Confirm(ConfirmCat::Agent, true)),
        T0,
    );
    s.dispatch(Command::SetView(View::Queue), T0);
    open(&mut s, "cc-migrate");
    s.dispatch(Command::Run(ActionId::Deny), T0);
    assert!(
        matches!(
            s.overlay(),
            Overlay::Confirm {
                action: ActionId::Deny,
                ..
            }
        ),
        "the setting now asks first"
    );
}

#[test]
fn destructive_allow_always_confirms() {
    let mut s = state();
    assert!(!s.settings().confirms(ConfirmCat::Agent));
    open(&mut s, "cc-migrate");
    for a in [ActionId::Allow, ActionId::AllowSession] {
        s.dispatch(Command::Run(a), T0);
        assert!(matches!(s.overlay(), Overlay::Confirm { action, .. } if *action == a));
        s.dispatch(Command::Cancel, T0);
    }
    let spec = s.current().unwrap().confirm_spec(ActionId::Allow);
    assert!(spec.rows.iter().any(|(_, v)| v == "DROP TABLE 1 件"));
    // deny is not destructive and agent answers do not ask
    s.dispatch(Command::Run(ActionId::Deny), T0);
    assert_eq!(s.overlay(), &Overlay::None);
    assert_eq!(live_log(&s)[0].verb, "拒否");
}

#[test]
fn picker_and_external_never_confirm() {
    let mut s = state();
    s.dispatch(
        Command::SetSetting(Setting::Confirm(ConfirmCat::House, true)),
        T0,
    );
    s.dispatch(Command::SetView(View::Queue), T0);
    open(&mut s, "gh-142");
    s.dispatch(Command::Run(ActionId::Snooze), T0);
    assert_eq!(s.overlay(), &Overlay::Snooze { item: id("gh-142") });
    s.dispatch(Command::Cancel, T0);
    s.dispatch(Command::Run(ActionId::Open), T0);
    assert_eq!(s.overlay(), &Overlay::None);
    assert_eq!(s.items().len(), 9);
    // house actions now ask
    s.dispatch(Command::Run(ActionId::Done), T0);
    assert!(matches!(
        s.overlay(),
        Overlay::Confirm {
            action: ActionId::Done,
            ..
        }
    ));
}

#[test]
fn cancel_leaves_everything_untouched() {
    let mut s = state();
    open(&mut s, "gh-142");
    let (items, log, settings) = (s.items().to_vec(), s.log().to_vec(), s.settings().clone());
    s.dispatch(Command::Run(ActionId::Approve), T0);
    s.dispatch(Command::Cancel, T0);
    assert_eq!(s.overlay(), &Overlay::None);
    assert_eq!(s.items(), &items[..]);
    assert_eq!(s.log(), &log[..]);
    assert_eq!(s.settings(), &settings);
    assert_eq!((s.mode(), sel(&s)), (Mode::Detail, "gh-142"));
    assert!(s.pending().is_none());
}

#[test]
fn commit_logs_pending_and_selects_the_next_item() {
    let mut s = state();
    open(&mut s, "gh-142");
    s.dispatch(Command::Run(ActionId::Approve), T0);
    s.dispatch(Command::ConfirmOk, T0);
    assert_eq!(s.items().len(), 8);
    assert_eq!(
        (s.mode(), sel(&s)),
        (Mode::Detail, "sl-release"),
        "stays in detail on the next item"
    );
    let e = live_log(&s)[0];
    assert_eq!(
        (e.verb.as_str(), e.target.as_str(), e.state),
        ("承認", "example-org/api #142", LogState::Pending)
    );
    assert_eq!(e.at, T0);
    let p = s.pending().unwrap();
    assert_eq!(
        (p.item.id.0.as_str(), p.ends_at_ms),
        ("gh-142", T0 + 10_000)
    );
}

#[test]
fn committing_the_last_visible_item_returns_to_the_list() {
    let mut s = state();
    s.dispatch(Command::SetFilter(Some(SourceId::Hermes)), T0);
    s.dispatch(Command::Open(id("hm-db")), T0);
    s.dispatch(Command::Run(ActionId::Snooze), T0);
    s.dispatch(Command::PickSnooze(0), T0);
    assert_eq!((s.mode(), s.selected()), (Mode::List, None));
}

#[test]
fn undo_restores_the_item_at_its_index() {
    let mut s = state();
    let before = s.items().to_vec();
    open(&mut s, "gh-142");
    s.dispatch(Command::Run(ActionId::Approve), T0);
    s.dispatch(Command::ConfirmOk, T0);
    s.dispatch(Command::Undo, T0 + 500);
    assert_eq!(s.items(), &before[..]);
    assert_eq!(sel(&s), "gh-142");
    assert_eq!(live_log(&s)[0].state, LogState::Undone);
    assert!(s.pending().is_none());
    assert_eq!(s.processed(), 0);
    s.dispatch(Command::Undo, T0 + 600);
    assert_eq!(s.items().len(), 9, "nothing left to undo");
}

#[test]
fn a_new_commit_finalizes_the_previous_one() {
    let mut s = state();
    open(&mut s, "gm-billing");
    s.dispatch(Command::Run(ActionId::ArchiveAll), T0);
    open(&mut s, "ln-214");
    s.dispatch(Command::Run(ActionId::Done), T0 + 1);
    let log = live_log(&s);
    assert_eq!(
        (log[0].state, log[1].state),
        (LogState::Pending, LogState::Done)
    );
    s.dispatch(Command::Undo, T0 + 2);
    assert_eq!(s.items().len(), 8, "only the latest comes back");
}

#[test]
fn tick_finalizes_after_the_configured_grace() {
    let mut s = state();
    open(&mut s, "ln-214");
    s.dispatch(Command::Run(ActionId::Done), T0);
    s.dispatch(Command::Tick, T0 + 9_999);
    assert_eq!(live_log(&s)[0].state, LogState::Pending);
    s.dispatch(Command::Tick, T0 + 10_000);
    assert_eq!(live_log(&s)[0].state, LogState::Done);
    assert!(s.pending().is_none());

    s.dispatch(Command::SetSetting(Setting::Grace(30)), T0);
    s.dispatch(Command::SetView(View::Queue), T0);
    open(&mut s, "gh-305");
    s.dispatch(Command::Run(ActionId::Done), T0);
    assert_eq!(s.pending().unwrap().ends_at_ms, T0 + 30_000);
    s.dispatch(Command::Tick, T0 + 10_000);
    assert!(s.pending().is_some(), "the setting lengthened the window");
    s.dispatch(Command::Tick, T0 + 30_000);
    assert!(s.pending().is_none());

    s.set_grace_override(Some(1));
    open(&mut s, "gh-88");
    s.dispatch(Command::Run(ActionId::Done), T0);
    s.dispatch(Command::Tick, T0 + 1_000);
    assert_eq!(live_log(&s)[0].state, LogState::Done, "the override wins");
}

#[test]
fn answer_waits_for_every_choice() {
    let mut s = state();
    open(&mut s, "hm-db");
    assert_eq!(s.current().unwrap().unanswered(), 2);
    s.dispatch(Command::Run(ActionId::Answer), T0);
    assert_eq!((s.overlay(), s.items().len()), (&Overlay::None, 9));
    s.dispatch(Command::Choose { q: 0, choice: 1 }, T0);
    s.dispatch(Command::Run(ActionId::Answer), T0);
    assert_eq!(s.items().len(), 9, "one choice still open");
    s.dispatch(Command::Choose { q: 1, choice: 0 }, T0);
    s.dispatch(
        Command::FreeText {
            q: 2,
            text: "特になし".into(),
        },
        T0,
    );
    assert!(s.current().unwrap().ready(ActionId::Answer));
    s.dispatch(Command::Run(ActionId::Answer), T0);
    let e = live_log(&s)[0];
    assert_eq!(e.verb, "回答");
    let text = e.text.as_deref().unwrap();
    assert!(text.contains("移行はいつ実行しますか？ 今夜 22 時"));
    assert!(text.contains("7 日残して削除") && text.contains("特になし"));
}

#[test]
fn send_needs_a_draft_and_logs_the_edited_text() {
    let mut s = state();
    open(&mut s, "gm-meeting");
    let original = s.current().unwrap().body.draft().unwrap().original.clone();
    assert_eq!(s.current().unwrap().edit_count(), 0);
    s.dispatch(Command::EditDraft("  \n".into()), T0);
    assert!(!s.current().unwrap().ready(ActionId::Send));
    s.dispatch(Command::Run(ActionId::Send), T0);
    assert_eq!((s.overlay(), s.items().len()), (&Overlay::None, 9));

    s.dispatch(Command::EditDraft(format!("{original}\n追伸です")), T0);
    assert_eq!(s.current().unwrap().edit_count(), 5);
    s.dispatch(Command::Run(ActionId::Send), T0);
    assert!(matches!(
        s.overlay(),
        Overlay::Confirm {
            action: ActionId::Send,
            ..
        }
    ));
    s.dispatch(Command::ConfirmOk, T0);
    let e = live_log(&s)[0];
    assert_eq!(e.verb, "返信");
    assert!(e.text.as_deref().unwrap().ends_with("追伸です"));
    assert_eq!(
        (s.mode(), sel(&s)),
        (Mode::Detail, "ln-214"),
        "the next item opens"
    );
}

#[test]
fn snooze_picks_a_time() {
    let mut s = state();
    let labels: Vec<String> = s
        .snooze_options()
        .iter()
        .map(|(l, t)| format!("{l} {t}"))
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
    open(&mut s, "ln-214");
    s.dispatch(Command::PickSnooze(2), T0);
    assert_eq!(s.items().len(), 9, "picking needs the menu open");
    s.dispatch(Command::Run(ActionId::Snooze), T0);
    s.dispatch(Command::PickSnooze(2), T0);
    assert_eq!(live_log(&s)[0].verb, "スヌーズ（明日の朝）");
    assert_eq!(s.overlay(), &Overlay::None);
}

#[test]
fn filter_search_and_sort() {
    let mut s = state();
    s.dispatch(Command::SetFilter(Some(SourceId::Github)), T0);
    let xs = s.visible();
    assert_eq!(xs.len(), 3);
    assert!(xs.iter().all(|i| i.r#ref.contains("example-org")));
    assert!(
        s.banners().is_empty(),
        "banner only for the filtered source"
    );
    assert_eq!(sel(&s), "gh-142");
    s.dispatch(Command::SetFilter(Some(SourceId::Linear)), T0);
    assert_eq!(s.banners().len(), 1);
    s.dispatch(Command::SetFilter(None), T0);
    assert_eq!(s.visible().len(), 9);

    s.dispatch(Command::SetQuery(" db ".into()), T0);
    let ids: Vec<&str> = s.visible().iter().map(|i| i.id.0.as_str()).collect();
    assert_eq!(ids, ["hm-db", "gh-305"]);
    assert_eq!(sel(&s), "hm-db", "selection follows the visible list");
    s.dispatch(Command::SetQuery("該当なし".into()), T0);
    assert!(s.visible().is_empty() && s.selected().is_none());
    s.dispatch(Command::SetQuery(String::new()), T0);

    s.dispatch(Command::SetSort(Sort::Old), T0);
    assert_eq!(s.visible()[0].id.0, "gm-billing");
    s.dispatch(Command::SetSort(Sort::Source), T0);
    let order: Vec<&str> = s.visible().iter().map(|i| i.id.0.as_str()).collect();
    assert_eq!(
        order,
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
fn clearing_everything_reaches_inbox_zero() {
    let mut s = state();
    let mut t = T0;
    while let Some(it) = s.current() {
        t += 100;
        let (snooze, e) = (
            it.actions.contains(&ActionId::Snooze),
            it.action_for_key('e'),
        );
        if snooze {
            s.dispatch(Command::Run(ActionId::Snooze), t);
            s.dispatch(Command::PickSnooze(0), t);
        } else {
            s.dispatch(Command::Run(e.unwrap()), t);
        }
        assert!(t < T0 + 10_000, "every item leaves the queue");
    }
    s.dispatch(Command::Tick, t + 10_000);
    assert!(s.items().is_empty() && s.visible().is_empty());
    assert_eq!((s.mode(), s.selected()), (Mode::List, None));
    assert_eq!(s.processed(), 9);
    assert!(s.log().iter().all(|e| e.state != LogState::Pending));
}

#[test]
fn reconnect_clears_the_broken_source() {
    let mut s = state();
    assert_eq!(
        s.broken_sources().map(|x| x.id).collect::<Vec<_>>(),
        [SourceId::Linear]
    );
    s.dispatch(Command::Reconnect(SourceId::Linear), T0);
    assert!(s.banners().is_empty());
    assert_eq!(s.broken_sources().count(), 0);
}

#[test]
fn keys_overlay_and_views() {
    let mut s = state();
    s.dispatch(Command::ShowKeys, T0);
    assert_eq!(s.overlay(), &Overlay::Keys);
    s.dispatch(Command::Cancel, T0);
    s.dispatch(Command::Open(id("gh-142")), T0);
    s.dispatch(Command::SetView(View::Log), T0);
    assert_eq!(s.view(), View::Log);
    s.dispatch(Command::SetView(View::Queue), T0);
    assert_eq!(s.mode(), Mode::List, "the queue view lands on the list");
}

#[test]
fn item_keys_and_labels() {
    let s = state();
    let review = s.item(&id("gh-142")).unwrap();
    assert_eq!(review.key_for(ActionId::Approve), Some('a'));
    assert_eq!(review.key_for(ActionId::Done), Some('e'));
    assert_eq!(review.action_for_key('s'), Some(ActionId::Snooze));
    let issue = s.item(&id("ln-214")).unwrap();
    assert_eq!(issue.action_label(ActionId::SetStatus), "進行中にする");
    let mig = s.item(&id("cc-migrate")).unwrap();
    assert_eq!(mig.action_for_key('d'), Some(ActionId::Deny));
    assert_eq!(time::wait_text(review.at, s.sample_now()), "35 分待ち");
}

#[test]
fn log_never_says_it_sent() {
    let mut s = state();
    open(&mut s, "sl-release");
    s.dispatch(Command::Run(ActionId::Send), T0);
    s.dispatch(Command::ConfirmOk, T0);
    for e in s.log() {
        for word in ["送りました", "送信しました", "送信済み", "送信完了"] {
            assert!(!e.verb.contains(word));
        }
    }
}

#[test]
fn metrics_match_the_mock() {
    let m = state().metrics();
    assert_eq!(m.days, 28);
    assert_eq!(m.bars.len(), 28);
    assert_eq!(m.range, "11/18 – 12/15 · 28 日");
    assert_eq!(
        (
            m.inflow_median,
            m.needs_pct,
            m.needs_median,
            m.targets_median
        ),
        (38, 19, 7, 15)
    );
    assert_eq!((m.baseline_inbox_zero_min, m.max), (52, 49));
    let gh = &m.per_source[0];
    assert_eq!((gh.per_day.as_str(), gh.total, gh.pct), ("9.1", 256, 28));
    let hermes = &m.per_source[5];
    assert_eq!(
        (hermes.per_day.as_str(), hermes.total, hermes.pct),
        ("0.8", 22, 2)
    );
    assert_eq!(m.axis.len(), 5);
}
