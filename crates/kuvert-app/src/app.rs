//! The window's root view: holds the session (core state + workflows), turns
//! keys and clicks into `Msg`s, and owns the view-only state (text inputs,
//! focus, the clock).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use kuvert_core::display::{Button, Tone, button_for_key};
use kuvert_core::domain::answer_confirmation::ConfirmationAnswer;
use kuvert_core::domain::queue::{
    Awaiting, ConfirmCategory, ItemBody, Question, QuestionAnswer, SnoozeOption, Source,
};
use kuvert_core::domain::reconnect_source::ReauthResult;
use kuvert_core::domain::simple_types::{Grace, ItemId, Timestamp};
use kuvert_core::domain::visible_items::Sort;
use kuvert_core::engine::MemoryEngine;
use kuvert_core::sample::SampleData;
use kuvert_core::session::{Menu, Mode, Session, View};

/// The screen state over the store the app runs on.
pub(crate) type Core = Session<MemoryEngine>;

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
}

pub struct Kuvert {
    pub(crate) core: Entity<Core>,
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
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        theme::apply(dark, cx);
        let sample = SampleData::bundled().expect("bundled sample.json parses");
        let core = cx.new(|_| Session::sample(sample));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("絞り込む"));
        let mut subs = vec![cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let q = state.read(cx).value().to_string();
                    this.send(Msg::SetQuery(q), window, cx);
                }
            },
        )];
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
                // Opening the source page is outside the queue (as the mock).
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
                    let _ = s.reconnect(source, ReauthResult::ReauthSucceeded, &now);
                }
                Msg::SetConfirm(cat, on) => s.set_confirm(cat, on),
                Msg::SetGrace(g) => s.set_grace(g),
                Msg::SetWriteBack(on) => s.set_write_back(on),
                Msg::SetTone(t) => s.set_tone(t),
                Msg::EditDraft(text) => s.edit_draft(text),
                Msg::Answer(q, answer) => s.answer_question(q, answer),
            }
        });
        if refocus && !self.typing(window, cx) {
            self.focus.focus(window, cx);
        }
        cx.notify();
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
                        let changed = this.core.update(cx, |s, _| s.tick(&now));
                        if changed || this.core.read(cx).pending().is_some() {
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
            || self
                .drafts
                .values()
                .chain(self.free.values())
                .any(|e| e.read(cx).focus_handle(cx).is_focused(window))
    }

    fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).focus_handle(cx).is_focused(window)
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
            ItemBody::Thread { draft, .. } | ItemBody::Mail { draft, .. } => {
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
