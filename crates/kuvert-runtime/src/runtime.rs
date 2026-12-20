//! The runtime: the SQLite store, and a tokio runtime on its own thread that moves things in and
//! out — the Linear and Slack pollers, the Hermes webhook receiver and reconcile, Claude proposals
//! for `ItemIngested`, and the outbox runner that answers Hermes and Slack for `ActionFinalized`.
//!
//! The UI holds a [`Runtime`], which is a `kuvert_core::engine::Engine`: commands go in (each one
//! load → decide → save in one transaction), the queue comes back as a snapshot. Work started
//! here reaches the UI through [`Engine::sync`] (a revision counter) and [`Runtime::status`].
//!
//! Spec: docs/workflows/README.md (Rust への対応: no transaction is open across a Claude or Hermes
//! call — the store lock is taken to decide, released for the call, and taken again to record),
//! apply-to-source.md (B8: one automatic resend after 5 s, then the person retries; C5: Slack is
//! written ahead as 届いたか分からない, and a lost answer is checked after 30 s before one resend).
//! One send per audit entry at a time: the decision to send and the claim on the entry are taken
//! in one store transaction, so 再試行 and the automatic resend never both send. That claim lives in
//! one process, so one runtime owns a data directory: a second one on the same directory does not
//! start ([`StartError::AlreadyRunning`]), or two runtimes would send the same Slack reply twice.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{File, TryLockError};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use kuvert_core::command::{Change, Command, Request, WorkflowError};
use kuvert_core::domain::apply_to_source::{
    HermesAnswer, ReplyDecision, ReplyRequest, SlackAnswer, SlackCheck, SlackRequest, decide_reply,
};
use kuvert_core::domain::ingest_linear::LinearPage;
use kuvert_core::domain::ingest_slack::SlackSignal;
use kuvert_core::domain::propose_action::{ClaudeAnswer, prepare_proposal};
use kuvert_core::domain::queue::{Connection, DecisionQueue, QueueEvent, SlackAccount, Source};
use kuvert_core::domain::reconnect_source::ReauthResult;
use kuvert_core::domain::remake_proposal::prepare_remake;
use kuvert_core::domain::simple_types::{EntryId, ItemId, Timestamp};
use kuvert_core::engine::Engine;
use kuvert_hermes::gateway::HermesCommand;
use kuvert_hermes::webhook::{PATH, Received, Receiver};
use kuvert_secrets::Secret;
use tokio::sync::mpsc;

use crate::config::{Config, DEFAULT_WEBHOOK_PORT};
use crate::hermes::{self, Link, MIN_VERSION};
use crate::secrets::{Secrets, webhook_secret};
use crate::store::{Committed, Store, StoreError};
use crate::{claude, linear, slack};

/// How often Linear is read, and Hermes's open waits are listed again.
pub const POLL_EVERY: Duration = Duration::from_secs(60);
/// B8: a failed Hermes reply is sent once more after this long.
pub const RESEND_AFTER: Duration = Duration::from_secs(5);
/// How often a webhook port another program holds (another kuvert) is tried again.
pub const REBIND_EVERY: Duration = Duration::from_secs(5);

const META_HERMES_ON: &str = "hermes.enabled";
const META_HERMES_COMMAND: &str = "hermes.command";
const META_HERMES_PORT: &str = "hermes.port";
/// When Slack was last read whole (millis); conversations without a cursor start a day before.
const META_SLACK_POLLED: &str = "slack.polled_at";
/// Overlap with the last read: `search.messages` filters by date only.
const SLACK_OVERLAP: Duration = Duration::from_secs(24 * 60 * 60);

/// The Hermes side, as Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HermesState {
    /// Integration off (the default).
    #[default]
    Off,
    /// Receiving webhooks; the gateway answered `hermes --version` with a usable version.
    Ready { version: String },
    /// B3: older than v1.0.0.
    TooOld { version: String },
    /// Receiving webhooks, but `hermes` could not be run.
    NoCommand { message: String },
    /// The webhook port could not be opened.
    PortBusy { message: String },
}

/// Linear or Claude, as Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LinkState {
    #[default]
    NoKey,
    /// A key is set; nothing has been tried yet.
    Unknown,
    Ok,
    Failing(String),
}

/// What the runtime is doing, for Settings and the item screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    pub sample: bool,
    pub anthropic_key: bool,
    pub linear_key: bool,
    pub slack_key: bool,
    /// From `GET /v1/models`; the default model alone until fetched.
    pub models: Vec<String>,
    pub hermes_enabled: bool,
    pub hermes_command: String,
    pub webhook_url: String,
    /// The secret to paste into Hermes's `hooks.outbound` (not an API key).
    pub webhook_secret: Option<String>,
    pub hermes: HermesState,
    pub linear: LinkState,
    pub slack: LinkState,
    pub claude: LinkState,
    /// Items whose proposal is being made now.
    pub proposing: BTreeSet<ItemId>,
    /// Items whose last remake failed (the old proposal stays).
    pub remake_failed: BTreeSet<ItemId>,
    pub data_file: Option<PathBuf>,
}

