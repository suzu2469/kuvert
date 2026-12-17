//! 画面の状態（どの画面・どの項目を見ているか、メニュー）と、ワークフローの呼び出し。
//!
//! ドメインの外（アプリケーションの層）。判断はドメインのワークフローに任せ、ここは
//! 入力をワークフローのコマンドにし、成功したら選んでいる項目を動かすだけ。

use crate::calendar::JstCalendar;
use crate::display::{InflowPage, Tone, inflow_page};
use crate::domain::answer_confirmation::{self, AnswerConfirmationError, ConfirmationAnswer};
use crate::domain::choose_action::{self, ChooseActionCommand, ChooseActionError};
use crate::domain::dependencies::Clock;
use crate::domain::finalize_pending_action;
use crate::domain::queue::{
    ActionKind, Awaiting, ConfirmCategory, Connection, DecisionQueue, EntryState, Item,
    PendingAction, PendingSlot, QuestionAnswer, QueueEvent, Settings, Source, is_snoozable,
};
use crate::domain::reconnect_source::{self, Reauthenticate, ReconnectError};
use crate::domain::simple_types::{Grace, ItemId, Timestamp};
use crate::domain::snooze_item::{self, SnoozeItemCommand, SnoozeItemError};
use crate::domain::summarize_inflow::{self, DayCount, LoadDailyInflow, SummarizeInflowError};
use crate::domain::undo_pending_action::{self, UndoError};
use crate::domain::visible_items::{Sort, VisibleItemsQuery, visible_items};
use crate::domain::wake_snoozed_items;
use crate::sample::{DailyInflow, PastEntry, SampleData};
use crate::store::InMemoryQueue;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Queue,
    Log,
    Metrics,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    List,
    Detail,
}

/// 確認ダイアログ（ドメインの確認待ち）以外の、画面のメニュー
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Menu {
    Closed,
    Snooze(ItemId),
    Keys,
}

/// サンプルの読むだけのデータ（日ごとの件数・過去の監査ログ・接続の方法）
struct Catalog {
    now: Timestamp,
    history: Vec<PastEntry>,
    daily: Vec<DailyInflow>,
    via: Vec<(Source, String)>,
    baseline_inbox_zero_min: u32,
}

impl LoadDailyInflow for Catalog {
    fn load_daily(&self) -> Vec<DayCount> {
        self.daily.iter().map(|d| d.count).collect()
    }
}

/// 依存の実装: 再認証（サンプルでは押せば通る。モックと同じ）
#[derive(Clone, Copy, Debug, Default)]
pub struct SampleReauth;

impl Reauthenticate for SampleReauth {
    fn reauthenticate(&self, _source: Source) -> reconnect_source::ReauthResult {
        reconnect_source::ReauthResult::ReauthSucceeded
    }
}

pub struct Session {
    store: InMemoryQueue,
    catalog: Catalog,
    calendar: JstCalendar,
    view: View,
    mode: Mode,
    filter: Option<Source>,
    sort: Sort,
    query: String,
    selected: Option<ItemId>,
    menu: Menu,
    write_back: bool,
    tone: Tone,
}

impl Session {
    pub fn new(sample: SampleData) -> Session {
        let db = DecisionQueue::new(sample.items, sample.sources, Settings::default());
        let mut s = Session {
            store: InMemoryQueue::new(db),
            catalog: Catalog {
                now: sample.now,
                history: sample.history,
                daily: sample.daily,
                via: sample.via,
                baseline_inbox_zero_min: sample.baseline_inbox_zero_min,
            },
            calendar: JstCalendar,
            view: View::Queue,
            mode: Mode::List,
            filter: None,
            sort: Sort::default(),
            query: String::new(),
            selected: None,
            menu: Menu::Closed,
            write_back: true,
            tone: Tone::Polite,
        };
        s.normalize();
        s
    }

    // ---------- 読むだけ ----------

