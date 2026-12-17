//! kuvert's queue: every item, the audit log, settings and the rules that
//! connect them. Pure and deterministic: the caller passes the clock in
//! (`now_ms`) and renders from the getters. No UI dependency.

mod metrics;
mod model;
pub mod time;

// The agreed sstack domain (docs/workflows). The `State`/`Command` API below
// is the pre-spec version; the app moves to `session` and it is removed next.
pub mod calendar;
pub mod display;
pub mod domain;
pub mod sample;
pub mod session;
pub mod store;

pub use metrics::{Metrics, SourceShare};
pub use model::*;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    New,
    Old,
    Source,
}

/// The one modal at a time.
#[derive(Clone, Debug, PartialEq)]
pub enum Overlay {
    None,
    Confirm { item: ItemId, action: ActionId },
    Snooze { item: ItemId },
    Keys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogState {
    /// Inside the undo grace window.
    Pending,
    Done,
    Undone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogEntry {
    pub id: LogId,
    pub at: u64,
    pub verb: String,
    pub target: String,
    pub source: SourceId,
    pub state: LogState,
    /// Made in this session (seed entries are not).
    pub live: bool,
    /// The text that was confirmed (sent reply, answers).
    pub text: Option<String>,
}

/// A committed action still inside its undo window. At most one: a new
/// commit finalizes the previous.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub entry: LogId,
    pub item: Item,
    pub index: usize,
    pub ends_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Grace(u32),
    Confirm(ConfirmCat, bool),
    WriteBack(bool),
    Tone(Tone),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// J/K: next/previous visible item (opens it when an item is open).
    Step(i32),
    Open(ItemId),
    Back,
    /// Run an action on the current item: confirm, pick, or commit.
    Run(ActionId),
    ConfirmOk,
    /// Close the overlay without acting.
    Cancel,
    PickSnooze(usize),
    Undo,
    /// Finalize the pending action once its grace has passed.
    Tick,
    /// Pick a source in the sidebar (None = all); lands on the queue list.
    SetFilter(Option<SourceId>),
    SetSort(Sort),
    SetQuery(String),
    SetView(View),
    Reconnect(SourceId),
    SetSetting(Setting),
    /// Replace the current item's draft.
    EditDraft(String),
    Choose {
        q: usize,
        choice: usize,
    },
    FreeText {
        q: usize,
        text: String,
    },
    ShowKeys,
}

pub struct State {
    items: Vec<Item>,
    log: Vec<LogEntry>,
    sources: Vec<Source>,
    settings: Settings,
    view: View,
    mode: Mode,
    filter: Option<SourceId>,
    sort: Sort,
    query: String,
    sel: Option<ItemId>,
    overlay: Overlay,
    pending: Option<Pending>,
    seq: u32,
    grace_override_secs: Option<u32>,
    sample_now: u64,
    daily: Vec<Daily>,
    baseline_inbox_zero_min: u32,
}

impl State {
    pub fn new(sample: Sample) -> State {
        let log: Vec<LogEntry> = sample
            .log
            .into_iter()
            .enumerate()
            .map(|(i, (at, verb, target, source, state))| LogEntry {
                id: LogId(i as u32),
                at,
                verb,
                target,
                source,
                state,
                live: false,
                text: None,
            })
            .collect();
        let mut s = State {
            seq: log.len() as u32,
            items: sample.items,
            log,
            sources: sample.sources,
            settings: Settings::default(),
            view: View::Queue,
            mode: Mode::List,
            filter: None,
            sort: Sort::New,
            query: String::new(),
            sel: None,
            overlay: Overlay::None,
            pending: None,
            grace_override_secs: None,
            sample_now: sample.now,
            daily: sample.daily,
            baseline_inbox_zero_min: sample.baseline_inbox_zero_min,
        };
        s.normalize();
        s
    }

    /// Undo window that wins over the setting (tests, smoke runs).
    pub fn set_grace_override(&mut self, secs: Option<u32>) {
        self.grace_override_secs = secs;
    }

    // ---------- getters ----------

    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn log(&self) -> &[LogEntry] {
        &self.log
    }
    pub fn sources(&self) -> &[Source] {
        &self.sources
    }
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    pub fn view(&self) -> View {
        self.view
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn filter(&self) -> Option<SourceId> {
        self.filter
    }
    pub fn sort(&self) -> Sort {
        self.sort
    }
    pub fn query(&self) -> &str {
        &self.query
    }
    pub fn selected(&self) -> Option<&ItemId> {
        self.sel.as_ref()
    }
    pub fn overlay(&self) -> &Overlay {
        &self.overlay
    }
    pub fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }
    /// The sample's frozen "now"; the app adds elapsed time to it.
    pub fn sample_now(&self) -> u64 {
        self.sample_now
    }

    pub fn item(&self, id: &ItemId) -> Option<&Item> {
        self.items.iter().find(|it| &it.id == id)
    }