enum Job {
    Outbox,
    Finished(i64),
    Request(Request),
    PollLinear,
    PollSlack,
    Reconcile,
    Reconfigure,
    Shutdown,
}

struct Shared {
    store: Mutex<Store>,
    /// Audit entries whose send (or check) is under way: one at a time per entry.
    sending: Mutex<HashSet<EntryId>>,
    revision: AtomicU64,
    status: Mutex<Status>,
    secrets: Arc<dyn Secrets>,
    config: Config,
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

fn now() -> Timestamp {
    Timestamp::from_millis(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
    )
}

impl Shared {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn status(&self) -> MutexGuard<'_, Status> {
        self.status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn bump(&self) {
        self.revision.fetch_add(1, Ordering::SeqCst);
    }

    /// One workflow, in one transaction. A store error is logged and saves nothing.
    fn commit(&self, command: &Command, delivery: Option<&str>) -> Committed {
        let result = self.store().commit(command, now(), delivery);
        match result {
            Ok(c) => {
                if matches!(c, Committed::Saved(_)) {
                    self.bump();
                }
                c
            }
            Err(e) => {
                eprintln!("kuvert: store: {e}");
                Committed::Duplicate
            }
        }
    }

    fn load(&self) -> Option<DecisionQueue> {
        self.store()
            .load()
            .map_err(|e| eprintln!("kuvert: store: {e}"))
            .ok()
    }

    fn meta(&self, key: &str) -> Option<String> {
        self.store().meta(key).ok().flatten()
    }

    fn change(&self, change: &Change) {
        if let Err(e) = self.store().change(change) {
            eprintln!("kuvert: store: {e}");
        }
        self.bump();
    }

    /// apply-to-source's decision and the claim on the entry, in one store transaction: decide;
    /// when it sends (or checks) and no other send of the entry is under way, claim the entry and
    /// save the write-ahead (Slack: 届いたか分からない). `None` when there is nothing to send now.
    fn begin_reply(self: &Arc<Self>, entry: EntryId) -> Option<(Begun, Claim)> {
        let result = self.store().transact(|db| {
            let decision = match decide_reply(db, entry) {
                Ok(d) => d,
                Err(_) => return (None, None),
            };
            let begun = match decision {
                ReplyDecision::NothingToSend | ReplyDecision::AlreadyHandled => {
                    return (None, None);
                }
                ReplyDecision::SkipResolved(saved) => return (Some(*saved), None),
                ReplyDecision::MustSend(request) => (None, Begun::Hermes(request)),
                ReplyDecision::SlackCheckFirst(request) => (None, Begun::SlackCheck(request)),
                ReplyDecision::SlackSendNow(saved, request) => {
                    (Some(*saved), Begun::SlackSend(request))
                }
            };
            let mut sending = self
                .sending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if sending.insert(entry) {
                (begun.0, Some(begun.1))
            } else {
                // Another send of this entry is under way; it records the outcome.
                (None, None)
            }
        });
        self.bump();
        match result {
            Ok(Some(begun)) => Some((
                begun,
                Claim {
                    shared: self.clone(),
                    entry,
                },
            )),
            Ok(None) => None,
            Err(e) => {
                eprintln!("kuvert: store: {e}");
                // The claim may have been taken before the write failed.
                self.sending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&entry);
                None
            }
        }
    }
}

/// What [`Shared::begin_reply`] decided to do.
enum Begun {
    Hermes(ReplyRequest),
    SlackSend(SlackRequest),
    SlackCheck(SlackRequest),
}

/// The claim on an entry's send; released when the outcome is recorded (dropped).
struct Claim {
    shared: Arc<Shared>,
    entry: EntryId,
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.shared
            .sending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.entry);
    }
}

/// How one send (or check) ended, for the resend policy.
enum Sent {
    /// Delivered, refused for good, or nothing to do.
    Done,
    /// Not sent; may be sent again (after `Retry-After` when Slack gave one).
    Failed(Option<Duration>),
    /// Slack may or may not have it: check after [`Config::slack_check_after`].
    Unknown,
    /// The check found no post of mine: send again (once).
    NotFound,
    /// Slack could not be read to check; the entry stays 届いたか分からない.
    CheckFailed,
}

/// Why [`Runtime::start`] did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// Another kuvert holds the data directory's lock file.
    #[error("kuvert はもう起動しています")]
    AlreadyRunning,
    #[error("lock file {path}: {source}")]
    Lock {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Take the lock file that makes one runtime the owner of a data directory. The OS releases it
/// when the process ends, so a crash leaves nothing to clean up; the file itself stays.
fn lock_data_dir(dir: &Path) -> Result<File, StartError> {
    let path = dir.join("kuvert.lock");
    let opened = std::fs::create_dir_all(dir).and_then(|()| {
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
    });
    let file = opened.map_err(|source| StartError::Lock {
        path: path.clone(),
        source,
    })?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(StartError::AlreadyRunning),
        Err(TryLockError::Error(source)) => Err(StartError::Lock { path, source }),
    }
}

