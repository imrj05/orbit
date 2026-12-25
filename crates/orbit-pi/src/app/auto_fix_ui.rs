//! Auto-fix for pull requests: notice a push, offer it, watch what was turned
//! on, hand each problem to its chat's agent, and draw all of that.
//!
//! What to do about a pull request is decided in [`crate::auto_fix`]; this
//! reads GitHub off the UI thread, and reaches a chat whether it is on screen,
//! parked or closed.

use std::sync::{Arc, Mutex};

use super::remote_ui::LocalPi;
use super::*;
use crate::auto_fix::{self, Pause, Problem, Snapshot, Step, Store, Watch};
use crate::gh::{self, GhPull};
use crate::git::Push;
use crate::theme::tokens::{DynamicSpacing, IconSize, TextSize};
use crate::toast::ToastKind;
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::prelude::*;
use crate::ui::switch::switch;

/// Between readings while checks run or something just changed, and otherwise.
const FAST: Duration = Duration::from_secs(60);
const SLOW: Duration = Duration::from_secs(5 * 60);
/// GitHub needs a moment to start the checks of a push.
const AFTER_PUSH: Duration = Duration::from_secs(20);
/// How long after a change readings stay fast.
const RECENT: Duration = Duration::from_secs(10 * 60);
/// Checks that have not moved for this long are not waited for.
const STUCK: Duration = Duration::from_secs(30 * 60);
/// Clean for this long, earlier tries no longer count. Not at once: a bot
/// that comments on every push would then never run into the limit.
const CLEAN: Duration = Duration::from_secs(30 * 60);
/// How often a pushed branch is asked for a pull request, a minute apart: it
/// is usually opened right after the push.
const LOOKUPS: u32 = 10;
/// A session has this long to load in the background.
const WAKE_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) struct AutoFix {
    pub(super) store: Store,
    /// Counts changes to `store`, so a reading of the file from before one
    /// does not undo it.
    edits: u64,
    /// Only pushes made since are news.
    started: u64,
    /// The last push seen of each branch.
    pushes: HashMap<(PathBuf, String), String>,
    lookups: Vec<Lookup>,
    /// By workspace.
    offers: HashMap<PathBuf, Offer>,
    /// By the pull request's URL, for the ones that are on.
    checks: HashMap<String, Check>,
    writers: Writers,
}

/// Who can push where, kept for an hour.
type Writers = Arc<Mutex<HashMap<String, (Instant, bool)>>>;

struct Lookup {
    workspace: PathBuf,
    branch: String,
    left: u32,
    next: Instant,
    reading: bool,
}

struct Offer {
    url: String,
    number: u64,
    branch: String,
}

struct Check {
    next: Instant,
    reading: bool,
    seen: Option<Snapshot>,
    changed: Instant,
    clean: Option<Instant>,
    /// Conversations left out because only bots take part.
    bots: usize,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Reading,
    Unreadable,
    Checks { failing: bool },
    Clean,
    NoPush,
    /// An agent is working in this folder, or the chat is not ready.
    Busy,
    OtherBranch,
    NoFolder,
    /// Logs are read and the chat's agent is started.
    Preparing,
    Fixing,
}

/// What one reading found.
pub(super) struct Reading {
    pub(super) now: Snapshot,
    pub(super) bots: usize,
    pub(super) base: String,
    /// What is checked out in the workspace; `None` when it is gone.
    pub(super) branch: Option<String>,
    pub(super) session_exists: bool,
    /// The store's file, which another Orbit may have changed.
    pub(super) saved: Option<Store>,
}

/// A prompt ready to send.
struct Prepared {
    text: String,
    claimed: bool,
    woken: Option<Woken>,
}

/// A closed chat's agent, started for this.
pub(super) struct Woken {
    pub(super) pi: LocalPi,
    pub(super) messages: Option<Value>,
    pub(super) mcp_stamp: u64,
}

impl AutoFix {
    pub(super) fn load() -> Self {
        Self {
            store: auto_fix::load(&auto_fix::store_path()),
            edits: 0,
            started: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
            pushes: HashMap::new(),
            lookups: Vec::new(),
            offers: HashMap::new(),
            checks: HashMap::new(),
            writers: Writers::default(),
        }
    }

    #[cfg(all(test, unix))]
    pub(super) fn state(&self, url: &str) -> Option<State> {
        self.checks.get(url).map(|check| check.state)
    }