    pub fn entry(&self, id: LogId) -> Option<&LogEntry> {
        self.log.iter().find(|e| e.id == id)
    }

    /// Filter, search and sort, exactly as the mock's `visibleItems()`.
    pub fn visible(&self) -> Vec<&Item> {
        let q = self.query.trim().to_lowercase();
        let mut xs: Vec<&Item> = self
            .items
            .iter()
            .filter(|it| self.filter.is_none_or(|f| it.source == f))
            .filter(|it| q.is_empty() || it.matches(&q))
            .collect();
        xs.sort_by(|a, b| {
            let by_source = match self.sort {
                Sort::Source => a.source.order().cmp(&b.source.order()),
                _ => std::cmp::Ordering::Equal,
            };
            let by_time = match self.sort {
                Sort::Old => a.at.cmp(&b.at),
                _ => b.at.cmp(&a.at),
            };
            by_source.then(by_time)
        });
        xs
    }

    /// The selected item when it is visible.
    pub fn current(&self) -> Option<&Item> {
        let id = self.sel.as_ref()?;
        self.visible().into_iter().find(|it| &it.id == id)
    }

    /// `(1-based position, visible count)` of the current item.
    pub fn position(&self) -> Option<(usize, usize)> {
        let xs = self.visible();
        let id = self.sel.as_ref()?;
        xs.iter()
            .position(|it| &it.id == id)
            .map(|i| (i + 1, xs.len()))
    }

    pub fn count(&self, source: Option<SourceId>) -> usize {
        self.items
            .iter()
            .filter(|it| source.is_none_or(|s| it.source == s))
            .count()
    }

    pub fn broken_sources(&self) -> impl Iterator<Item = &Source> {
        self.sources.iter().filter(|s| s.state != SourceState::Ok)
    }

    /// Banners for the queue: broken sources within the current filter.
    pub fn banners(&self) -> Vec<&Source> {
        self.broken_sources()
            .filter(|s| self.filter.is_none_or(|f| f == s.id))
            .collect()
    }

    /// Actions taken this session and not undone (the inbox-zero count).
    pub fn processed(&self) -> usize {
        self.log
            .iter()
            .filter(|e| e.live && e.state != LogState::Undone)
            .count()
    }

    pub fn grace_secs(&self) -> u32 {
        self.grace_override_secs.unwrap_or(self.settings.grace_secs)
    }

    pub fn needs_confirm(&self, item: &Item, a: ActionId) -> bool {
        let spec = a.spec();
        if spec.picker || spec.external {
            return false;
        }
        if item.destructive.is_some() && matches!(a, ActionId::Allow | ActionId::AllowSession) {
            return true;
        }
        self.settings.confirms(spec.cat)
    }

    /// Snooze choices `(label, when)`, from the sample clock.
    pub fn snooze_options(&self) -> [(String, String); 4] {
        let now = self.sample_now;
        let day = 86_400_000;
        let dow = time::weekday(now);
        let to_mon = match (8 - dow) % 7 {
            0 => 7,
            n => n,
        };
        [
            ("1 時間後".into(), time::hm(now + 3_600_000)),
            ("今夜".into(), "20:00".into()),
            ("明日の朝".into(), format!("{} 9:00", time::md(now + day))),
            (
                "来週".into(),
                format!("{} 9:00", time::md(now + u64::from(to_mon) * day)),
            ),
        ]
    }

    pub fn metrics(&self) -> Metrics {
        Metrics::from_daily(&self.daily, self.baseline_inbox_zero_min)
    }

    // ---------- commands ----------

