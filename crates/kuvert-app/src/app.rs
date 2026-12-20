//! The window's root view: holds the session (core state + workflows), turns
//! keys and clicks into `Msg`s, and owns the view-only state (text inputs,
//! focus, the clock).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use kuvert_core::display::{Button, Tone, button_for_key};
use kuvert_core::domain::answer_confirmation::ConfirmationAnswer;
use kuvert_core::domain::queue::{
    Awaiting, ConfirmCategory, ItemBody, Question, QuestionAnswer, SnoozeOption, Source,
};
use std::sync::Arc;

use kuvert_core::domain::queue::{
    Content, DecisionQueue, LinearTodo, ProposalState, Reflection, Settings, proposal_of,
};
use kuvert_core::domain::reconnect_source::ReauthResult;
use kuvert_core::domain::simple_types::{EntryId, Grace, ItemId, ModelId, Timestamp};
use kuvert_core::domain::visible_items::Sort;
use kuvert_core::sample::SampleData;
use kuvert_core::session::{Catalog, Menu, Mode, Session, View};
use kuvert_runtime::config::Config;
use kuvert_runtime::runtime::{Runtime, StartError, Status};
use kuvert_runtime::secrets::{KeyringSecrets, MemorySecrets};
use kuvert_secrets::{Keyring, Secret};

/// The screen state over the runtime (SQLite, or memory for the sample).
pub(crate) type Core = Session<Runtime>;

/// The settings' model picker.
pub(crate) type ModelSelect = SelectState<SearchableVec<String>>;

/// The model picker's items: the runtime's list, with the saved model first
/// when the list lacks it; names that are not model ids are left out.
fn model_choices(models: &[String], current: &str) -> Vec<String> {
    let mut choices: Vec<String> = models.to_vec();
    if !choices.iter().any(|m| m == current) {
        choices.insert(0, current.to_string());
    }
    choices.retain(|m| ModelId::parse(m).is_ok());
    choices
}

/// How each live source is reached (the settings' connection rows).
fn live_catalog() -> Catalog {
    Catalog {
        via: vec![
            (Source::Hermes, "Webhook · ゲートウェイ".to_string()),
            (Source::Linear, "ポーリング · 60 秒".to_string()),
        ],
        ..Catalog::default()
    }
}

/// The app's data: the SQLite file and the credential store, or with `KUVERT_SAMPLE=1` the
/// fictional sample in memory with no network. `None`: another kuvert owns the data directory.
pub(crate) fn open_core() -> Option<Core> {
    let config = Config::from_env();
    if config.sample
        && let Ok(sample) = SampleData::bundled()
    {
        let catalog = Catalog::of_sample(&sample);
        let db = DecisionQueue::new(sample.items, sample.sources, Settings::default());
        if let Ok(rt) = Runtime::start(config.clone(), Arc::new(MemorySecrets::default()), Some(db))
        {
            return Some(Session::new(rt, catalog));
        }
    }
    let secrets = KeyringSecrets(Keyring::new(config.secret_service.clone()));
    match Runtime::start(config.clone(), Arc::new(secrets), None) {
        Ok(rt) => Some(Session::new(rt, live_catalog())),
        Err(StartError::AlreadyRunning) => None,
        Err(e) => {
            // The data file cannot be opened: run on an empty queue in memory.
            eprintln!("kuvert: {e}");
            let memory = Config {
                sample: true,
                ..config
            };
            let rt = Runtime::start(memory, Arc::new(MemorySecrets::default()), None)
                .unwrap_or_else(|e| panic!("kuvert: no store at all: {e}"));
            Some(Session::new(rt, live_catalog()))
        }
    }
}

/// The window of a second kuvert on the same data directory: one line, no runtime.
pub struct AlreadyRunning;

impl Render for AlreadyRunning {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = theme::pal(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(p.bg)
            .text_color(p.ink)
            .font_family(theme::FONT)
            .text_size(px(theme::TEXT_BASE))
            .child(StartError::AlreadyRunning.to_string())
    }
}

use crate::theme::{self, Pal};