    fn watching(&self, url: &str) -> Option<&Watch> {
        self.store
            .pulls
            .get(url)
            .filter(|watch| watch.on && watch.paused.is_none())
    }
}

impl Check {
    fn new(now: Instant) -> Self {
        Self {
            next: now,
            reading: false,
            seen: None,
            changed: now,
            clean: None,
            bots: 0,
            state: State::Reading,
        }
    }

    /// Read again `after` a push or a fix, as if something had just changed.
    fn expect_news(&mut self, after: Duration) {
        self.changed = Instant::now();
        self.next = self.changed + after;
    }
}

impl OrbitApp {
    /// Heartbeat: notice finished fixes, and start the readings that are due.
    pub(super) fn tick_auto_fix(&mut self, cx: &mut Context<Self>) {
        if self.auto_fix.store.pulls.is_empty() && self.auto_fix.lookups.is_empty() {
            return;
        }
        let now = Instant::now();
        let watched: Vec<(String, Watch)> = self
            .auto_fix
            .store
            .pulls
            .iter()
            .filter(|(_, watch)| watch.on && watch.paused.is_none())
            .map(|(url, watch)| (url.clone(), watch.clone()))
            .collect();
        for (url, watch) in watched {
            let check = self
                .auto_fix
                .checks
                .entry(url.clone())
                .or_insert_with(|| Check::new(now));
            match check.state {
                State::Fixing => {
                    self.settle_auto_fix(&url, &watch, cx);
                    continue;
                }
                State::Preparing => continue,
                State::Busy if !check.reading && check.next > now => {
                    if !self.auto_fix_blocked(&watch) {
                        self.read_auto_fix(url, watch, cx);
                    }
                    continue;
                }
                _ => {}
            }
            if !check.reading && check.next <= now {
                self.read_auto_fix(url, watch, cx);
            }
        }
        self.look_up_pushed_pulls(now, cx);
    }

    /// Change the choices here and in the file.
    fn edit_auto_fix(&mut self, edit: impl Fn(&mut Store) + Send + 'static) {
        edit(&mut self.auto_fix.store);
        self.auto_fix.edits += 1;
        // A test never writes the real file.
        if cfg!(test) {
            return;
        }
        crate::small_store::run(move || {
            let saved = crate::small_store::update::<Store>(&auto_fix::store_path(), |store| {
                edit(store);
                true
            });
            if let Err(error) = saved {
                eprintln!("orbit: could not save auto-fix.json: {error}");
            }
        });
    }

    // ── Pushes ──────────────────────────────────────────────────────────

    /// The branch status was read: `push` is the newest one of `branch`.
    pub(super) fn note_push(&mut self, workspace: PathBuf, branch: String, push: Push) {
        if self.remote.is_some() || push.at < self.auto_fix.started {
            return;
        }
        let seen = self
            .auto_fix
            .pushes
            .insert((workspace.clone(), branch.clone()), push.commit.clone());
        if seen.as_ref() == Some(&push.commit) {
            return;
        }
        let mut known = false;
        for (url, watch) in &self.auto_fix.store.pulls {
            if watch.workspace == workspace && watch.branch == branch {
                known |= watch.on;
                if let Some(check) = self.auto_fix.checks.get_mut(url) {
                    check.expect_news(AFTER_PUSH);
                }
            }
        }
        if known || !self.auto_fix.store.offer || !self.git_activity_store.github_checks {
            return;
        }
        self.auto_fix
            .lookups
            .retain(|lookup| lookup.workspace != workspace || lookup.branch != branch);
        self.auto_fix.lookups.push(Lookup {
            workspace,
            branch,
            left: LOOKUPS,
            next: Instant::now(),
            reading: false,
        });
    }