/// The handle the UI holds. Dropping it stops the runtime thread.
pub struct Runtime {
    shared: Arc<Shared>,
    jobs: mpsc::UnboundedSender<Job>,
    db: DecisionQueue,
    seen: u64,
    thread: Option<std::thread::JoinHandle<()>>,
    /// The data directory's lock (none for the sample). Last, so it is released after the
    /// thread has stopped and the store is closed.
    _lock: Option<File>,
}

impl Runtime {
    /// Lock the data directory, open the store (the SQLite file, or memory for the sample) and
    /// start the runtime thread. `seed` is the sample's first state.
    pub fn start(
        config: Config,
        secrets: Arc<dyn Secrets>,
        seed: Option<DecisionQueue>,
    ) -> Result<Runtime, StartError> {
        let (lock, mut store, data_file) = if config.sample {
            (None, Store::in_memory()?, None)
        } else {
            let lock = lock_data_dir(&config.data_dir)?;
            let store = Store::open(&config.database())?;
            (Some(lock), store, Some(config.database()))
        };
        if let Some(db) = &seed {
            store.seed(db)?;
        }
        let db = store.load()?;
        let port = store
            .meta(META_HERMES_PORT)?
            .and_then(|p| p.parse().ok())
            .unwrap_or(DEFAULT_WEBHOOK_PORT);
        let status = Status {
            sample: config.sample,
            models: vec![kuvert_claude::DEFAULT_MODEL.to_owned()],
            hermes_enabled: store.meta(META_HERMES_ON)?.as_deref() == Some("true"),
            hermes_command: store
                .meta(META_HERMES_COMMAND)?
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "hermes".to_owned()),
            webhook_url: format!("http://127.0.0.1:{port}{PATH}"),
            data_file,
            ..Status::default()
        };
        let shared = Arc::new(Shared {
            store: Mutex::new(store),
            sending: Mutex::new(HashSet::new()),
            revision: AtomicU64::new(0),
            status: Mutex::new(status),
            secrets,
            config,
        });
        let (jobs, rx) = mpsc::unbounded_channel();
        let thread = {
            let shared = shared.clone();
            let jobs = jobs.clone();
            std::thread::Builder::new()
                .name("kuvert-runtime".into())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(2)
                        .enable_all()
                        .build();
                    match rt {
                        Ok(rt) => rt.block_on(Worker::run(shared, jobs, rx)),
                        Err(e) => eprintln!("kuvert: runtime: {e}"),
                    }
                })
                .ok()
        };
        Ok(Runtime {
            shared,
            jobs,
            db,
            seen: 0,
            thread,
            _lock: lock,
        })
    }

    pub fn status(&self) -> Status {
        self.shared.status().clone()
    }

    /// Set (Some) or delete (None) an API key in the credential store.
    pub fn set_secret(&self, secret: Secret, value: Option<&str>) -> Result<(), String> {
        match value.map(str::trim) {
            Some(v) if !v.is_empty() => self.shared.secrets.set(secret, v)?,
            Some(_) | None => self.shared.secrets.delete(secret)?,
        }
        if secret == Secret::SlackUserToken && value.is_none_or(|v| v.trim().is_empty()) {
            // The person removed the token: forget whose it was (a new owner may be pasted).
            self.shared.change(&Change::ForgetSlackAccount);
        }
        let _ = self.jobs.send(Job::Reconfigure);
        if secret == Secret::LinearApiKey {
            let _ = self.jobs.send(Job::PollLinear);
        }
        if secret == Secret::SlackUserToken {
            let _ = self.jobs.send(Job::PollSlack);
        }
        Ok(())
    }

    pub fn set_hermes(&self, enabled: bool, command: &str) {
        {
            let mut store = self.shared.store();
            let _ = store.set_meta(META_HERMES_ON, if enabled { "true" } else { "false" });
            let _ = store.set_meta(META_HERMES_COMMAND, command.trim());
        }
        let _ = self.jobs.send(Job::Reconfigure);
    }

    /// The webhook port (tests; the default is [`DEFAULT_WEBHOOK_PORT`]).
    pub fn set_webhook_port(&self, port: u16) {
        let _ = self
            .shared
            .store()
            .set_meta(META_HERMES_PORT, &port.to_string());
        let _ = self.jobs.send(Job::Reconfigure);
    }

    /// Read Linear now (also after a reconnect).
    pub fn poll_linear(&self) {
        let _ = self.jobs.send(Job::PollLinear);
    }

    /// Read Slack now (also after a reconnect).
    pub fn poll_slack(&self) {
        let _ = self.jobs.send(Job::PollSlack);
    }

    /// List Hermes's open waits now.
    pub fn reconcile(&self) {
        let _ = self.jobs.send(Job::Reconcile);
    }

    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::SeqCst)
    }

    /// The pending outbox rows (tests and the headless runner).
    pub fn outbox_len(&self) -> usize {
        self.shared.store().pending_events().map_or(0, |r| r.len())
    }

    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        let _ = self.jobs.send(Job::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn reload(&mut self) {
        self.seen = self.revision();
        if let Some(db) = self.shared.load() {
            self.db = db;
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Engine for Runtime {
    fn execute(
        &mut self,
        command: Command,
        at: Timestamp,
    ) -> Result<Vec<QueueEvent>, WorkflowError> {
        let result = self.shared.store().commit(&command, at, None);
        let out = match result {
            Ok(Committed::Saved(events)) => {
                self.shared.bump();
                if !events.is_empty() {
                    let _ = self.jobs.send(Job::Outbox);
                }
                Ok(events)
            }
            Ok(Committed::Rejected(e)) => Err(e),
            Ok(Committed::Duplicate | Committed::Unchanged) => Ok(Vec::new()),
            Err(e) => {
                eprintln!("kuvert: store: {e}");
                Ok(Vec::new())
            }
        };
        self.reload();
        out
    }

    fn change(&mut self, change: Change) {
        if let Err(e) = self.shared.store().change(&change) {
            eprintln!("kuvert: store: {e}");
        }
        self.shared.bump();
        self.reload();
    }

    fn request(&mut self, request: Request) {
        let _ = self.jobs.send(Job::Request(request));
    }

    fn db(&self) -> &DecisionQueue {
        &self.db
    }

    fn sync(&mut self) -> bool {
        if self.revision() == self.seen {
            return false;
        }
        self.reload();
        true
    }
}

// ---------------------------------------------------------------------------------------------
// The runtime thread
// ---------------------------------------------------------------------------------------------

struct Webhook {
    port: u16,
    secret: String,
    task: tokio::task::JoinHandle<()>,
}

struct Worker {
    shared: Arc<Shared>,
    jobs: mpsc::UnboundedSender<Job>,
    in_flight: HashSet<i64>,
    link: Option<Arc<tokio::sync::Mutex<Link>>>,
    webhook: Option<Webhook>,
    /// Set while the webhook port could not be opened: what [`Worker::rebind`] tries again.
    unbound: Option<(HermesCommand, u16)>,
    deliveries: (mpsc::Sender<Received>, mpsc::Receiver<Received>),
    slack: slack::Poller,
    /// The latest assistant text per Hermes session (`post_llm_call`), a turn report's body.
    reports: HashMap<String, String>,
}

impl Worker {
    async fn run(
        shared: Arc<Shared>,
        jobs: mpsc::UnboundedSender<Job>,
        mut rx: mpsc::UnboundedReceiver<Job>,
    ) {
        let mut w = Worker {
            shared,
            jobs,
            in_flight: HashSet::new(),
            link: None,
            webhook: None,
            unbound: None,
            deliveries: mpsc::channel(256),
            reports: HashMap::new(),
            slack: slack::Poller::default(),
        };
        w.reconfigure().await;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut poll = tokio::time::interval(POLL_EVERY);
        let mut rebind = tokio::time::interval(REBIND_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        rebind.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let _ = w.jobs.send(Job::Outbox);
        loop {
            tokio::select! {
                job = rx.recv() => match job {
                    None | Some(Job::Shutdown) => break,
                    Some(job) => w.handle(job).await,
                },
                Some(received) = w.deliveries.1.recv() => w.ingest_delivery(&received),
                _ = tick.tick() => w.tick(),
                _ = rebind.tick() => w.rebind().await,
                _ = poll.tick() => {
                    w.poll_linear().await;
                    w.poll_slack().await;
                    w.reconcile().await;
                }
            }
        }
        if let Some(h) = w.webhook.take() {
            h.task.abort();
        }
    }

    async fn handle(&mut self, job: Job) {
        match job {
            Job::Outbox => self.outbox(),
            Job::Finished(seq) => {
                self.in_flight.remove(&seq);
            }
            Job::Request(r) => self.request(r),
            Job::PollLinear => self.poll_linear().await,
            Job::PollSlack => self.poll_slack().await,
            Job::Reconcile => self.reconcile().await,
            Job::Reconfigure => self.reconfigure().await,
            Job::Shutdown => {}
        }
    }

    fn offline(&self) -> bool {
        self.shared.config.sample
    }

    /// The grace period ends and snoozes wake even while the window is idle.
    fn tick(&self) {
        // The sample runs on its own fictional clock, which only the window knows.
        if self.offline() {
            return;
        }
        for command in [Command::Finalize, Command::Wake] {
            if let Committed::Saved(events) = self.shared.commit(&command, None)
                && !events.is_empty()
            {
                let _ = self.jobs.send(Job::Outbox);
            }
        }
    }

    // ----- settings

    async fn reconfigure(&mut self) {
        let s = &self.shared.secrets;
        let anthropic = s.get(Secret::AnthropicApiKey).is_some();
        let linear = s.get(Secret::LinearApiKey).is_some();
        let slack_key = s.get(Secret::SlackUserToken).is_some();
        let enabled = self.shared.meta(META_HERMES_ON).as_deref() == Some("true");
        let command = self
            .shared
            .meta(META_HERMES_COMMAND)
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "hermes".to_owned());
        let port = self
            .shared
            .meta(META_HERMES_PORT)
            .and_then(|p| p.parse().ok())
            .unwrap_or(DEFAULT_WEBHOOK_PORT);
        {
            let mut st = self.shared.status();
            st.anthropic_key = anthropic;
            st.linear_key = linear;
            st.slack_key = slack_key;
            st.hermes_enabled = enabled;
            st.hermes_command = command.clone();
            st.webhook_url = format!("http://127.0.0.1:{port}{PATH}");
            st.claude = match (anthropic, &st.claude) {
                (false, _) => LinkState::NoKey,
                (true, LinkState::NoKey) => LinkState::Unknown,
                (true, other) => other.clone(),
            };
            st.linear = match (linear, &st.linear) {
                (false, _) => LinkState::NoKey,
                (true, LinkState::NoKey) => LinkState::Unknown,
                (true, other) => other.clone(),
            };
            st.slack = match (slack_key, &st.slack) {
                (false, _) => LinkState::NoKey,
                (true, LinkState::NoKey) => LinkState::Unknown,
                (true, other) => other.clone(),
            };
        }
        if anthropic && !self.offline() {
            self.fetch_models().await;
        }
        if !enabled || self.offline() {
            if let Some(h) = self.webhook.take() {
                h.task.abort();
            }
            self.link = None;
            self.unbound = None;
            let mut st = self.shared.status();
            st.hermes = HermesState::Off;
            st.webhook_secret = None;
            return;
        }
        let hermes = HermesCommand {
            program: PathBuf::from(&command),
            envs: Vec::new(),
        };
        // Replies and reconcile reach Hermes through its gateway, not through the webhook port:
        // a port another program holds (a second kuvert) stops intake only.
        self.link = Some(Arc::new(tokio::sync::Mutex::new(Link::new(hermes.clone()))));
        self.open_hermes(hermes, port).await;
        let _ = self.jobs.send(Job::Reconcile);
    }

    /// Open the webhook port, then check `hermes --version`. While the port cannot be opened,
    /// [`Worker::rebind`] tries again every [`REBIND_EVERY`].
    async fn open_hermes(&mut self, hermes: HermesCommand, port: u16) {
        self.unbound = Some((hermes.clone(), port));
        let secret = match webhook_secret(self.shared.secrets.as_ref()) {
            Ok(s) => s,
            Err(e) => {
                self.shared.status().hermes = HermesState::PortBusy { message: e };
                return;
            }
        };
        self.shared.status().webhook_secret = Some(secret.clone());
        let same = self
            .webhook
            .as_ref()
            .is_some_and(|h| h.port == port && h.secret == secret && !h.task.is_finished());
        if !same {
            if let Some(h) = self.webhook.take() {
                h.task.abort();
            }
            match self.listen(port, &secret).await {
                Ok(task) => {
                    self.webhook = Some(Webhook { port, secret, task });
                }
                Err(message) => {
                    self.shared.status().hermes = HermesState::PortBusy { message };
                    return;
                }
            }
        }
        self.unbound = None;
        let state = match hermes::version(&hermes).await {
            Ok(text) => match hermes::parse_version(&text) {
                Some(v) if v >= MIN_VERSION => HermesState::Ready { version: text },
                Some(_) => HermesState::TooOld { version: text },
                None => HermesState::Ready { version: text },
            },
            Err(message) => HermesState::NoCommand { message },
        };
        self.shared.status().hermes = state;
    }

    /// Try the webhook port again; once it is open, list the waits that opened meanwhile.
    async fn rebind(&mut self) {
        let Some((hermes, port)) = self.unbound.take() else {
            return;
        };
        self.open_hermes(hermes, port).await;
        if self.unbound.is_none() {
            let _ = self.jobs.send(Job::Reconcile);
        }
    }

    async fn listen(&self, port: u16, secret: &str) -> Result<tokio::task::JoinHandle<()>, String> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| e.to_string())?;
        let router = Receiver::new(secret.as_bytes().to_vec(), self.deliveries.0.clone()).router();
        Ok(tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        }))
    }

    async fn fetch_models(&self) {
        let Some(client) = self.claude() else {
            return;
        };
        match client.models().await {
            Ok(models) if !models.is_empty() => {
                let mut st = self.shared.status();
                st.models = models.into_iter().map(|m| m.id).collect();
                st.claude = LinkState::Ok;
            }
            Ok(_) => {}
            Err(e) => self.shared.status().claude = LinkState::Failing(e.to_string()),
        }
    }

    fn claude(&self) -> Option<kuvert_claude::Client> {
        let key = self.shared.secrets.get(Secret::AnthropicApiKey)?;
        kuvert_claude::Client::with_base_url(
            key,
            self.shared.config.claude_base_url.clone(),
            kuvert_claude::DEFAULT_TIMEOUT,
        )
        .ok()
    }

    fn slack_client(&self) -> Option<kuvert_slack::Client> {
        let token = self.shared.secrets.get(Secret::SlackUserToken)?;
        kuvert_slack::Client::with_endpoint(
            token,
            self.shared.config.slack_endpoint.clone(),
            self.shared.config.slack_timeout,
        )
        .ok()
    }

    fn linear_client(&self) -> Option<kuvert_linear::Client> {
        let key = self.shared.secrets.get(Secret::LinearApiKey)?;
        kuvert_linear::Client::with_endpoint(
            key,
            self.shared.config.linear_endpoint.clone(),
            kuvert_linear::DEFAULT_TIMEOUT,
        )
        .ok()
    }

    // ----- intake

    fn ingest_delivery(&mut self, received: &Received) {
        let d = &received.delivery;
        if let Some(report) = hermes::report_of(d) {
            self.reports.insert(d.session_id.clone(), report);
        }
        let report = self.reports.get(&d.session_id).map(String::as_str);
        let Some(signal) = hermes::signal_of(d, now(), report) else {
            return;
        };
        if let Committed::Saved(events) = self
            .shared
            .commit(&Command::IngestHermes(signal), Some(&d.delivery_id))
            && !events.is_empty()
        {
            let _ = self.jobs.send(Job::Outbox);
        }
    }

    async fn reconcile(&mut self) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let open = link.lock().await.open(now()).await;
        let Ok((waits, whole)) = open else {
            return;
        };
        let mut ingested = false;
        for signal in hermes::reconcile_signals(waits, whole) {
            if let Committed::Saved(events) =
                self.shared.commit(&Command::IngestHermes(signal), None)
            {
                ingested |= !events.is_empty();
            }
        }
        if ingested {
            let _ = self.jobs.send(Job::Outbox);
        }
    }

    async fn poll_linear(&mut self) {
        if self.offline() {
            return;
        }
        let Some(client) = self.linear_client() else {
            self.shared.status().linear = LinkState::NoKey;
            return;
        };
        let cursor = self.shared.load().and_then(|db| db.linear_cursor());
        let page = linear::fetch(&client, cursor).await;
        self.shared.status().linear = match &page {
            LinearPage::Fetched(_) => LinkState::Ok,
            LinearPage::Unauthorized => LinkState::Failing("unauthorized".into()),
            LinearPage::Unreachable => LinkState::Failing("unreachable".into()),
        };
        if let Committed::Saved(events) = self.shared.commit(&Command::IngestLinear(page), None)
            && !events.is_empty()
        {
            let _ = self.jobs.send(Job::Outbox);
        }
    }

    /// ingest-slack: check whose token it is (C8), read Slack (C6), and hand each signal to the
    /// domain in its own transaction.
    async fn poll_slack(&mut self) {
        if self.offline() {
            return;
        }
        let Some(client) = self.slack_client() else {
            self.shared.status().slack = LinkState::NoKey;
            return;
        };
        let Some(db) = self.shared.load() else {
            return;
        };
        if let Connection::NeedsReauth(_) = db.sources().get(Source::Slack) {
            self.shared.status().slack = LinkState::Failing("reauth".into());
            return;
        }
        let info = match client.auth_test().await {
            Ok(info) => info,
            Err(e) => {
                let signal = match slack::problem_of(&e) {
                    Some(problem) => SlackSignal::PollAuthFailed(problem),
                    None => SlackSignal::PollUnreachable,
                };
                self.shared.status().slack = LinkState::Failing(e.to_string());
                let c = self.shared.commit(&Command::IngestSlack(signal), None);
                self.after_ingest(&c);
                return;
            }
        };
        let user_name = self.slack.name(&client, &info.user_id).await;
        let owner = SlackAccount {
            team_id: info.team_id.clone(),
            user_id: info.user_id.clone(),
            team_name: info.team.clone(),
            user_name,
        };
        let me = match db.slack_account() {
            None => {
                self.shared
                    .change(&Change::RememberSlackAccount(owner.clone()));
                owner
            }
            Some(account) if account.same_owner(&owner) => account.clone(),
            Some(_) => {
                // C8: never read or answer as someone else.
                self.shared.status().slack = LinkState::Failing("other-account".into());
                return;
            }
        };
        let started = now();
        // C6: the first read goes 3 days back; later ones overlap the last read by a day.
        let back = match self
            .shared
            .meta(META_SLACK_POLLED)
            .and_then(|v| v.parse::<u64>().ok())
        {
            Some(last) => started.millis().saturating_sub(last) + millis(SLACK_OVERLAP),
            None => millis(slack::FIRST_READ),
        };
        let since_at = Timestamp::from_millis(started.millis().saturating_sub(back));
        let polled = self
            .slack
            .poll(&client, &db, &me, &info.url, since_at)
            .await;
        let mut whole = true;
        for signal in polled.signals {
            whole &= !matches!(
                signal,
                SlackSignal::PollAuthFailed(_) | SlackSignal::PollUnreachable
            );
            let c = self.shared.commit(&Command::IngestSlack(signal), None);
            self.after_ingest(&c);
        }
        self.shared.status().slack = if whole {
            LinkState::Ok
        } else {
            LinkState::Failing("unreachable".into())
        };
        if whole {
            let _ = self
                .shared
                .store()
                .set_meta(META_SLACK_POLLED, &started.millis().to_string());
        }
    }

    fn after_ingest(&self, c: &Committed) {
        if let Committed::Saved(events) = c
            && !events.is_empty()
        {
            let _ = self.jobs.send(Job::Outbox);
        }
    }

    // ----- the outbox and requests

    fn outbox(&mut self) {
        let rows = match self.shared.store().pending_events() {
            Ok(rows) => rows,
            Err(e) => {
                eprintln!("kuvert: store: {e}");
                return;
            }
        };
        for row in rows {
            if !self.in_flight.insert(row.seq) {
                continue;
            }
            let task = Task::of(self);
            let jobs = self.jobs.clone();
            let shared = self.shared.clone();
            tokio::spawn(async move {
                match row.event {
                    QueueEvent::ItemIngested(id) => task.propose(id).await,
                    QueueEvent::ActionFinalized { entry_id, .. } => {
                        task.reply(entry_id, true).await
                    }
                    QueueEvent::SourceReconnected(Source::Linear) => {
                        let _ = task.jobs.send(Job::PollLinear);
                    }
                    QueueEvent::SourceReconnected(Source::Hermes) => {
                        let _ = task.jobs.send(Job::Reconcile);
                    }
                    QueueEvent::SourceReconnected(Source::Slack) => {
                        let _ = task.jobs.send(Job::PollSlack);
                    }
                    QueueEvent::SourceReconnected(
                        Source::GitHub | Source::Gmail | Source::ClaudeCode,
                    ) => {}
                }
                if let Err(e) = shared.store().mark_done(row.seq) {
                    eprintln!("kuvert: store: {e}");
                }
                let _ = jobs.send(Job::Finished(row.seq));
            });
        }
    }

    fn request(&mut self, request: Request) {
        let task = Task::of(self);
        tokio::spawn(async move {
            match request {
                Request::Propose(id) => task.propose(id).await,
                Request::Remake(command) => task.remake(command).await,
                Request::Reply(entry) => task.reply(entry, false).await,
                Request::Reconnect(source) => task.reconnect(source).await,
            }
        });
    }
}