/// What a click or key asks for. Domain commands go to the session's
/// workflows; the rest only move the screen.
#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Step(i32),
    Open(ItemId),
    Back,
    SetFilter(Option<Source>),
    SetSort(Sort),
    SetQuery(String),
    SetView(View),
    /// An item button: an action (ChooseAction), the snooze menu, or open.
    Press(Button),
    /// The confirm dialog (AnswerConfirmation).
    Confirm(ConfirmationAnswer),
    /// A snooze menu row (SnoozeItem).
    PickSnooze(SnoozeOption),
    CloseMenu,
    ShowKeys,
    Undo,
    Reconnect(Source),
    SetConfirm(ConfirmCategory, bool),
    SetGrace(Grace),
    SetWriteBack(bool),
    SetTone(Tone),
    EditDraft(String),
    Answer(usize, QuestionAnswer),
    /// A reaction emoji for the open Slack item (its Slack name).
    PickReaction(&'static str),
    /// The proposal as is (AcceptProposal).
    AcceptProposal,
    /// 作れなかった → もう一度.
    RetryProposal,
    /// Open the correction field (直す).
    StartCorrection,
    /// Send the correction (RemakeProposal).
    SubmitCorrection,
    CancelCorrection,
    /// 後回し (SkipItem).
    Skip,
    /// 写して Linear で開く: copy Linear でやること, open the issue. The queue is unchanged.
    CopyToLinear,
    /// 送れなかった → 再試行.
    RetryReply(EntryId),
    SetModel(ModelId),
    SaveKey(Secret),
    DeleteKey(Secret),
    SetHermes(bool),
    SaveHermesCommand,
    Copy(String),
}

pub struct Kuvert {
    pub(crate) core: Entity<Core>,
    /// The runtime's status (keys, models, Hermes, Linear), refreshed with the clock.
    pub(crate) status: Status,
    /// The item whose correction field is open.
    pub(crate) correcting: Option<ItemId>,
    pub(crate) correction: Entity<TextareaState>,
    pub(crate) key_inputs: Vec<(Secret, Entity<InputState>)>,
    pub(crate) hermes_command: Entity<InputState>,
    /// The model picker in the settings; its items follow `status.models`.
    pub(crate) model_select: Entity<ModelSelect>,
    /// The items `model_select` was last filled with.
    model_choices: Vec<String>,
    started: Instant,
    pub(crate) focus: FocusHandle,
    pub(crate) search: Entity<InputState>,
    pub(crate) drafts: HashMap<ItemId, Entity<TextareaState>>,
    pub(crate) free: HashMap<(ItemId, usize), Entity<TextareaState>>,
    g_at: Option<Instant>,
    pub(crate) dark: bool,
    _clock: Task<()>,
    exit_after: Option<Duration>,
    script: Vec<Keystroke>,
    _subs: Vec<Subscription>,
}