    fn look_up_pushed_pulls(&mut self, now: Instant, cx: &mut Context<Self>) {
        // Tests must not start `gh` on the developer's account.
        if cfg!(test) {
            return;
        }
        for lookup in &mut self.auto_fix.lookups {
            if lookup.reading || lookup.next > now {
                continue;
            }
            lookup.reading = true;
            lookup.left -= 1;
            let (workspace, branch) = (lookup.workspace.clone(), lookup.branch.clone());
            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_spawn({
                        let (workspace, branch) = (workspace.clone(), branch.clone());
                        async move {
                            // `gh` answers for the branch checked out now.
                            if crate::git::current_branch(&workspace) != Some(branch) {
                                return None;
                            }
                            gh::pull_for_branch(&workspace).ok().flatten()
                        }
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.pushed_pull_read(workspace, branch, found, cx)
                });
            })
            .detach();
        }
    }

    /// `gh` answered for a pushed branch: offer its open pull request, once.
    pub(super) fn pushed_pull_read(
        &mut self,
        workspace: PathBuf,
        branch: String,
        found: Option<GhPull>,
        cx: &mut Context<Self>,
    ) {
        let lookups = &mut self.auto_fix.lookups;
        let Some(at) = lookups
            .iter()
            .position(|lookup| lookup.workspace == workspace && lookup.branch == branch)
        else {
            return;
        };
        // An old pull request of the branch may be closed, and a new one on
        // its way.
        let Some(pull) = found.filter(GhPull::is_open) else {
            lookups[at].reading = false;
            lookups[at].next = Instant::now() + FAST;
            if lookups[at].left == 0 {
                lookups.remove(at);
            }
            return;
        };
        lookups.remove(at);
        if gh::url_repo_slug(&pull.url).is_none()
            || self.auto_fix.store.pulls.contains_key(&pull.url)
        {
            return;
        }
        self.auto_fix.offers.insert(
            workspace,
            Offer {
                url: pull.url,
                number: pull.number,
                branch,
            },
        );
        cx.notify();
    }

    // ── Turning it on and off ───────────────────────────────────────────

    /// The offer for what is on screen: this folder, branch and saved chat.
    fn auto_fix_offer(&self) -> Option<&Offer> {
        if self.remote.is_some() || self.current_session_path.is_none() {
            return None;
        }
        let branch = self.branch.as_ref()?;
        self.auto_fix
            .offers
            .get(self.current_workspace.as_ref()?)
            .filter(|offer| offer.branch == branch.name)
    }

    /// What a screen reader hears when the offer appears.
    pub(super) fn auto_fix_offer_spoken(&self) -> String {
        self.auto_fix_offer().map_or_else(String::new, |offer| {
            tr!("auto_fix.offer_title", number = offer.number)
        })
    }

    pub(super) fn set_auto_fix(&mut self, url: String, number: u64, on: bool, cx: &mut Context<Self>) {
        self.auto_fix.offers.retain(|_, offer| offer.url != url);
        self.auto_fix.checks.remove(&url);
        cx.notify();
        if !on {
            self.edit_auto_fix(move |store| {
                store.pulls.insert(
                    url.clone(),
                    Watch {
                        number,
                        ..Watch::default()
                    },
                );
            });
            return;
        }
        let (Some(session), Some(workspace), Some(branch)) = (
            self.current_session_path.clone(),
            self.current_workspace.clone(),
            self.branch.as_ref().map(|branch| branch.name.clone()),
        ) else {
            return;
        };
        // From the start: what was sent before is still broken, or it would
        // not be found again.
        let watch = Watch {
            on: true,
            number,
            branch,
            workspace,
            session,
            ..Watch::default()
        };
        self.edit_auto_fix(move |store| {
            store.pulls.insert(url.clone(), watch.clone());
        });
    }

    /// Settings: ask after a push.
    pub(super) fn toggle_auto_fix_offer(&mut self, cx: &mut Context<Self>) {
        let on = !self.auto_fix.store.offer;
        self.edit_auto_fix(move |store| store.offer = on);
        if !on {
            self.auto_fix.lookups.clear();
            self.auto_fix.offers.clear();
        }
        cx.notify();
    }

    /// Settings: act on comments from GitHub apps.
    pub(super) fn toggle_auto_fix_bots(&mut self, cx: &mut Context<Self>) {
        let on = !self.auto_fix.store.bots;
        self.edit_auto_fix(move |store| store.bots = on);
        for check in self.auto_fix.checks.values_mut() {
            check.next = Instant::now();
        }
        cx.notify();
    }

    fn pause_auto_fix(
        &mut self,
        url: &str,
        pause: Pause,
        detail: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(watch) = self.auto_fix.store.pulls.get(url).cloned() else {
            return;
        };
        self.auto_fix.checks.remove(url);
        let key = url.to_string();
        self.edit_auto_fix(move |store| {
            if let Some(watch) = store.pulls.get_mut(&key) {
                watch.paused = Some(pause);
            }
        });
        cx.notify();
        // The person who stopped it knows.
        if pause == Pause::Stopped {
            return;
        }
        let title = tr!("auto_fix.pull", number = watch.number);
        let body = [Some(paused_text(pause)), detail]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        self.post_notification(
            Some(&watch.session),
            Some(&title),
            &tr!("auto_fix.title"),
            &body,
            ToastKind::Warning,
            cx,
        );
    }

    // ── Reading GitHub ──────────────────────────────────────────────────

    fn read_auto_fix(&mut self, url: String, watch: Watch, cx: &mut Context<Self>) {
        // Tests must not start `gh` on the developer's account.
        if cfg!(test) {
            return;
        }
        if let Some(check) = self.auto_fix.checks.get_mut(&url) {
            check.reading = true;
        }
        let bots = self.auto_fix.store.bots;
        let edits = self.auto_fix.edits;
        let writers = self.auto_fix.writers.clone();
        cx.spawn(async move |this, cx| {
            let reading = cx
                .background_spawn({
                    let url = url.clone();
                    async move { read(&url, &watch, bots, &writers) }
                })
                .await;
            let _ = this.update(cx, |app, cx| app.apply_auto_fix(&url, reading, edits, cx));
        })
        .detach();
    }

    pub(super) fn apply_auto_fix(
        &mut self,
        url: &str,
        reading: Result<Reading, String>,
        edits: u64,
        cx: &mut Context<Self>,
    ) {
        let at = Instant::now();
        if let Some(check) = self.auto_fix.checks.get_mut(url) {
            check.reading = false;
        }
        if let Ok(Reading { saved: Some(saved), .. }) = &reading {
            if self.auto_fix.edits == edits {
                self.auto_fix.store = saved.clone();
            }
        }
        cx.notify();
        let Some(watch) = self.auto_fix.watching(url).cloned() else {
            self.auto_fix.checks.remove(url);
            return;
        };
        let Some(check) = self.auto_fix.checks.get_mut(url) else {
            return;
        };
        let reading = match reading {
            Ok(reading) => reading,
            Err(error) => {
                eprintln!("orbit: auto-fix could not read {url}: {error}");
                check.state = State::Unreadable;
                check.next = at + SLOW;
                return;
            }
        };
        let now = reading.now;
        if check.seen.as_ref() != Some(&now) {
            check.seen = Some(now.clone());
            check.changed = at;
        }
        check.bots = reading.bots;
        let unmoved = check.changed.elapsed();
        let waited = unmoved >= STUCK;
        let fast = unmoved < RECENT || now.pending && !waited;
        check.next = at + if fast { FAST } else { SLOW };
        let step = auto_fix::next(&watch, &now, waited);
        if step != Step::Clean {
            check.clean = None;
        }
        match step {
            Step::Finish => {
                self.auto_fix.checks.remove(url);
                let key = url.to_string();
                self.edit_auto_fix(move |store| {
                    store.pulls.remove(&key);
                });
                self.toast_info(if now.merged {
                    tr!("auto_fix.merged", number = watch.number)
                } else {
                    tr!("auto_fix.closed", number = watch.number)
                });
            }
            Step::Checks { failing } => check.state = State::Checks { failing },
            Step::NoPush => check.state = State::NoPush,
            Step::Clean => {
                check.state = State::Clean;
                let since = *check.clean.get_or_insert(at);
                if watch.tries > 0 && since.elapsed() >= CLEAN {
                    let key = url.to_string();
                    self.edit_auto_fix(move |store| {
                        if let Some(watch) = store.pulls.get_mut(&key) {
                            watch.tries = 0;
                        }
                    });
                }
            }
            Step::OutOfTries => self.pause_auto_fix(url, Pause::Tries, None, cx),
            Step::Fix(problems) => {
                if reading.branch.is_none() {
                    check.state = State::NoFolder;
                } else if reading.branch.as_ref() != Some(&watch.branch) {
                    check.state = State::OtherBranch;
                } else if !reading.session_exists {
                    let gone = tr!("auto_fix.no_chat");
                    self.pause_auto_fix(url, Pause::Failed, Some(gone), cx);
                } else if self.auto_fix_blocked(&watch) {
                    self.set_auto_fix_state(url, State::Busy);
                } else {
                    self.prepare_auto_fix(url, watch, reading.base, &now.head, problems, cx);
                }
            }
        }
    }

    fn set_auto_fix_state(&mut self, url: &str, state: State) {
        if let Some(check) = self.auto_fix.checks.get_mut(url) {
            check.state = state;
        }
    }

    // ── Reaching the chat ───────────────────────────────────────────────

    /// Whether an agent or a command is at work in the watch's folder, or its
    /// chat is on screen and cannot take a prompt. Any chat counts, not only
    /// the watch's own: two agents would edit the same files.
    fn auto_fix_blocked(&self, watch: &Watch) -> bool {
        let here = self.remote.is_none();
        let open = here && self.current_session_path.as_ref() == Some(&watch.session);
        if open
            && !(self.runtime_is_live()
                // Unknown until pi has loaded the session.
                && self.session_id.is_some()
                && !self.new_task_pending()
                && self.rewind_fork_id.is_none()
                && self.tree_move.is_none()
                && self.pending_regenerate.is_none())
        {
            return true;
        }
        let working = |status: SessionStatus| status.is_in_progress();
        let same_folder = here && self.current_workspace.as_ref() == Some(&watch.workspace);
        if (open || same_folder)
            && (self.is_running() || self.has_live_work() || working(self.execution.status()))
        {
            return true;
        }
        self.lives
            .iter()
            .map(|(path, parked)| (Some(path), parked))
            .chain(self.pending_parks.iter().map(|parked| (None, parked)))
            .any(|(path, parked)| {
                (path == Some(&watch.session) || parked.workspace.as_ref() == Some(&watch.workspace))
                    && (parked.has_live_work() || working(parked.execution.status()))
            })
    }

    /// Read the logs, take the problems, and start the chat's agent if it has
    /// none, all off the UI thread.
    fn prepare_auto_fix(
        &mut self,
        url: &str,
        watch: Watch,
        base: String,
        head: &str,
        problems: Vec<Problem>,
        cx: &mut Context<Self>,
    ) {
        let warm = self.current_session_path.as_ref() == Some(&watch.session)
            || self.lives.contains_key(&watch.session);
        let mcp_stamp = self.mcp.fingerprint_for(Some(&watch.workspace));
        let launch = if warm {
            None
        } else {
            // An undecided folder is not asked about from the background; its
            // agent starts without the project's own extensions.
            let trusted = self.local_project_trust_for(&watch.workspace).is_trusted();
            match self.prepare_local_pi(&watch.workspace, false, trusted) {
                Ok(launch) => Some(launch),
                Err(error) => {
                    self.pause_auto_fix(url, Pause::Failed, Some(format!("{error:#}")), cx);
                    return;
                }
            }
        };
        self.set_auto_fix_state(url, State::Preparing);
        let keys: Vec<String> = problems.iter().map(|problem| problem.key(head)).collect();
        let (url, head) = (url.to_string(), head.to_string());
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_spawn({
                    let (url, head, keys) = (url.clone(), head.clone(), keys.clone());
                    async move {
                        let logs = failed_logs(&watch.workspace, &problems);
                        let woken = match launch {
                            Some(launch) => {
                                let pi = launch().map_err(|error| format!("{error:#}"))?;
                                load_session(pi.client(), &watch.session)?;
                                Some(Woken {
                                    messages: sessions::read_messages_payload(&watch.session),
                                    pi,
                                    mcp_stamp,
                                })
                            }
                            None => None,
                        };
                        Ok(Prepared {
                            text: auto_fix::prompt(&url, &watch.branch, &base, &problems, &logs),
                            claimed: claim(url, head, keys),
                            woken,
                        })
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.send_auto_fix(&url, &head, keys, prepared, cx)
            });
        })
        .detach();
    }

    fn send_auto_fix(
        &mut self,
        url: &str,
        head: &str,
        keys: Vec<String>,
        prepared: Result<Prepared, String>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                // Turned off meanwhile, there is nothing to pause.
                if self.auto_fix.watching(url).is_some() {
                    self.pause_auto_fix(url, Pause::Failed, Some(error), cx);
                }
                return;
            }
        };
        if !prepared.claimed {
            // Another Orbit took it, or turned this off: its file says so.
            self.set_auto_fix_state(url, State::Reading);
            if let Some(check) = self.auto_fix.checks.get_mut(url) {
                check.next = Instant::now();
            }
            return;
        }
        // The file has it already.
        let taken = self.auto_fix.store.claim(url, head, &keys);
        self.auto_fix.edits += 1;
        let watch = self.auto_fix.watching(url).cloned();
        let sent = taken
            && watch.is_some_and(|watch| {
                !self.auto_fix_blocked(&watch)
                    && self.prompt_chat(&watch, prepared.text, prepared.woken, cx)
            });
        if sent {
            self.set_auto_fix_state(url, State::Fixing);
            return;
        }
        // The chat started something else, or this was turned off, while it
        // was prepared.
        if let Some(check) = self.auto_fix.checks.get_mut(url) {
            check.state = State::Reading;
            check.next = Instant::now() + FAST;
        }
        let key = url.to_string();
        self.edit_auto_fix(move |store| store.give_back(&key, &keys));
    }

    /// Send `text` to the watch's chat, wherever that is now.
    pub(super) fn prompt_chat(
        &mut self,
        watch: &Watch,
        text: String,
        woken: Option<Woken>,
        cx: &mut Context<Self>,
    ) -> bool {
        let body = CommandBody::Prompt {
            message: text.clone(),
            images: None,
            streaming_behavior: None,
        };
        if self.current_session_path.as_ref() == Some(&watch.session) {
            let Some(id) = self.send_tracked(body, "prompt") else {
                return false;
            };
            self.prompt_sent(id, &text, Vec::new(), cx);
            return true;
        }
        if !self.lives.contains_key(&watch.session) {
            let Some(woken) = woken else {
                return false;
            };
            let mut transcript = Transcript::new();
            if let Some(messages) = &woken.messages {
                transcript.load_from(messages);
            }
            let mut turns = crate::turn_review::TurnClock::default();
            turns.rebuild(&transcript.user_message_indices());
            let parked =
                woken.pi.into_parked(watch.workspace.clone(), transcript, turns, woken.mcp_stamp);
            self.park(watch.session.clone(), parked);
        }
        self.lives
            .get_mut(&watch.session)
            .is_some_and(|parked| parked.prompt(body, &text))
    }

    /// Whether the chat finished the fix it was sent, and how.
    fn settle_auto_fix(&mut self, url: &str, watch: &Watch, cx: &mut Context<Self>) {
        let status = if self.current_session_path.as_ref() == Some(&watch.session) {
            if self.is_running() {
                return;
            }
            self.execution.status()
        } else if let Some(parked) = self.lives.get(&watch.session) {
            parked.execution.status()
        } else {
            self.session_outcomes
                .get(&watch.session)
                .copied()
                .unwrap_or_default()
        };
        if status.is_in_progress() {
            return;
        }
        match status {
            SessionStatus::Stopped => self.pause_auto_fix(url, Pause::Stopped, None, cx),
            SessionStatus::Failed | SessionStatus::Disconnected => {
                self.pause_auto_fix(url, Pause::Failed, None, cx)
            }
            _ => {
                if let Some(check) = self.auto_fix.checks.get_mut(url) {
                    check.state = State::Reading;
                    check.expect_news(AFTER_PUSH);
                }
                cx.notify();
            }
        }
    }

    // ── Drawing ─────────────────────────────────────────────────────────

    /// The question above the composer after a push.
    pub(super) fn auto_fix_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let offer = self.auto_fix_offer()?;
        let theme = *theme::get(cx);
        let choice = |id: &'static str, variant: ButtonVariant, label: String, on: bool| {
            let (url, number) = (offer.url.clone(), offer.number);
            let this = cx.entity();
            Button::new(id, variant)
                .label(label)
                .on_click(&theme, move |_, _, cx| {
                    this.update(cx, |app, cx| app.set_auto_fix(url.clone(), number, on, cx));
                })
                .debug_selector(move || id.to_string())
        };
        Some(
            div()
                .id("auto-fix-card")
                .debug_selector(|| "auto-fix-card".into())
                .w_full()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base08.px(&theme))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(DynamicSpacing::Base12.px(&theme))
                .child(icon(
                    "icons/magic-wand.svg",
                    IconSize::Medium.px(&theme),
                    theme.text_secondary,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(theme.ui_px(220.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(TextSize::Default.px(&theme))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(tr!("auto_fix.offer_title", number = offer.number)),
                        )
                        .child(
                            div()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(tr!("auto_fix.offer_body")),
                        ),
                )
                .child(
                    div()
                        .ml_auto()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base06.px(&theme))
                        .child(choice(
                            "auto-fix-not-now",
                            ButtonVariant::Ghost,
                            tr!("auto_fix.not_now"),
                            false,
                        ))
                        .child(choice(
                            "auto-fix-turn-on",
                            ButtonVariant::Primary,
                            tr!("auto_fix.turn_on"),
                            true,
                        )),
                )
                .into_any_element(),
        )
    }

    /// Session details, under the pull request: the switch, and what Auto-fix
    /// is doing.
    pub(super) fn auto_fix_row(
        &self,
        pull: &GhPull,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !pull.is_open() || self.current_session_path.is_none() {
            return None;
        }
        gh::url_repo_slug(&pull.url)?;
        let on = self.auto_fix.watching(&pull.url).is_some();
        let (status, tip) = self.auto_fix_status(&pull.url);
        let (url, number) = (pull.url.clone(), pull.number);
        let this = cx.entity();
        let name = tr!("auto_fix.title");
        Some(
            Self::details_line("sess-auto-fix", "icons/magic-wand.svg", theme)
                .debug_selector(|| "sess-auto-fix".into())
                .tip(tip)
                .child(Self::details_pair(name.clone(), status, theme))
                .child(switch("sess-auto-fix-switch", name, on, &theme, move |_, cx| {
                    this.update(cx, |app, cx| app.set_auto_fix(url.clone(), number, !on, cx));
                }))
                .into_any_element(),
        )
    }

    /// What Auto-fix is doing about a pull request, short and in full.
    fn auto_fix_status(&self, url: &str) -> (Option<String>, String) {
        let about = tr!("auto_fix.offer_body");
        let Some(watch) = self.auto_fix.store.pulls.get(url).filter(|watch| watch.on) else {
            return (None, about);
        };
        if let Some(pause) = watch.paused {
            let hint = format!("{}\n{}", paused_text(pause), tr!("auto_fix.paused_hint"));
            return (Some(tr!("auto_fix.paused")), hint);
        }
        let check = self.auto_fix.checks.get(url);
        let status = match check.map_or(State::Reading, |check| check.state) {
            State::Reading => tr!("auto_fix.reading"),
            State::Unreadable => tr!("auto_fix.unreadable"),
            State::Checks { failing: false } => tr!("auto_fix.checks"),
            State::Checks { failing: true } => tr!("auto_fix.failing"),
            State::Clean => tr!("auto_fix.watching"),
            State::NoPush => tr!("auto_fix.no_push"),
            State::Busy => tr!("auto_fix.busy"),
            State::OtherBranch => tr!("auto_fix.other_branch", branch = watch.branch),
            State::NoFolder => tr!("auto_fix.no_folder"),
            State::Preparing | State::Fixing => tr!(
                "auto_fix.fixing",
                count = watch.tries.max(1),
                max = auto_fix::MAX_TRIES
            ),
        };
        let mut facts = vec![status.clone()];
        if self.current_session_path.as_ref() != Some(&watch.session) {
            let title = self.sessions.iter().find(|session| session.path == watch.session);
            facts.extend(title.map(|session| tr!("auto_fix.chat", name = session.title)));
        }
        facts.extend(
            check
                .filter(|check| check.bots > 0)
                .map(|check| tr!("auto_fix.bots_skipped", count = check.bots)),
        );
        if facts.len() == 1 {
            facts.push(about);
        }
        (Some(status), facts.join("\n"))
    }

    pub(super) fn auto_fix_settings(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
    ) -> Vec<AnyElement> {
        vec![
            self.setting_row(
                theme,
                &tr!("settings.auto_fix_offer"),
                Some(&tr!("settings.auto_fix_offer_description")),
                None,
                Some(self.settings_toggle(
                    "auto-fix-offer-toggle",
                    tr!("settings.auto_fix_offer"),
                    self.auto_fix.store.offer,
                    theme,
                    this.clone(),
                    Self::toggle_auto_fix_offer,
                )),
            ),
            self.setting_row(
                theme,
                &tr!("settings.auto_fix_bots"),
                Some(&tr!("settings.auto_fix_bots_description")),
                None,
                Some(self.settings_toggle(
                    "auto-fix-bots-toggle",
                    tr!("settings.auto_fix_bots"),
                    self.auto_fix.store.bots,
                    theme,
                    this,
                    Self::toggle_auto_fix_bots,
                )),
            ),
        ]
    }
}