/// What a spawned piece of work needs.
struct Task {
    shared: Arc<Shared>,
    jobs: mpsc::UnboundedSender<Job>,
    claude: Option<kuvert_claude::Client>,
    linear: Option<kuvert_linear::Client>,
    slack: Option<kuvert_slack::Client>,
    link: Option<Arc<tokio::sync::Mutex<Link>>>,
    offline: bool,
}

impl Task {
    fn of(w: &Worker) -> Task {
        let offline = w.offline();
        Task {
            shared: w.shared.clone(),
            jobs: w.jobs.clone(),
            claude: if offline { None } else { w.claude() },
            linear: if offline { None } else { w.linear_client() },
            slack: if offline { None } else { w.slack_client() },
            link: w.link.clone(),
            offline,
        }
    }

    fn saved(&self, c: &Committed) {
        if let Committed::Saved(events) = c
            && !events.is_empty()
        {
            let _ = self.jobs.send(Job::Outbox);
        }
    }

    /// propose-action: decide (store lock) → ask Claude (no lock) → record (store lock).
    async fn propose(&self, id: ItemId) {
        if self.offline {
            return;
        }
        let request = match self.shared.load().map(|db| prepare_proposal(&db, &id)) {
            Some(Ok(r)) => r,
            Some(Err(_)) | None => return,
        };
        self.shared.status().proposing.insert(id.clone());
        self.shared.bump();
        let answer = claude::ask(self.claude.as_ref(), &request).await;
        self.note_claude(&answer);
        let c = self
            .shared
            .commit(&Command::Propose(id.clone(), answer), None);
        self.shared.status().proposing.remove(&id);
        self.shared.bump();
        self.saved(&c);
    }