impl Kuvert {
    pub fn new(core: Core, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        theme::apply(dark, cx);
        let core = cx.new(|_| core);
        let status = core.read(cx).engine().status();
        let correction = cx.new(|cx| TextareaState::new(window, cx).rows(2));
        let key_inputs = [
            Secret::AnthropicApiKey,
            Secret::LinearApiKey,
            Secret::SlackUserToken,
        ]
        .into_iter()
        .map(|k| {
            let e = cx.new(|cx| InputState::new(window, cx).masked(true));
            (k, e)
        })
        .collect();
        let hermes_command = cx.new(|cx| {
            let mut st = InputState::new(window, cx);
            st.set_value(status.hermes_command.clone(), window, cx);
            st
        });
        let model_choices =
            model_choices(&status.models, core.read(cx).settings().model().as_str());
        let model_select = {
            let current = core.read(cx).settings().model().as_str();
            let selected = model_choices
                .iter()
                .position(|m| m == current)
                .map(IndexPath::new);
            let items = SearchableVec::new(model_choices.clone());
            cx.new(|cx| SelectState::new(items, selected, window, cx))
        };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("絞り込む"));
        let mut subs = vec![cx.subscribe_in(
            &model_select,
            window,
            |this: &mut Self, _, ev: &SelectEvent<SearchableVec<String>>, window, cx| {
                let SelectEvent::Confirm(Some(m)) = ev else {
                    return;
                };
                if let Ok(id) = ModelId::parse(m) {
                    this.send(Msg::SetModel(id), window, cx);
                }
            },
        )];
        subs.push(cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let q = state.read(cx).value().to_string();
                    this.send(Msg::SetQuery(q), window, cx);
                }
            },
        ));
        // 作り直す is enabled once the correction is not blank.
        subs.push(cx.subscribe_in(
            &correction,
            window,
            |_: &mut Self, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        let weak = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            let handled = weak
                .update(cx, |this, cx| this.on_key(&ev.keystroke, window, cx))
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        }));
        let exit_after = std::env::var("KUVERT_EXIT_AFTER_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .map(Duration::from_millis);
        let script = std::env::var("KUVERT_SCRIPT")
            .map(|v| v.split_whitespace().map(parse_key).collect())
            .unwrap_or_default();
        Kuvert {
            core,
            status,
            correcting: None,
            correction,
            key_inputs,
            hermes_command,
            model_select,
            model_choices,
            started: Instant::now(),
            focus: cx.focus_handle(),
            search,
            drafts: HashMap::new(),
            free: HashMap::new(),
            g_at: None,
            dark,
            _clock: Self::start_clock(cx),
            exit_after,
            script,
            _subs: subs,
        }
    }

    /// The sample clock: the sample's "now" plus time since launch.
    pub(crate) fn now(&self, cx: &App) -> Timestamp {
        let elapsed = self.started.elapsed().as_millis() as u64;
        match self.core.read(cx).sample_now() {
            Some(base) => base.plus_millis(elapsed),
            None => system_now(),
        }
    }

    pub(crate) fn pal(&self) -> Pal {
        theme::pal(self.dark)
    }

    pub(crate) fn send(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_outside(&msg, window, cx) {
            cx.notify();
            return;
        }
        let now = self.now(cx);
        let refocus = matches!(
            msg,
            Msg::Confirm(_)
                | Msg::CloseMenu
                | Msg::PickSnooze(_)
                | Msg::Undo
                | Msg::Back
                | Msg::Open(_)
                | Msg::Step(_)
                | Msg::SetFilter(_)
                | Msg::SetView(_)
                | Msg::Press(_)
        );
        self.core.update(cx, |s, _| {
            // Workflow failures change nothing (the spec's failureSavesNothing);
            // the screen already shows why (disabled button, no dialog).
            match msg {
                Msg::Step(d) => s.step(d),
                Msg::Open(id) => s.open(&id),
                Msg::Back => s.back(),
                Msg::SetFilter(f) => s.set_filter(f),
                Msg::SetSort(sort) => s.set_sort(sort),
                Msg::SetQuery(q) => s.set_query(q),
                Msg::SetView(v) => s.set_view(v),
                Msg::Press(Button::Act(kind)) => {
                    let _ = s.choose_action(kind, &now);
                }
                Msg::Press(Button::Snooze) => s.open_snooze_menu(),
                // Opening the source page is outside the queue: send_outside.
                Msg::Press(Button::Open) => {}
                Msg::Confirm(answer) => {
                    let _ = s.answer_confirmation(answer, &now);
                }
                Msg::PickSnooze(option) => {
                    let _ = s.snooze(option, &now);
                }
                Msg::CloseMenu => s.close_menu(),
                Msg::ShowKeys => s.show_keys(),
                Msg::Undo => {
                    let _ = s.undo(&now);
                }
                Msg::Reconnect(source) => {
                    if s.sample_now().is_some() {
                        // The sample has nothing to check a key against.
                        let _ = s.reconnect(source, ReauthResult::ReauthSucceeded, &now);
                    } else {
                        s.request_reconnect(source);
                    }
                }
                Msg::AcceptProposal => {
                    let _ = s.accept_proposal(&now);
                }
                Msg::RetryProposal => s.retry_proposal(),
                Msg::Skip => {
                    let _ = s.skip(&now);
                }
                Msg::RetryReply(entry) => s.retry_reply(entry),
                Msg::SetModel(model) => s.set_model(model),
                // Handled by send_outside.
                Msg::StartCorrection
                | Msg::SubmitCorrection
                | Msg::CancelCorrection
                | Msg::CopyToLinear
                | Msg::SaveKey(_)
                | Msg::DeleteKey(_)
                | Msg::SetHermes(_)
                | Msg::SaveHermesCommand
                | Msg::Copy(_) => {}
                Msg::SetConfirm(cat, on) => s.set_confirm(cat, on),
                Msg::SetGrace(g) => s.set_grace(g),
                Msg::SetWriteBack(on) => s.set_write_back(on),
                Msg::SetTone(t) => s.set_tone(t),
                Msg::EditDraft(text) => s.edit_draft(text),
                Msg::Answer(q, answer) => s.answer_question(q, answer),
                Msg::PickReaction(name) => s.pick_reaction(name),
            }
        });
        if refocus && !self.typing(window, cx) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Messages that leave the queue alone: the clipboard, the browser, the correction field,
    /// keys and Hermes settings (the runtime). True when handled here.
    fn send_outside(&mut self, msg: &Msg, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match msg {
            Msg::Press(Button::Open) => {
                if let Some(url) = self
                    .core
                    .read(cx)
                    .current()
                    .and_then(|i| i.notice().url.clone())
                {
                    cx.open_url(&url);
                }
            }
            Msg::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text.clone())),
            Msg::CopyToLinear => {
                let s = self.core.read(cx);
                let Some(it) = s.current() else { return true };
                let todo = match proposal_of(s.db(), it.id()) {
                    ProposalState::Proposed(p) => p.note().linear_todo.clone(),
                    ProposalState::NoProposal | ProposalState::ProposalFailed(_) => {
                        LinearTodo::NoLinearTodo
                    }
                };
                let url = it.notice().url.clone();
                if let LinearTodo::LinearSteps { comment, state } = todo {
                    let mut text = comment.for_display().to_string();
                    if !state.for_display().is_empty() {
                        text = format!("{text}\n\n状態: {}", state.for_display());
                    }
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                if let Some(url) = url {
                    cx.open_url(&url);
                }
            }
            Msg::StartCorrection => {
                let id = self.core.read(cx).current().map(|i| i.id().clone());
                if id.is_some() {
                    self.correcting = id;
                    self.correction.update(cx, |st, cx| {
                        st.set_value("", window, cx);
                        st.focus(window, cx);
                    });
                }
            }
            Msg::CancelCorrection => {
                self.correcting = None;
                self.focus.focus(window, cx);
            }
            Msg::SubmitCorrection => {
                let text = self.correction.read(cx).value().to_string();
                if text.trim().is_empty() {
                    return true;
                }
                self.core.update(cx, |s, _| s.remake_proposal(text));
                self.correcting = None;
                self.focus.focus(window, cx);
            }
            Msg::SaveKey(secret) => {
                let Some((_, input)) = self.key_inputs.iter().find(|(k, _)| k == secret) else {
                    return true;
                };
                let value = input.read(cx).unmask_value().to_string();
                if value.trim().is_empty() {
                    return true;
                }
                let _ = self
                    .core
                    .read(cx)
                    .engine()
                    .set_secret(*secret, Some(&value));
                input.update(cx, |st, cx| st.set_value("", window, cx));
            }
            Msg::DeleteKey(secret) => {
                let _ = self.core.read(cx).engine().set_secret(*secret, None);
            }
            Msg::SetHermes(on) => {
                let command = self.hermes_command.read(cx).value().to_string();
                self.core.read(cx).engine().set_hermes(*on, &command);
            }
            Msg::SaveHermesCommand => {
                let command = self.hermes_command.read(cx).value().to_string();
                let on = self.status.hermes_enabled;
                self.core.read(cx).engine().set_hermes(on, &command);
            }
            _ => return false,
        }
        true
    }

    /// The failed Hermes and Slack replies, newest first (送れなかった).
    pub(crate) fn failed_replies(&self, cx: &App) -> Vec<EntryId> {
        let s = self.core.read(cx);
        s.db()
            .log()
            .iter()
            .rev()
            .filter(|e| e.reflection() == Reflection::SendFailed)
            .map(|e| e.id())
            .collect()
    }

    /// The proposal of the open item, if any (for the keys).
    fn proposal_state(&self, cx: &App) -> Option<ProposalState> {
        let s = self.core.read(cx);
        let it = s.current()?;
        Some(proposal_of(s.db(), it.id()).clone())
    }

    /// The draft text to start an editor with: the proposal's text while the draft is untouched.
    pub(crate) fn initial_draft(
        &self,
        id: &ItemId,
        draft: &str,
        original: &str,
        cx: &App,
    ) -> String {
        if draft != original {
            return draft.to_string();
        }
        match proposal_of(self.core.read(cx).db(), id) {
            ProposalState::Proposed(p) => match p.content() {
                Content::ReplyBody(t) => t.as_str().to_string(),
                Content::Instruction(t) => t.as_str().to_string(),
                Content::NoContent | Content::AgentAnswers(_) | Content::Reaction(_) => {
                    draft.to_string()
                }
            },
            ProposalState::NoProposal | ProposalState::ProposalFailed(_) => draft.to_string(),
        }
    }

    /// The app's clock: finalizes an expired undo window and wakes snoozed
    /// items (FinalizePendingAction, WakeSnoozedItems), and redraws the toast
    /// countdown.
    fn start_clock(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let alive = this
                    .update(cx, |this, cx| {
                        let now = this.now(cx);
                        let changed = this.core.update(cx, |s, _| {
                            let ticked = s.tick(&now);
                            let synced = s.sync();
                            ticked || synced
                        });
                        let status = this.core.read(cx).engine().status();
                        let status_changed = status != this.status;
                        this.status = status;
                        if changed || status_changed || this.core.read(cx).pending().is_some() {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
    }

    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.dark = !self.dark;
        theme::apply(self.dark, cx);
        cx.notify();
    }

    // ---------- text inputs ----------

    /// The reply editor for an item, created on first show.
    pub(crate) fn draft_input(
        &mut self,
        id: &ItemId,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(e) = self.drafts.get(id) {
            return e.clone();
        }
        let text = text.to_string();
        let e = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx).rows(7);
            s.set_value(text, window, cx);
            s
        });
        let sub = cx.subscribe_in(
            &e,
            window,
            |this: &mut Self, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    this.send(Msg::EditDraft(v), window, cx);
                }
            },
        );
        self._subs.push(sub);
        self.drafts.insert(id.clone(), e.clone());
        e
    }

    /// The free-text answer box for question `q`.
    pub(crate) fn free_input(
        &mut self,
        id: &ItemId,
        q: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let key = (id.clone(), q);
        if let Some(e) = self.free.get(&key) {
            return e.clone();
        }
        let e = cx.new(|cx| TextareaState::new(window, cx).rows(3));
        let sub = cx.subscribe_in(
            &e,
            window,
            move |this: &mut Self, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    this.send(Msg::Answer(q, QuestionAnswer::Write(text)), window, cx);
                }
            },
        );
        self._subs.push(sub);
        self.free.insert(key, e.clone());
        e
    }

    fn typing(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).focus_handle(cx).is_focused(window)
            || self.correction.read(cx).focus_handle(cx).is_focused(window)
            || self
                .hermes_command
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .key_inputs
                .iter()
                .any(|(_, e)| e.read(cx).focus_handle(cx).is_focused(window))
            // The model picker, closed or open (its list holds the focus while open).
            || self
                .model_select
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .drafts
                .values()
                .chain(self.free.values())
                .any(|e| e.read(cx).focus_handle(cx).is_focused(window))
    }

    fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Refill the model picker when the runtime's model list or the saved model changed.
    fn sync_model_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.core.read(cx).settings().model().as_str().to_string();
        let choices = model_choices(&self.status.models, &current);
        if choices != self.model_choices {
            self.model_choices = choices.clone();
            self.model_select.update(cx, |s, cx| {
                s.set_items(SearchableVec::new(choices), window, cx)
            });
        }
        let stale = self.model_select.read(cx).selected_value() != Some(&current);
        if stale {
            self.model_select
                .update(cx, |s, cx| s.set_selected_value(&current, window, cx));
        }
    }

    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.send(Msg::SetQuery(String::new()), window, cx);
    }

    pub(crate) fn reset_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.send(Msg::SetQuery(String::new()), window, cx);
        self.send(Msg::SetFilter(None), window, cx);
    }

    /// Enter in an open item: into the draft, else the first free answer.
    fn focus_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.core.read(cx).current().cloned() else {
            return;
        };
        let target = match it.body() {
            ItemBody::Thread { draft, .. }
            | ItemBody::Mail { draft, .. }
            | ItemBody::TurnEnded { draft, .. }
            | ItemBody::AgentStopped { draft, .. } => {
                Some(self.draft_input(it.id(), draft.text(), window, cx))
            }
            ItemBody::Clarify { questions } => questions
                .iter()
                .position(|q| matches!(q, Question::Free { .. }))
                .map(|q| self.free_input(it.id(), q, window, cx)),
            _ => None,
        };
        if let Some(t) = target {
            t.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    // ---------- keyboard ----------

    /// One handler for the whole window, in the mock's order: open dialog,
    /// Ctrl+Enter, text fields, then the Gmail letters. Returns true when
    /// the key was used.
    fn on_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = ks.key.as_str();
        let ch = ks
            .key_char
            .as_deref()
            .filter(|c| c.chars().count() == 1)
            .unwrap_or(key)
            .to_lowercase();
        let m = ks.modifiers;
        let cmd = m.control || m.platform;
        let s = self.core.read(cx);
        let (view, mode) = (s.view(), s.mode());
        let current = s.current().cloned();
        let dialog = matches!(s.db().awaiting(), Awaiting::Showing(_));
        let menu = s.menu().clone();
        let snooze_options: Vec<SnoozeOption> = s
            .snooze_options(self.now(cx))
            .into_iter()
            .map(|(o, _)| o)
            .collect();

        if dialog {
            match key {
                "escape" => self.send(Msg::Confirm(ConfirmationAnswer::Cancel), window, cx),
                "enter" => self.send(Msg::Confirm(ConfirmationAnswer::Proceed), window, cx),
                _ => {}
            }
            return true;
        }
        match menu {
            Menu::Closed => {}
            Menu::Snooze(_) => {
                if key == "escape" {
                    self.send(Msg::CloseMenu, window, cx);
                } else if let Some(option) = key
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| snooze_options.get(i))
                {
                    self.send(Msg::PickSnooze(*option), window, cx);
                }
                return true;
            }
            Menu::Keys => {
                if matches!(key, "escape" | "enter") {
                    self.send(Msg::CloseMenu, window, cx);
                }
                return true;
            }
        }

        if key == "enter" && cmd && self.correction.read(cx).focus_handle(cx).is_focused(window) {
            self.send(Msg::SubmitCorrection, window, cx);
            return true;
        }
        if key == "enter" && cmd && view == View::Queue {
            if let Some(it) = &current
                && let Some(b) = button_for_key(it, 'a')
            {
                self.send(Msg::Press(b), window, cx);
            }
            return true;
        }

        if self.typing(window, cx) {
            let in_search = self.search_focused(window, cx);
            match key {
                "escape" if self.correction.read(cx).focus_handle(cx).is_focused(window) => {
                    self.send(Msg::CancelCorrection, window, cx);
                    true
                }
                "escape" => {
                    if in_search && !self.core.read(cx).query().is_empty() {
                        self.clear_search(window, cx);
                    }
                    self.focus.focus(window, cx);
                    cx.notify();
                    true
                }
                "enter" if in_search => {
                    self.focus.focus(window, cx);
                    cx.notify();
                    true
                }
                _ => false,
            }
        } else {
            if cmd || m.alt {
                return false;
            }
            if key == "escape" {
                if view == View::Queue && mode == Mode::Detail {
                    self.send(Msg::Back, window, cx);
                }
                return true;
            }
            if let Some(t) = self.g_at.take()
                && t.elapsed() < Duration::from_millis(1200)
            {
                let dest = match ch.as_str() {
                    "q" => Some(View::Queue),
                    "l" => Some(View::Log),
                    "m" => Some(View::Metrics),
                    "s" => Some(View::Settings),
                    _ => None,
                };
                if let Some(v) = dest {
                    self.send(Msg::SetView(v), window, cx);
                }
                return true;
            }
            match ch.as_str() {
                "g" => {
                    self.g_at = Some(Instant::now());
                    return true;
                }
                "?" => {
                    self.send(Msg::ShowKeys, window, cx);
                    return true;
                }
                "z" => {
                    self.send(Msg::Undo, window, cx);
                    return true;
                }
                "t" => {
                    if let Some(entry) = self.failed_replies(cx).first() {
                        self.send(Msg::RetryReply(*entry), window, cx);
                    }
                    return true;
                }
                _ => {}
            }
            if view != View::Queue {
                return false;
            }
            if ch == "j" || key == "down" {
                self.send(Msg::Step(1), window, cx);
                return true;
            }
            if ch == "k" || key == "up" {
                self.send(Msg::Step(-1), window, cx);
                return true;
            }
            if ch == "/" {
                if mode == Mode::Detail {
                    self.send(Msg::Back, window, cx);
                }
                self.focus_search(window, cx);
                return true;
            }
            let Some(it) = current else { return false };
            if key == "enter" {
                if mode == Mode::List {
                    self.send(Msg::Open(it.id().clone()), window, cx);
                } else {
                    self.focus_field(window, cx);
                }
                return true;
            }
            if ch == "r" {
                if let Some(d) = it.draft() {
                    if mode == Mode::List {
                        self.send(Msg::Open(it.id().clone()), window, cx);
                    }
                    let e = self.draft_input(it.id(), d.text(), window, cx);
                    e.update(cx, |s, cx| s.focus(window, cx));
                    return true;
                }
                return false;
            }
            match ch.as_str() {
                "p" => {
                    match self.proposal_state(cx) {
                        Some(ProposalState::Proposed(_)) => {
                            self.send(Msg::AcceptProposal, window, cx);
                        }
                        Some(ProposalState::ProposalFailed(_)) => {
                            self.send(Msg::RetryProposal, window, cx);
                        }
                        Some(ProposalState::NoProposal) | None => {}
                    }
                    return true;
                }
                "c" => {
                    if !matches!(
                        self.proposal_state(cx),
                        Some(ProposalState::NoProposal) | None
                    ) {
                        if mode == Mode::List {
                            self.send(Msg::Open(it.id().clone()), window, cx);
                        }
                        self.send(Msg::StartCorrection, window, cx);
                    }
                    return true;
                }
                "n" => {
                    self.send(Msg::Skip, window, cx);
                    return true;
                }
                "l" => {
                    self.send(Msg::CopyToLinear, window, cx);
                    return true;
                }
                _ => {}
            }
            let Some(c) = ch.chars().next() else {
                return false;
            };
            if let Some(b) = button_for_key(&it, c) {
                self.send(Msg::Press(b), window, cx);
                return true;
            }
            false
        }
    }
}