impl ParkedSession {
    /// Start a run with `text` while the session stays in the background.
    fn prompt(&mut self, body: CommandBody, text: &str) -> bool {
        let Ok((id, _)) = self.client.send(body) else {
            return false;
        };
        let opened = self.turns.begin(self.transcript.message_count());
        self.busy = true;
        self.execution.start();
        self.execution.prompt_id = Some(id);
        self.transcript.expect_reply();
        if !self.transcript.append_user_message(text, Vec::new()) && opened {
            self.turns.cancel_begin();
            self.turns.open = true;
        }
        self.transcript.set_review_turn_open(true);
        true
    }
}

fn paused_text(pause: Pause) -> String {
    match pause {
        Pause::Tries => tr!("auto_fix.paused_tries", count = auto_fix::MAX_TRIES),
        Pause::Stopped => tr!("auto_fix.paused_stopped"),
        Pause::Failed => tr!("auto_fix.paused_failed"),
    }
}

fn read(url: &str, watch: &Watch, bots: bool, writers: &Writers) -> Result<Reading, String> {
    const KEPT: Duration = Duration::from_secs(60 * 60);
    let (owner, name) = gh::url_repo_slug(url).ok_or("not a github.com pull request")?;
    let pull = gh::pull_at(url)?;
    let threads = if pull.is_open() {
        gh::review_feedback(url, |login| {
            let key = format!("{owner}/{name}/{login}");
            let mut writers = writers.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match writers.get(&key) {
                Some((at, known)) if at.elapsed() < KEPT => *known,
                _ => {
                    let known = gh::can_write(&owner, &name, login);
                    writers.insert(key, (Instant::now(), known));
                    known
                }
            }
        })?
    } else {
        Vec::new()
    };
    let (comments, left_out) = auto_fix::comments(&threads, bots);
    // Asked for on the store's own thread, so this window's edits are in it.
    let saved = crate::small_store::ask(|| {
        crate::small_store::read::<Store>(&auto_fix::store_path())
    });
    Ok(Reading {
        now: Snapshot::new(&pull, comments),
        bots: left_out,
        base: pull.base_ref,
        branch: watch
            .workspace
            .is_dir()
            .then(|| crate::git::current_branch(&watch.workspace).unwrap_or_default()),
        session_exists: watch.session.is_file(),
        saved: saved.recv().ok(),
    })
}