    async fn remake(&self, command: kuvert_core::domain::remake_proposal::RemakeProposalCommand) {
        let id = command.item_id.clone();
        let request = match self.shared.load().map(|db| prepare_remake(&db, &command)) {
            Some(Ok(r)) => r,
            Some(Err(_)) | None => return,
        };
        {
            let mut st = self.shared.status();
            st.proposing.insert(id.clone());
            st.remake_failed.remove(&id);
        }
        self.shared.bump();
        let answer = if self.offline {
            ClaudeAnswer::ClaudeUnavailable
        } else {
            claude::ask(self.claude.as_ref(), &request).await
        };
        self.note_claude(&answer);
        let c = self.shared.commit(&Command::Remake(command, answer), None);
        {
            let mut st = self.shared.status();
            st.proposing.remove(&id);
            if matches!(c, Committed::Rejected(_)) {
                st.remake_failed.insert(id);
            }
        }
        self.shared.bump();
    }

    fn note_claude(&self, answer: &ClaudeAnswer) {
        let mut st = self.shared.status();
        if st.claude == LinkState::NoKey {
            return;
        }
        st.claude = match answer {
            ClaudeAnswer::ClaudeUnavailable => LinkState::Failing("unavailable".into()),
            ClaudeAnswer::ClaudeGarbled | ClaudeAnswer::ClaudeSuggests(_) => LinkState::Ok,
        };
    }