/// `ctrl-enter`, `j`, `escape` → a keystroke as the platform reports it.
fn parse_key(spec: &str) -> Keystroke {
    let mut parts: Vec<&str> = spec.split('-').collect();
    let key = parts.pop().unwrap_or_default().to_string();
    let modifiers = Modifiers {
        control: parts.contains(&"ctrl"),
        alt: parts.contains(&"alt"),
        shift: parts.contains(&"shift"),
        platform: parts.contains(&"cmd"),
        function: false,
    };
    let key_char = (key.chars().count() == 1).then(|| key.clone());
    Keystroke {
        key,
        key_char,
        modifiers,
    }
}

impl Render for Kuvert {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(after) = self.exit_after.take() {
            // Smoke runs: quit cleanly once the window has drawn.
            cx.spawn(async move |_, cx: &mut AsyncApp| {
                cx.background_executor().timer(after).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
        if !self.script.is_empty() {
            // Screenshot runs: play keys through the same handler as the keyboard.
            let keys = std::mem::take(&mut self.script);
            cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                for ks in keys {
                    let _ = this.update_in(cx, |this, window, cx| this.on_key(&ks, window, cx));
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
            })
            .detach();
        }
        let p = self.pal();
        // Text inputs for the open item exist before the tree borrows the state.
        self.prepare_inputs(window, cx);
        self.sync_model_select(window, cx);
        div()
            .id("root")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .size_full()
            .bg(p.bg)
            .text_color(p.ink)
            .font_family(theme::FONT)
            .text_size(px(theme::TEXT_BASE))
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .child(self.main(cx)),
            )
            .children(self.toast(cx))
            .children(self.overlay(cx))
    }
}

/// The OS clock as a domain time.
pub(crate) fn system_now() -> Timestamp {
    Timestamp::from_millis(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
    )
}