/// The failed checks' logs that GitHub has.
fn failed_logs(workspace: &Path, problems: &[Problem]) -> Vec<(String, String)> {
    problems
        .iter()
        .filter_map(|problem| match problem {
            Problem::Check { name, link } => Some((name, gh::actions_ids(link)?)),
            _ => None,
        })
        .take(auto_fix::MAX_LOGS)
        .filter_map(|(name, (run, job))| {
            let log = gh::failed_log(workspace, run, job, auto_fix::LOG_BYTES).ok()?;
            (!log.trim().is_empty()).then(|| (name.clone(), log))
        })
        .collect()
}

/// Take the problems in the file, where another Orbit would see it.
fn claim(url: String, head: String, keys: Vec<String>) -> bool {
    if cfg!(test) {
        return true;
    }
    crate::small_store::ask(move || {
        let mut taken = false;
        let saved = crate::small_store::update::<Store>(&auto_fix::store_path(), |store| {
            taken = store.claim(&url, &head, &keys);
            taken
        });
        saved.is_ok() && taken
    })
    .recv()
    .unwrap_or(false)
}

/// Point a fresh pi at a session and wait until it is there: a prompt sent
/// before that would start another chat.
pub(super) fn load_session(client: &PiClient, session: &Path) -> Result<(), String> {
    let body = CommandBody::SwitchSession {
        session_path: session.to_string_lossy().into_owned(),
    };
    match client.send_blocking(body, WAKE_TIMEOUT) {
        Ok(Event::Response { success: true, data, .. })
            if data.as_ref().and_then(|data| data["cancelled"].as_bool()) != Some(true) =>
        {
            Ok(())
        }
        Ok(Event::Response { error: Some(error), .. }) => Err(error),
        Ok(_) => Err(tr!("auto_fix.no_chat")),
        Err(error) => Err(format!("{error:#}")),
    }
}