    /// apply-to-source: decide and claim (one transaction) → send (no lock) → record (lock).
    /// B8: when `auto`, a failed send is tried once more after [`RESEND_AFTER`]; after that the
    /// person retries. C5: a Slack send whose answer was lost is checked after
    /// [`Config::slack_check_after`]; when no post of mine is found it is sent once more.
    async fn reply(&self, entry: EntryId, auto: bool) {
        let mut resends = 1u8;
        loop {
            match self.reply_once(entry).await {
                Sent::Done | Sent::CheckFailed => return,
                Sent::Failed(wait) => {
                    if !auto || resends == 0 {
                        return;
                    }
                    resends -= 1;
                    tokio::time::sleep(wait.unwrap_or(RESEND_AFTER).max(RESEND_AFTER)).await;
                }
                Sent::Unknown => tokio::time::sleep(self.shared.config.slack_check_after).await,
                Sent::NotFound => {
                    if resends == 0 {
                        return;
                    }
                    resends -= 1;
                }
            }
        }
    }

    async fn reply_once(&self, entry: EntryId) -> Sent {
        let Some((begun, _claim)) = self.shared.begin_reply(entry) else {
            return Sent::Done;
        };
        match begun {
            Begun::Hermes(request) => {
                let answer = match &self.link {
                    Some(link) if !self.offline => link.lock().await.send(&request).await,
                    Some(_) | None => HermesAnswer::HermesUnreachable,
                };
                let c = self
                    .shared
                    .commit(&Command::RecordReply(request, answer), None);
                self.saved(&c);
                match answer {
                    HermesAnswer::HermesUnreachable => Sent::Failed(None),
                    HermesAnswer::HermesAccepted | HermesAnswer::HermesAlreadyResolved => {
                        Sent::Done
                    }
                }
            }
            Begun::SlackSend(request) => {
                let (answer, wait) = match &self.slack {
                    Some(client) => slack::send(client, &request).await,
                    None => (SlackAnswer::SlackNotPosted, None),
                };
                let sent = match &answer {
                    SlackAnswer::SlackPosted
                    | SlackAnswer::SlackTargetGone
                    | SlackAnswer::SlackAuthRejected(_) => Sent::Done,
                    SlackAnswer::SlackNotPosted => Sent::Failed(wait),
                    SlackAnswer::SlackOutcomeUnknown => Sent::Unknown,
                };
                let c = self
                    .shared
                    .commit(&Command::RecordSlackReply(request, answer), None);
                self.saved(&c);
                sent
            }
            Begun::SlackCheck(request) => {
                let found = match (&self.slack, self.shared.load()) {
                    (Some(client), Some(db)) => {
                        let me = db.slack_account().map(|a| a.user_id.clone());
                        let since = db.entry(request.entry_id()).map(|e| e.at());
                        match (me, since) {
                            (Some(me), Some(since)) => {
                                slack::find_my_post(client, &request, &me, since).await
                            }
                            (None, _) | (_, None) => None,
                        }
                    }
                    (None, _) | (_, None) => None,
                };
                let Some(check) = found else {
                    return Sent::CheckFailed;
                };
                let c = self
                    .shared
                    .commit(&Command::RecordSlackCheck(request, check), None);
                self.saved(&c);
                match check {
                    SlackCheck::FoundMine => Sent::Done,
                    SlackCheck::NotFoundMine => Sent::NotFound,
                }
            }
        }
    }