    pub fn db(&self) -> &DecisionQueue {
        self.store.db()
    }
    pub fn outbox(&self) -> &[QueueEvent] {
        self.store.outbox()
    }
    pub fn view(&self) -> View {
        self.view
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn filter(&self) -> Option<Source> {
        self.filter
    }
    pub fn sort(&self) -> Sort {
        self.sort
    }
    pub fn query(&self) -> &str {
        &self.query
    }
    pub fn selected(&self) -> Option<&ItemId> {
        self.selected.as_ref()
    }
    pub fn menu(&self) -> &Menu {
        &self.menu
    }
    pub fn write_back(&self) -> bool {
        self.write_back
    }
    pub fn tone(&self) -> Tone {
        self.tone
    }
    pub fn settings(&self) -> &Settings {
        self.db().settings()
    }
    /// サンプルの「今」。アプリは起動からの経過時間を足して時計にする
    pub fn sample_now(&self) -> Timestamp {
        self.catalog.now
    }
    pub fn history(&self) -> &[PastEntry] {
        &self.catalog.history
    }
    pub fn via(&self, source: Source) -> &str {
        self.catalog
            .via
            .iter()
            .find(|(s, _)| *s == source)
            .map_or("", |(_, v)| v.as_str())
    }

    pub fn pending(&self) -> Option<&PendingAction> {
        match self.db().pending() {
            PendingSlot::NothingPending => None,
            PendingSlot::GraceRunning(p) => Some(p.as_ref()),
        }
    }

    /// 表示する項目（絞り込み・検索・並び順）
    pub fn visible(&self) -> Vec<&Item> {
        visible_items(
            self.db().queue(),
            &VisibleItemsQuery {
                source: self.filter,
                search: &self.query,
                sort: self.sort,
            },
        )
    }

    /// 選んでいる項目（表示している項目の中だけ）
    pub fn current(&self) -> Option<&Item> {
        let id = self.selected.as_ref()?;
        self.visible().into_iter().find(|item| item.id() == id)
    }

    /// 選んでいる項目の (1 から数えた位置, 表示している数)
    pub fn position(&self) -> Option<(usize, usize)> {
        let items = self.visible();
        let id = self.selected.as_ref()?;
        items
            .iter()
            .position(|item| item.id() == id)
            .map(|i| (i + 1, items.len()))
    }

    pub fn count(&self, source: Option<Source>) -> usize {
        self.db()
            .queue()
            .iter()
            .filter(|item| source.is_none_or(|s| item.source() == s))
            .count()
    }

    /// 再認証が必要なソース
    pub fn broken_sources(&self) -> Vec<Source> {
        Source::ALL
            .into_iter()
            .filter(|s| match self.db().sources().get(*s) {
                Connection::Connected => false,
                Connection::NeedsReauth(_) => true,
            })
            .collect()
    }

    /// キューのバナー: 絞り込みの中で再認証が必要なソース
    pub fn banners(&self) -> Vec<Source> {
        self.broken_sources()
            .into_iter()
            .filter(|s| self.filter.is_none_or(|f| f == *s))
            .collect()
    }

    /// この実行で行い、取り消していない操作の数（受信箱ゼロの「N 件を処理」）
    pub fn processed(&self) -> usize {
        self.db()
            .log()
            .iter()
            .filter(|e| e.state() != EntryState::Undone)
            .count()
    }

    /// スヌーズのメニューに出す選択肢と時刻（20:00 を過ぎたら「今夜」はない）
    pub fn snooze_options(
        &self,
        now: Timestamp,
    ) -> Vec<(crate::domain::queue::SnoozeOption, Timestamp)> {
        use crate::domain::snooze_item::ResolveSnoozeTime;
        self.calendar
            .offered(now)
            .into_iter()
            .map(|o| (o, self.calendar.resolve(o, now)))
            .collect()
    }

    /// 流入を集計する（クエリのワークフロー）と、画面に出す形
    pub fn inflow(&self) -> Result<InflowPage, SummarizeInflowError> {
        summarize_inflow::run(&self.catalog).map(|summary| {
            inflow_page(
                summary,
                &self.catalog.daily,
                self.catalog.baseline_inbox_zero_min,
            )
        })
    }

    // ---------- 画面の移動（ワークフローではない） ----------

    /// J/K: 次・前の項目
    pub fn step(&mut self, delta: i32) {
        let items = self.visible();
        if items.is_empty() {
            return;
        }
        let i = self
            .selected
            .as_ref()
            .and_then(|id| items.iter().position(|item| item.id() == id))
            .unwrap_or(0) as i64;
        let n = (i + i64::from(delta)).clamp(0, items.len() as i64 - 1) as usize;
        self.selected = items.get(n).map(|item| item.id().clone());
    }

    pub fn open(&mut self, id: &ItemId) {
        if self.visible().iter().any(|item| item.id() == id) {
            self.selected = Some(id.clone());
            self.mode = Mode::Detail;
        }
    }

    pub fn back(&mut self) {
        self.mode = Mode::List;
    }

    /// サイドバーでソースを選ぶ（None = すべて）。キューの一覧に移る
    pub fn set_filter(&mut self, filter: Option<Source>) {
        self.filter = filter;
        self.selected = None;
        self.view = View::Queue;
        self.mode = Mode::List;
        self.normalize();
    }

    pub fn set_sort(&mut self, sort: Sort) {
        self.sort = sort;
        self.normalize();
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.normalize();
    }

    pub fn set_view(&mut self, view: View) {
        self.view = view;
        if view == View::Queue {
            self.mode = Mode::List;
        }
        self.normalize();
    }

    pub fn show_keys(&mut self) {
        self.menu = Menu::Keys;
    }

    /// スヌーズのメニューを開く（確認ダイアログを開いていない、スヌーズできる項目だけ）
    pub fn open_snooze_menu(&mut self) {
        let dialog = match self.db().awaiting() {
            Awaiting::NoDialog => false,
            Awaiting::Showing(_) => true,
        };
        let target = self
            .current()
            .filter(|item| is_snoozable(item.kind()))
            .map(|item| item.id().clone());
        if let (false, Some(id)) = (dialog, target) {
            self.menu = Menu::Snooze(id);
        }
    }

    pub fn close_menu(&mut self) {
        self.menu = Menu::Closed;
    }

    // ---------- 入力の保持と設定（ワークフローではない。ルール11） ----------

    pub fn edit_draft(&mut self, text: String) {
        if let Some(id) = self.current().map(|item| item.id().clone()) {
            self.store.change(|db| db.edit_draft(&id, text));
        }
    }

    pub fn answer_question(&mut self, index: usize, answer: QuestionAnswer) {
        if let Some(id) = self.current().map(|item| item.id().clone()) {
            self.store
                .change(|db| db.answer_question(&id, index, answer));
        }
    }

    pub fn set_confirm(&mut self, category: ConfirmCategory, on: bool) {
        self.store.change(|db| {
            let settings = db.settings().with_confirm(category, on);
            db.change_settings(settings)
        });
    }

    pub fn set_grace(&mut self, grace: Grace) {
        self.store.change(|db| {
            let settings = db.settings().with_grace(grace);
            db.change_settings(settings)
        });
    }

    pub fn set_write_back(&mut self, on: bool) {
        self.write_back = on;
    }

    pub fn set_tone(&mut self, tone: Tone) {
        self.tone = tone;
    }

    // ---------- ワークフロー ----------

    /// 操作を選ぶ（選んでいる項目に）
    pub fn choose_action(
        &mut self,
        kind: ActionKind,
        clock: &impl Clock,
    ) -> Result<Vec<QueueEvent>, ChooseActionError> {
        let item_id = self
            .current()
            .map(|item| item.id().clone())
            .ok_or(ChooseActionError::ItemNotInQueue)?;
        let at = self.visible_index(&item_id);
        let events = choose_action::run(
            &mut self.store,
            clock,
            &ChooseActionCommand {
                item_id: item_id.clone(),
                kind,
            },
        )?;
        self.after_commit(&item_id, at);
        Ok(events)
    }

    /// 送る前の確認に答える
    pub fn answer_confirmation(
        &mut self,
        answer: ConfirmationAnswer,
        clock: &impl Clock,
    ) -> Result<Vec<QueueEvent>, AnswerConfirmationError> {
        let shown = match self.db().awaiting() {
            Awaiting::NoDialog => None,
            Awaiting::Showing(preview) => Some(preview.item().id().clone()),
        };
        let at = shown.as_ref().and_then(|id| self.visible_index(id));
        let events = answer_confirmation::run(&mut self.store, clock, answer)?;
        if let Some(id) = shown {
            self.after_commit(&id, at);
        }
        Ok(events)
    }

    /// スヌーズする（メニューで開いた項目を）
    pub fn snooze(
        &mut self,
        option: crate::domain::queue::SnoozeOption,
        clock: &impl Clock,
    ) -> Result<Vec<QueueEvent>, SnoozeItemError> {
        let Menu::Snooze(item_id) = self.menu.clone() else {
            return Err(SnoozeItemError::NotInQueue);
        };
        self.menu = Menu::Closed;
        let at = self.visible_index(&item_id);
        let calendar = self.calendar;
        let events = snooze_item::run(
            &mut self.store,
            clock,
            &calendar,
            &SnoozeItemCommand {
                item_id: item_id.clone(),
                option,
            },
        )?;
        self.after_commit(&item_id, at);
        Ok(events)
    }

    /// 取り消す。戻した項目を選ぶ
    pub fn undo(&mut self, clock: &impl Clock) -> Result<Vec<QueueEvent>, UndoError> {
        let restored = self.pending().map(|p| p.item().id().clone());
        let events = undo_pending_action::run(&mut self.store, clock)?;
        if restored.is_some() {
            self.selected = restored;
        }
        self.normalize();
        Ok(events)
    }

    /// 時計: 猶予が切れていれば確定し、時刻が来たスヌーズを戻す。何か変わったら true
    pub fn tick(&mut self, clock: &impl Clock) -> bool {
        let finalized = finalize_pending_action::run(&mut self.store, clock).is_ok();
        let woken = wake_snoozed_items::run(&mut self.store, clock) > 0;
        self.normalize();
        finalized || woken
    }

    /// ソースに再接続する
    pub fn reconnect(
        &mut self,
        source: Source,
        reauthenticate: &impl Reauthenticate,
    ) -> Result<Vec<QueueEvent>, ReconnectError> {
        reconnect_source::run(&mut self.store, reauthenticate, source)
    }

    // ---------- 選んでいる項目 ----------

    fn visible_index(&self, id: &ItemId) -> Option<usize> {
        self.visible().iter().position(|item| item.id() == id)
    }

    /// 項目がキューを出たら、表示している同じ位置の項目を選ぶ。なければ一覧に戻る
    fn after_commit(&mut self, id: &ItemId, at: Option<usize>) {
        if self.db().find_in_queue(id).is_none() {
            let rest = self.visible();
            let next = at
                .map(|i| i.min(rest.len().saturating_sub(1)))
                .and_then(|i| rest.get(i))
                .map(|item| item.id().clone());
            self.selected = next;
            if self.selected.is_none() {
                self.mode = Mode::List;
            }
        }
        self.normalize();
    }

    /// 選んでいる項目はいつも表示している項目。詳細には項目が要る
    fn normalize(&mut self) {
        if self.current().is_none() {
            self.selected = self.visible().first().map(|item| item.id().clone());
        }
        if self.mode == Mode::Detail && self.current().is_none() {
            self.mode = Mode::List;
        }
    }
}