    pub fn dispatch(&mut self, cmd: Command, now_ms: u64) {
        match cmd {
            Command::Step(d) => self.step(d),
            Command::Open(id) => self.open(id),
            Command::Back => self.mode = Mode::List,
            Command::Run(a) => self.run(a, now_ms),
            Command::ConfirmOk => {
                if let Overlay::Confirm { item, action } = self.overlay.clone() {
                    self.overlay = Overlay::None;
                    self.commit(&item, action, None, now_ms);
                }
            }
            Command::Cancel => self.overlay = Overlay::None,
            Command::PickSnooze(i) => {
                if let Overlay::Snooze { item } = self.overlay.clone()
                    && let Some((label, _)) = self.snooze_options().get(i).cloned()
                {
                    self.overlay = Overlay::None;
                    self.commit(&item, ActionId::Snooze, Some(label), now_ms);
                }
            }
            Command::Undo => self.undo(),
            Command::Tick => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| now_ms >= p.ends_at_ms)
                {
                    self.finalize();
                }
            }
            Command::SetFilter(f) => {
                self.filter = f;
                self.sel = None;
                self.view = View::Queue;
                self.mode = Mode::List;
            }
            Command::SetSort(s) => self.sort = s,
            Command::SetQuery(q) => self.query = q,
            Command::SetView(v) => {
                self.view = v;
                if v == View::Queue {
                    self.mode = Mode::List;
                }
            }
            Command::Reconnect(id) => {
                for s in self.sources.iter_mut().filter(|s| s.id == id) {
                    s.state = SourceState::Ok;
                }
            }
            Command::SetSetting(s) => match s {
                Setting::Grace(n) => self.settings.grace_secs = n,
                Setting::Confirm(cat, on) => self.settings.set_confirm(cat, on),
                Setting::WriteBack(on) => self.settings.write_back = on,
                Setting::Tone(t) => self.settings.tone = t,
            },
            Command::EditDraft(text) => {
                if let Some(it) = self.current_mut() {
                    it.body.set_draft(text);
                }
            }
            Command::Choose { q, choice } => {
                if let Some(Question::Choice {
                    choices, picked, ..
                }) = self.current_question(q)
                    && choice < choices.len()
                {
                    *picked = Some(choice);
                }
            }
            Command::FreeText { q, text: t } => {
                if let Some(Question::Free { text, .. }) = self.current_question(q) {
                    *text = t;
                }
            }
            Command::ShowKeys => self.overlay = Overlay::Keys,
        }
        self.normalize();
    }

    /// Selection always points at a visible item; detail needs one.
    fn normalize(&mut self) {
        if self.current().is_none() {
            self.sel = self.visible().first().map(|it| it.id.clone());
        }
        if self.mode == Mode::Detail && self.current().is_none() {
            self.mode = Mode::List;
        }
    }

    fn current_mut(&mut self) -> Option<&mut Item> {
        let id = self.current()?.id.clone();
        self.items.iter_mut().find(|it| it.id == id)
    }

    fn current_question(&mut self, q: usize) -> Option<&mut Question> {
        self.current_mut()?.body.questions_mut()?.get_mut(q)
    }

    fn step(&mut self, delta: i32) {
        let xs = self.visible();
        if xs.is_empty() {
            return;
        }
        let i = self
            .sel
            .as_ref()
            .and_then(|id| xs.iter().position(|it| &it.id == id))
            .unwrap_or(0) as i64;
        let n = (i + i64::from(delta)).clamp(0, xs.len() as i64 - 1) as usize;
        self.sel = Some(xs[n].id.clone());
    }

    fn open(&mut self, id: ItemId) {
        if self.visible().iter().any(|it| it.id == id) {
            self.sel = Some(id);
            self.mode = Mode::Detail;
        }
    }

    fn run(&mut self, a: ActionId, now_ms: u64) {
        let Some(it) = self.current() else { return };
        if !it.actions.contains(&a) || !it.ready(a) {
            return;
        }
        let spec = a.spec();
        if spec.external {
            return; // opening the source is the app's business; the queue stays put
        }
        let id = it.id.clone();
        if spec.picker {
            self.overlay = Overlay::Snooze { item: id };
        } else if self.needs_confirm(it, a) {
            self.overlay = Overlay::Confirm {
                item: id,
                action: a,
            };
        } else {
            self.commit(&id, a, None, now_ms);
        }
    }

    fn commit(&mut self, id: &ItemId, a: ActionId, extra: Option<String>, now_ms: u64) {
        self.finalize();
        let Some(index) = self.items.iter().position(|it| &it.id == id) else {
            return;
        };
        let vis_index = self
            .visible()
            .iter()
            .position(|it| &it.id == id)
            .unwrap_or(0);
        let item = self.items.remove(index);
        let spec = a.spec();
        self.seq += 1;
        let entry = LogEntry {
            id: LogId(self.seq),
            at: now_ms,
            verb: match &extra {
                Some(x) => format!("{}（{x}）", spec.verb),
                None => spec.verb.to_string(),
            },
            target: item.r#ref.clone(),
            source: item.source,
            state: LogState::Pending,
            live: true,
            text: match a {
                ActionId::Send => item.body.draft().map(|d| d.text.clone()),
                ActionId::Answer => Some(item.answers_text()),
                _ => None,
            },
        };
        let rest = self.visible();
        self.sel = rest
            .get(vis_index.min(rest.len().saturating_sub(1)))
            .map(|it| it.id.clone());
        if self.sel.is_none() {
            self.mode = Mode::List;
        }
        self.pending = Some(Pending {
            entry: entry.id,
            item,
            index,
            ends_at_ms: now_ms + u64::from(self.grace_secs()) * 1000,
        });
        self.log.insert(0, entry);
    }

    fn finalize(&mut self) {
        if let Some(p) = self.pending.take() {
            self.set_log_state(p.entry, LogState::Done);
        }
    }

    fn undo(&mut self) {
        let Some(p) = self.pending.take() else { return };
        self.set_log_state(p.entry, LogState::Undone);
        self.sel = Some(p.item.id.clone());
        let at = p.index.min(self.items.len());
        self.items.insert(at, p.item);
    }

    fn set_log_state(&mut self, id: LogId, state: LogState) {
        if let Some(e) = self.log.iter_mut().find(|e| e.id == id) {
            e.state = state;
        }
    }
}