    /// reconnect-source: check the key (no lock) → record.
    async fn reconnect(&self, source: Source) {
        let result = match source {
            Source::Linear => match &self.linear {
                Some(client) => match linear::fetch(client, None).await {
                    LinearPage::Fetched(_) => ReauthResult::ReauthSucceeded,
                    LinearPage::Unauthorized | LinearPage::Unreachable => {
                        ReauthResult::ReauthRejected
                    }
                },
                None => ReauthResult::ReauthRejected,
            },
            Source::Hermes => match &self.link {
                Some(link) if link.lock().await.open(now()).await.is_ok() => {
                    ReauthResult::ReauthSucceeded
                }
                Some(_) | None => ReauthResult::ReauthRejected,
            },
            Source::Slack => match &self.slack {
                Some(client) => match client.auth_test().await {
                    Ok(info) => {
                        let user_name = match client.user(&info.user_id).await {
                            Ok(u) => u.display_name.or(u.real_name).unwrap_or(u.name),
                            Err(_) => info.user_id.clone(),
                        };
                        ReauthResult::SlackTokenOf(SlackAccount {
                            team_id: info.team_id,
                            user_id: info.user_id,
                            team_name: info.team,
                            user_name,
                        })
                    }
                    Err(_) => ReauthResult::ReauthRejected,
                },
                None => ReauthResult::ReauthRejected,
            },
            Source::GitHub | Source::Gmail | Source::ClaudeCode => ReauthResult::ReauthRejected,
        };
        let c = self
            .shared
            .commit(&Command::Reconnect(source, result), None);
        self.saved(&c);
    }
}
