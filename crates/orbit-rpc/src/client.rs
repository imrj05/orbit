//! Process lifecycle + JSONL transport for the pi CLI RPC protocol.
//!
//! One `PiClient` owns one `pi --mode rpc` child process:
//! - a **writer thread** drains queued commands onto stdin (JSON lines)
//! - a **reader thread** parses stdout lines into [`Event`]s, forwarding them
//!   to the shared event stream and routing `response` events by `id` to the
//!   `Receiver` each `send_command` returns
//! - a **stderr drain thread** keeps a capped ring of recent stderr lines so a
//!   chatty child can never block on a full pipe
//!
//! The protocol mandates strict LF framing; we use `read_until(b'\n')` on the
//! byte level so U+2028/U+2029 inside JSON strings are never treated as line
//! breaks (`std::io::BufRead::lines` is safe too, but byte-exact is explicit).

use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{anyhow, bail, Context as _, Result};
use serde_json::{json, Value};

use crate::types::{CommandBody, Event};

/// Environment override for the pi binary (default: `pi` on PATH).
pub const PI_BIN_ENV: &str = "PI_BIN";
/// Environment override for the pi *package root* — the directory holding
/// pi's `package.json`. The RPC patcher sets it so its bundled `apply.mjs`
/// scripts skip their own layout-dependent search.
pub const PI_PACKAGE_ROOT_ENV: &str = "PI_PACKAGE_ROOT";
/// The npm package name that identifies a pi install, and the directory it
/// occupies under `node_modules`.
const PI_PACKAGE_NAME: &str = "@earendil-works/pi-coding-agent";
/// Cap on retained stderr lines (dropped oldest first).
const STDERR_RING_CAP: usize = 200;

/// Absolute install locations probed for `pi` when it isn't on `PATH`. `pi` is
/// a Node script installed via Homebrew, so the launcher and `node` both live
/// under these `bin` dirs. A bundled `.app` is launched with a minimal PATH
/// (`/usr/bin:/bin:/usr/sbin:/sbin`), so we probe these to keep packaged
/// builds working without the user exporting anything.
const PI_SEARCH_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/opt/local/bin",
    "/usr/bin",
    "/bin",
];
/// Home-relative install dirs probed for `pi` when it isn't on `PATH` or in
/// [`PI_SEARCH_DIRS`]. `pi` ships via npm/pnpm/bun-style installs that put the
/// shim under the user's home (e.g. `~/.local/bin/pi`), which a bundled `.app`
/// never sees on its minimal PATH. Mirrors the onboarding dependency probe.
const HOME_SEARCH_DIRS: &[&str] = &[
    ".local/bin",
    ".volta/bin",
    ".local/share/mise/shims",
    ".asdf/shims",
    "Library/pnpm/bin",
    ".bun/bin",
    ".npm-global/bin",
    // pi's own shim dir; a launcher installed there is on the shell PATH but
    // not a bundled app's.
    ".pi/agent/bin",
    ".yarn/bin",
];
/// Dirs prepended to the child's PATH so `node` (and `pi`) resolve from a
/// bundled app launch.
const PATH_EXTRA_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"];

/// The pi launcher names to probe, most specific first.
///
/// Windows npm installs expose `pi` as a `.cmd`/`.ps1` shim, never a real
/// `pi.exe`, so probing only `pi.exe` can never find a standard npm install.
/// Rust's `Command` runs `.cmd`/`.bat` through the command interpreter itself,
/// so the shim is spawned directly.
#[cfg(windows)]
const PI_BIN_NAMES: &[&str] = &["pi.exe", "pi.cmd", "pi.bat", "pi.ps1"];
#[cfg(not(windows))]
const PI_BIN_NAMES: &[&str] = &["pi"];

pub struct PiClient {
    child: Child,
    subagent_status_token: String,
    commands_tx: Sender<Outgoing>,
    events_rx: Receiver<Event>,
    pending: Arc<Mutex<HashMap<String, Sender<Event>>>>,
    stderr_ring: Arc<Mutex<VecDeque<String>>>,
    next_id: std::sync::atomic::AtomicU64,
    /// False once the writer thread has given up on stdin. The child can still
    /// be running, so `try_wait` alone reads as alive forever: commands queue
    /// onto a stdin nobody will ever drain, and the app looks live but deaf
    /// (issue #76).
    writer_alive: Arc<AtomicBool>,
    /// Present only for the supervisor envelope transport. Direct pi and
    /// direct SSH clients keep the raw JSONL path and report `None`.
    supervisor_state: Option<Arc<SupervisorTransportState>>,
    /// The supervised transport's own event sender, kept so a start step that
    /// runs beside the bridge can fail it ([`StartFailure`]).
    supervisor_events: Option<Sender<Event>>,
}

/// Fails a supervised bridge from outside it: a host start step (install,
/// launch) running in the background while the bridge waits for the
/// supervisor reports its error as `SupervisorError { code: "start_failed" }`.
#[derive(Clone)]
pub struct StartFailure(Sender<Event>);

impl StartFailure {
    pub const CODE: &'static str = "start_failed";

    pub fn fail(&self, message: String) {
        let _ = self.0.send(Event::SupervisorError {
            code: Self::CODE.to_owned(),
            message,
        });
    }
}

/// Identity and replay cursor for attaching to one durable supervisor run.
#[derive(Debug, Clone)]
pub struct SupervisorAttach {
    pub run_id: String,
    pub workspace: PathBuf,
    /// Project-trust decision made by the caller for this run.
    pub trust: bool,
    /// Last supervisor event sequence already applied; zero asks for all
    /// retained events.
    pub last_seq: u64,
}

impl SupervisorAttach {
    fn trust_wire(&self) -> &'static str {
        if self.trust {
            "trusted"
        } else {
            "untrusted"
        }
    }
}

/// Live state of a supervised transport, updated by its reader thread.
#[derive(Debug)]
pub struct SupervisorTransportState {
    last_seq: AtomicU64,
    session_id: Mutex<Option<String>>,
    child_exited: AtomicBool,
    disconnected: AtomicBool,
    pub run_id: String,
}

impl SupervisorTransportState {
    pub fn last_seq(&self) -> u64 {
        self.last_seq.load(Ordering::Acquire)
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn session_id(&self) -> Option<String> {
        self.session_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }

    pub fn child_exited(&self) -> bool {
        self.child_exited.load(Ordering::Acquire)
    }
}

/// Point-in-time view of a supervised transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupervisorTransportStateSnapshot {
    pub run_id: String,
    pub last_seq: u64,
    pub session_id: Option<String>,
    pub disconnected: bool,
    pub child_exited: bool,
}

/// A cut of the live pi session at the get_messages response. Events after
/// this boundary remain queued on the new bridge for the normal event loop.
#[derive(Debug)]
pub struct RecoveredSession {
    pub state: Value,
    pub messages: Value,
    pub turn: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryFailure {
    Transport,
    Refused,
}

struct Outgoing {
    wire: String,
    /// Stable dedupe key used only by the supervisor envelope transport.
    key: String,
    /// Supervisor-only control envelope (detach/stop). Direct pi never sees it.
    control: Option<Control>,
}

struct Control {
    wire: String,
    flushed: std::sync::mpsc::SyncSender<()>,
}

impl PiClient {
    /// Spawn `pi --mode rpc` rooted at `workspace_dir`.
    ///
    /// `session_dir: None` uses pi's default storage (`~/.pi/agent/sessions/`)
    /// so sessions created here are the same ones the CLI sees. Pass an
    /// explicit dir to isolate (tests, throwaway demos).
    pub fn spawn(workspace_dir: &Path, session_dir: Option<&Path>) -> Result<Self> {
        Self::spawn_with_bin(&resolve_pi_bin(), workspace_dir, session_dir)
    }

    /// Spawn with extra extension files loaded via pi's `--extension` flag.
    ///
    /// Orbit uses this to load its bundled quota bridge without installing a
    /// package or writing settings: pi discovers the file at startup and the
    /// path travels with the app, so an update can never leave a stale entry
    /// behind in `~/.pi/agent/settings.json`.
    pub fn spawn_with_extensions(
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        extensions: &[PathBuf],
    ) -> Result<Self> {
        Self::spawn_with_bin_and_extensions(
            &resolve_pi_bin(),
            workspace_dir,
            session_dir,
            extensions,
        )
    }

    /// Spawn with extra startup flags appended to the fail-closed `--mode rpc
    /// --no-approve` argv. Orbit uses this for the default session model
    /// (`--provider` / `--model`).
    pub fn spawn_with_args(
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        args: &[String],
    ) -> Result<Self> {
        Self::spawn_with_bin_and_args(&resolve_pi_bin(), workspace_dir, session_dir, args)
    }

    /// [`spawn_with_extensions`](Self::spawn_with_extensions) plus extra
    /// startup flags (see [`spawn_with_args`](Self::spawn_with_args)).
    pub fn spawn_with_extensions_and_args(
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        extensions: &[PathBuf],
        args: &[String],
    ) -> Result<Self> {
        Self::spawn_inner(
            &resolve_pi_bin(),
            workspace_dir,
            session_dir,
            extensions,
            &[],
            args,
            false,
        )
    }

    /// Spawn with extra extension files **and** process-scoped environment
    /// variables. The variables apply to this child only; they never touch
    /// persisted state or the active session.
    pub fn spawn_with_extensions_and_env(
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        extensions: &[PathBuf],
        env: &[(&str, &str)],
    ) -> Result<Self> {
        Self::spawn_inner(
            &resolve_pi_bin(),
            workspace_dir,
            session_dir,
            extensions,
            env,
            &[],
            false,
        )
    }

    /// [`spawn_with_extensions_and_env`](Self::spawn_with_extensions_and_env)
    /// plus extra startup flags — the seam Orbit uses to inject MCP secret
    /// values (`${NAME}` references in `mcp.json`) together with the default
    /// session model. `approve_project` is the caller's explicit project-trust
    /// decision; every convenience wrapper without it fails closed.
    pub fn spawn_with_extensions_and_env_and_args(
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        extensions: &[PathBuf],
        env: &[(&str, &str)],
        args: &[String],
        approve_project: bool,
    ) -> Result<Self> {
        Self::spawn_inner(
            &resolve_pi_bin(),
            workspace_dir,
            session_dir,
            extensions,
            env,
            args,
            approve_project,
        )
    }

    /// [`spawn_with_extensions`](Self::spawn_with_extensions) against a
    /// specific executable — the seam the transport tests drive.
    pub fn spawn_with_bin_and_extensions(
        bin: &str,
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        extensions: &[PathBuf],
    ) -> Result<Self> {
        Self::spawn_with_bin_and_extensions_and_args(
            bin,
            workspace_dir,
            session_dir,
            extensions,
            &[],
        )
    }

    /// [`spawn_with_bin_and_extensions`](Self::spawn_with_bin_and_extensions)
    /// plus extra startup flags. Test seam for the default session model.
    pub fn spawn_with_bin_and_extensions_and_args(
        bin: &str,
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        extensions: &[PathBuf],
        args: &[String],
    ) -> Result<Self> {
        Self::spawn_inner(
            bin,
            workspace_dir,
            session_dir,
            extensions,
            &[],
            args,
            false,
        )
    }

    /// Spawn a specific executable as the RPC server. [`spawn`](Self::spawn)
    /// resolves the real `pi`; this seam lets tests drive the transport with a
    /// scripted server and lets callers target an alternate pi build.
    pub fn spawn_with_bin(
        bin: &str,
        workspace_dir: &Path,
        session_dir: Option<&Path>,
    ) -> Result<Self> {
        Self::spawn_with_bin_and_args(bin, workspace_dir, session_dir, &[])
    }

    /// [`spawn_with_bin`](Self::spawn_with_bin) plus extra startup flags.
    pub fn spawn_with_bin_and_args(
        bin: &str,
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        args: &[String],
    ) -> Result<Self> {
        Self::spawn_inner(bin, workspace_dir, session_dir, &[], &[], args, false)
    }

    /// Spawn a local bridge whose stdio carries the supervisor v1 envelope
    /// protocol. The bridge can be an `orbit-supervisor bridge` process or an
    /// SSH command; this method never starts the supervised child itself.
    pub fn spawn_supervised_with_bin(
        program: &str,
        args: &[String],
        attach: SupervisorAttach,
    ) -> Result<Self> {
        let mut command = std::process::Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console(&mut command);
        Self::start_supervised(command, program, attach)
    }

    /// The password-enabled form, for an SSH bridge on an account that needs
    /// askpass. The secret stays in this process's environment, never argv.
    pub fn spawn_supervised_with_bin_and_password(
        program: &str,
        args: &[String],
        attach: SupervisorAttach,
        password: Option<crate::remote::SshPassword<'_>>,
    ) -> Result<Self> {
        let mut command = std::process::Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(password) = password {
            crate::remote::apply_password(&mut command, password);
        }
        hide_console(&mut command);
        Self::start_supervised(command, program, attach)
    }

    fn start_supervised(
        mut command: std::process::Command,
        program: &str,
        attach: SupervisorAttach,
    ) -> Result<Self> {
        isolate_descriptors(&mut command);
        let mut child = command
            .spawn()
            .with_context(|| format!("failed to spawn supervised bridge `{program}`"))?;
        let stdin = child.stdin.take().context("pi stdin unavailable")?;
        let stdout = child.stdout.take().context("pi stdout unavailable")?;
        let stderr = child.stderr.take().context("pi stderr unavailable")?;

        let state = Arc::new(SupervisorTransportState {
            last_seq: AtomicU64::new(attach.last_seq),
            session_id: Mutex::new(None),
            child_exited: AtomicBool::new(false),
            disconnected: AtomicBool::new(false),
            run_id: attach.run_id.clone(),
        });
        let mut hello = json!({
            "v": 1,
            "type": "hello",
            "run_id": attach.run_id,
            "workspace": attach.workspace.to_string_lossy(),
            "trust": attach.trust_wire(),
        });
        if attach.last_seq > 0 {
            hello["last_seq"] = json!(attach.last_seq);
        }
        let hello = serde_json::to_string(&hello)?;

        let (commands_tx, commands_rx) = mpsc::channel::<Outgoing>();
        let (events_tx, events_rx) = mpsc::channel::<Event>();
        let pending = Arc::new(Mutex::new(HashMap::<String, Sender<Event>>::new()));
        let stderr_ring: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        let writer_alive = Arc::new(AtomicBool::new(true));

        Self::spawn_supervised_writer(
            stdin,
            commands_rx,
            &writer_alive,
            &events_tx,
            hello,
            Arc::clone(&state),
        );
        let stderr_done = Self::spawn_stderr_drain(stderr, &stderr_ring);
        Self::spawn_supervised_reader(
            stdout,
            stderr_done,
            &events_tx,
            &pending,
            Arc::clone(&state),
            &writer_alive,
        );

        Ok(Self {
            child,
            subagent_status_token: String::new(),
            commands_tx,
            events_rx,
            pending,
            stderr_ring,
            next_id: std::sync::atomic::AtomicU64::new(1),
            writer_alive,
            supervisor_state: Some(state),
            supervisor_events: Some(events_tx),
        })
    }

    fn spawn_inner(
        bin: &str,
        workspace_dir: &Path,
        session_dir: Option<&Path>,
        extensions: &[PathBuf],
        env: &[(&str, &str)],
        extra_args: &[String],
        approve_project: bool,
    ) -> Result<Self> {
        static NEXT_STATUS_TOKEN: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let token = format!(
            "{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            NEXT_STATUS_TOKEN.fetch_add(1, Ordering::Relaxed)
        );
        let mut command = std::process::Command::new(bin);
        // `--approve` grants *project trust* (load project-local settings,
        // extensions, and skills) — it is not tool-call approval. Only the
        // explicit trust-aware spawn entry point may grant it; every other
        // caller arrives here with `approve_project == false`. The access
        // guard separately confirms tool calls per the active mode.
        let project_trust = if approve_project {
            "--approve"
        } else {
            "--no-approve"
        };
        command
            .args(["--mode", "rpc", project_trust])
            // The default session model lands here (`--provider` / `--model`).
            // Empty for every existing caller, so argv is unchanged unless a
            // default is configured.
            .args(extra_args)
            .env("PI_SKIP_VERSION_CHECK", "1")
            // Augment PATH with Homebrew-style dirs so `node` (required by
            // pi's `#!/usr/bin/env node` shebang) resolves when launched from
            // a bundled `.app`. The resolved pi's own dir is included too, so
            // nvm/volta/mise installs find the `node` sitting beside it.
            .env("PATH", augmented_path(Path::new(bin).parent()))
            .current_dir(workspace_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console(&mut command);
        if let Some(dir) = session_dir {
            command.arg("--session-dir").arg(dir);
        }
        for extension in extensions {
            command.arg("--extension").arg(extension);
        }
        for (key, value) in env {
            command.env(key, value);
        }
        command.env("ORBIT_SUBAGENT_STATUS_TOKEN", &token);
        Self::start(command, token, bin, Vec::new())
    }

    /// Spawn a remote pi over SSH (see [`crate::remote`]). `ssh_bin` is the ssh
    /// executable; `target` and `launch` are checked and rendered into the
    /// launch script, which installs the guard (and any other extensions)
    /// before it execs pi. With a
    /// `password`, ssh may answer one password prompt through the askpass
    /// helper; without one it never asks (keys and the agent only).
    pub fn spawn_remote_with_bin(
        ssh_bin: &str,
        target: &crate::remote::RemoteTarget,
        launch: &crate::remote::RemoteLaunch<'_>,
        password: Option<crate::remote::SshPassword<'_>>,
    ) -> Result<Self> {
        let script = crate::remote::launch_script(target, launch)?;
        Self::spawn_remote_with_script(ssh_bin, target, &script, password, Vec::new())
    }

    /// Send the exact bootstrap bytes before the first newline-delimited RPC command.
    pub fn spawn_remote_with_script(
        ssh_bin: &str,
        target: &crate::remote::RemoteTarget,
        script: &str,
        password: Option<crate::remote::SshPassword<'_>>,
        assets: Vec<u8>,
    ) -> Result<Self> {
        target.validate()?;
        let args = crate::remote::ssh_args(target, script, password.is_some());
        let mut command = std::process::Command::new(ssh_bin);
        command
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(password) = password {
            crate::remote::apply_password(&mut command, password);
        }
        hide_console(&mut command);
        Self::start(command, String::new(), ssh_bin, assets)
    }

    /// Spawn `command` and wire its stdio into the writer, reader and stderr
    /// threads. `label` names the executable in spawn errors.
    fn start(
        mut command: std::process::Command,
        token: String,
        label: &str,
        assets: Vec<u8>,
    ) -> Result<Self> {
        isolate_descriptors(&mut command);
        let mut child = command
            .spawn()
            .with_context(|| format!("failed to spawn `{label} --mode rpc`"))?;

        let stdin = child.stdin.take().context("pi stdin unavailable")?;
        let stdout = child.stdout.take().context("pi stdout unavailable")?;
        let stderr = child.stderr.take().context("pi stderr unavailable")?;

        let (commands_tx, commands_rx) = mpsc::channel::<Outgoing>();
        let (events_tx, events_rx) = mpsc::channel::<Event>();
        let pending = Arc::new(Mutex::new(HashMap::<String, Sender<Event>>::new()));
        let stderr_ring: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        let writer_alive = Arc::new(AtomicBool::new(true));

        Self::spawn_writer(stdin, commands_rx, &writer_alive, &events_tx, assets);
        Self::spawn_reader(stdout, &events_tx, &pending);
        Self::spawn_stderr_drain(stderr, &stderr_ring);

        Ok(Self {
            child,
            subagent_status_token: token,
            commands_tx,
            events_rx,
            pending,
            stderr_ring,
            next_id: std::sync::atomic::AtomicU64::new(1),
            writer_alive,
            supervisor_state: None,
            supervisor_events: None,
        })
    }

    /// Send a command and get the id pi will answer it under, plus the
    /// receiver for that matched `response` event. Callers that must match a
    /// reply to the exact command they sent keep the id.
    pub fn send(&self, body: CommandBody) -> Result<(String, Receiver<Event>)> {
        if !self.writer_alive.load(Ordering::Relaxed) {
            return Err(anyhow!("pi is not reading its stdin"));
        }
        let id = self.next_id_fetch();
        let command = crate::types::Command::new(id.clone(), body);
        let wire = command.to_wire()?;
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id.clone(), tx);
        if let Err(err) = self.commands_tx.send(Outgoing {
            wire,
            key: id.clone(),
            control: None,
        }) {
            // The writer thread is gone; a waiter nobody will ever resolve is a
            // leak, and the child may still look alive for the rest of the run.
            self.forget_pending(&id);
            self.writer_alive.store(false, Ordering::Relaxed);
            return Err(anyhow!("pi process is not running: {err}"));
        }
        Ok((id, rx))
    }

    /// Drop a command's response waiter, e.g. after its write never landed.
    fn forget_pending(&self, id: &str) {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(id);
    }

    /// Convenience for commands whose response we inspect immediately.
    pub fn send_blocking(&self, body: CommandBody, timeout: std::time::Duration) -> Result<Event> {
        let (_, rx) = self.send(body)?;
        rx.recv_timeout(timeout)
            .map_err(|e| anyhow!("no response within {timeout:?}: {e}"))
    }

    /// Run only on a fresh bridge, off the UI thread. Never dispatch historical
    /// RPC responses to the app: switch_session, prompt, etc. have side effects.
    /// The two reads work identically with an intact, truncated or empty ring.
    pub fn recover_supervised(
        &self,
        expected_session: Option<&str>,
        cancelled: &AtomicBool,
    ) -> Result<RecoveredSession, RecoveryFailure> {
        use std::time::{Duration, Instant};
        use RecoveryFailure::{Refused, Transport};
        let run = self.supervisor_state.as_ref().ok_or(Refused)?;
        let deadline = Instant::now() + Duration::from_secs(25);
        let next = || loop {
            if cancelled.load(Ordering::Acquire) {
                return Err(Refused);
            }
            if Instant::now() >= deadline {
                return Err(Transport);
            }
            match self.events_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::SupervisorDisconnected) => {
                    let stderr = self.recent_stderr(STDERR_RING_CAP).join("\n");
                    return Err(
                        if crate::remote::is_auth_failure(&stderr)
                            || crate::remote::host_key_problem(&stderr).is_some()
                            || stderr.contains("connect to supervisor")
                            || stderr.contains("not found")
                        {
                            Refused
                        } else {
                            Transport
                        },
                    );
                }
                Ok(Event::SupervisorError { code, .. })
                    if code == "writer_unavailable" || code == "writer_attached" =>
                {
                    return Err(Transport)
                }
                Ok(Event::SupervisorError { .. } | Event::ProcessExited) => return Err(Refused),
                Ok(event) => return Ok(event),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Transport),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        };
        match next()? {
            Event::SupervisorConnected {
                run_id,
                session_id,
                snapshots: true,
            } if run_id == run.run_id
                && expected_session.is_none_or(|id| session_id.as_deref() == Some(id)) => {}
            _ => return Err(Refused),
        }
        let read = |body, command: &str| {
            let (key, _) = self.send(body).map_err(|_| Transport)?;
            loop {
                if let Event::Response {
                    id,
                    command: name,
                    success,
                    data,
                    ..
                } = next()?
                {
                    if id == key {
                        if !success || name != command {
                            return Err(Refused);
                        }
                        return Ok((id, data.ok_or(Refused)?));
                    }
                }
            }
        };
        let (_, state) = read(CommandBody::GetState, "get_state")?;
        let actual = state["sessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(Refused)?;
        if expected_session.is_some_and(|id| actual != id) {
            return Err(Refused);
        }
        let (id, messages) = read(CommandBody::GetMessages, "get_messages")?;
        let Event::SupervisorSnapshot(turn) = next()? else {
            return Err(Refused);
        };
        if turn["id"] != id
            || turn["session_id"] != actual
            || !messages["messages"].is_array()
            || !turn["requests"].is_array()
            || !turn["active"].is_boolean()
        {
            return Err(Refused);
        }
        Ok(RecoveredSession {
            state,
            messages,
            turn,
        })
    }

    /// Ask the supervisor to terminate its owned pi child and confirm exit.
    /// The bridge then closes; this is an intentional stop, not a disconnect.
    pub fn stop_supervised(&self) -> Result<()> {
        self.supervisor_control(json!({ "v": 1, "type": "stop" }))
    }

    /// The handle a background start step uses to fail this bridge. `None`
    /// on a direct (non-supervised) transport.
    pub fn start_failure(&self) -> Option<StartFailure> {
        self.supervisor_events.clone().map(StartFailure)
    }

    /// [`Self::stop_supervised`], then wait up to `timeout` for the host's
    /// own `exit` frame. Only that frame proves the agent ended: a written
    /// control frame only reached the local SSH process, and an attach the
    /// supervisor rejected or a bridge that dropped never stops anything.
    /// Blocking: call it off the UI thread, on a bridge whose events nobody
    /// else drains.
    pub fn stop_supervised_and_wait(&self, timeout: std::time::Duration) -> Result<()> {
        self.stop_supervised()?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                bail!("the host did not confirm the agent stopped");
            }
            match self.events_rx.recv_timeout(remaining) {
                // On a supervised bridge only the host's `exit` frame sends this.
                Ok(Event::ProcessExited) => return Ok(()),
                Ok(Event::SupervisorDisconnected) => {
                    bail!("the connection closed before the host confirmed the stop")
                }
                Ok(Event::SupervisorError { code, message }) => {
                    bail!("the host refused the stop: {code} {message}")
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    bail!("the host did not confirm the agent stopped")
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    bail!("the connection closed before the host confirmed the stop")
                }
            }
        }
    }

    /// Queue stop without blocking the UI. Keep draining until ProcessExited.
    pub fn request_supervised_stop(&self) -> Result<()> {
        self.queue_control(json!({ "v": 1, "type": "stop" }))
            .map(drop)
    }

    /// Detach this transport while leaving the agent running on the host.
    pub fn detach_supervised(&self) -> Result<()> {
        self.supervisor_control(json!({ "v": 1, "type": "detach" }))
    }

    fn queue_control(&self, value: Value) -> Result<Receiver<()>> {
        if self.supervisor_state.is_none() {
            return Err(anyhow!("not a supervised transport"));
        }
        let (flushed, waited) = std::sync::mpsc::sync_channel(0);
        self.commands_tx
            .send(Outgoing {
                wire: String::new(),
                key: String::new(),
                control: Some(Control {
                    wire: serde_json::to_string(&value)?,
                    flushed,
                }),
            })
            .map_err(|_| anyhow!("supervised bridge is not running"))?;
        Ok(waited)
    }

    fn supervisor_control(&self, value: Value) -> Result<()> {
        self.queue_control(value)?
            .recv_timeout(std::time::Duration::from_secs(2))
            .map_err(|_| anyhow!("supervised bridge did not accept the control frame"))
    }

    /// The shared stream of all events (responses included).
    pub fn events(&self) -> &Receiver<Event> {
        &self.events_rx
    }

    /// Drain all events currently buffered on the shared stream.
    pub fn drain_events(&self) -> Vec<Event> {
        let mut out = Vec::new();
        while let Ok(event) = self.events_rx.try_recv() {
            out.push(event);
        }
        out
    }

    /// Drain recent stderr lines written by pi.
    pub fn drain_stderr(&self) -> Vec<String> {
        let mut ring = self
            .stderr_ring
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ring.drain(..).collect()
    }

    /// The most recent stderr lines (newest last), without draining them.
    pub fn recent_stderr(&self, limit: usize) -> Vec<String> {
        let ring = self
            .stderr_ring
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ring.iter().rev().take(limit).rev().cloned().collect()
    }

    pub fn subagent_status_token(&self) -> &str {
        &self.subagent_status_token
    }

    pub fn child_pid(&self) -> u32 {
        self.child.id()
    }

    /// Snapshot of the supervisor transport, or `None` for direct pi/SSH.
    pub fn supervisor_state(&self) -> Option<SupervisorTransportStateSnapshot> {
        self.supervisor_state
            .as_ref()
            .map(|state| SupervisorTransportStateSnapshot {
                run_id: state.run_id.clone(),
                last_seq: state.last_seq(),
                session_id: state.session_id(),
                disconnected: state.disconnected(),
                child_exited: state.child_exited(),
            })
    }

    /// True while commands sent here can still reach pi: the process is running
    /// **and** the writer thread has not given up on its stdin. Checking only
    /// `try_wait` kept a broken-pipe child reporting alive, so every later
    /// command was written into a stdin nobody read (issue #76).
    pub fn is_alive(&mut self) -> bool {
        if self
            .supervisor_state
            .as_ref()
            .is_some_and(|state| state.disconnected() || state.child_exited())
        {
            return false;
        }
        self.writer_alive.load(Ordering::Relaxed)
            && self.child.try_wait().map(|s| s.is_none()).unwrap_or(false)
    }

    /// Whether the writer thread can still put bytes on stdin, without
    /// reaping the child. Inspection hook for the dead-stdin tests — it says
    /// nothing about the child itself, so it is not a liveness check; use
    /// [`Self::is_alive`] for that.
    #[doc(hidden)]
    pub fn writer_alive(&self) -> bool {
        self.writer_alive.load(Ordering::Relaxed)
    }

    /// How many sent commands are still waiting for their `response`. A write
    /// that never landed must not leave a waiter behind, so the dead-stdin
    /// test checks this to catch that leak.
    #[doc(hidden)]
    pub fn pending_responses(&self) -> usize {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    fn next_id_fetch(&self) -> String {
        let n = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        format!("orbit-{n}-{nanos:x}")
    }

    fn spawn_writer(
        mut stdin: ChildStdin,
        commands_rx: Receiver<Outgoing>,
        writer_alive: &Arc<AtomicBool>,
        events_tx: &Sender<Event>,
        assets: Vec<u8>,
    ) {
        let writer_alive = Arc::clone(writer_alive);
        // A stdin nobody will drain again means the session is unreachable even
        // while the child keeps running. Report it as an exit: the reader is
        // blocked in `read_until` on a live process and would never notice, so
        // without this the app holds a zombie it cannot command and offers no
        // way back (issue #76).
        let exit_tx = events_tx.clone();
        thread::Builder::new()
            .name("orbit-pi-writer".into())
            .spawn(move || {
                if stdin.write_all(&assets).is_err() {
                    writer_alive.store(false, Ordering::Relaxed);
                    let _ = exit_tx.send(Event::ProcessExited);
                    return;
                }
                drop(assets);
                while let Ok(outgoing) = commands_rx.recv() {
                    if outgoing.control.is_some() {
                        continue;
                    }
                    if let Err(_err) = write_json_line(&mut stdin, &outgoing.wire) {
                        // Terminal: stdin cannot be written again. Publish that
                        // before exiting, so the app stops offering commands to
                        // a process it can no longer reach.
                        writer_alive.store(false, Ordering::Relaxed);
                        let _ = exit_tx.send(Event::ProcessExited);
                        break;
                    }
                }
            })
            .expect("spawn pi writer thread");
    }

    fn spawn_reader(
        stdout: ChildStdout,
        events_tx: &Sender<Event>,
        pending: &Arc<Mutex<HashMap<String, Sender<Event>>>>,
    ) {
        let events_tx = events_tx.clone();
        // The pending map survives in the client; the reader needs its own Arc.
        let pending = Arc::clone(pending);
        let routed_tx = events_tx.clone();
        thread::Builder::new()
            .name("orbit-pi-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line) {
                        Ok(0) => break, // EOF — pi exited
                        Ok(_) => {
                            // Strip a single trailing \r per spec (accept \r\n),
                            // then any dangling \n.
                            let mut line = line.as_slice();
                            while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                                line = &line[..line.len() - 1];
                            }
                            if line.is_empty() {
                                continue;
                            }
                            let line = String::from_utf8_lossy(line);
                            let event = Event::parse_line(&line);
                            if let Event::Response { id, .. } = &event {
                                if let Some(tx) = pending
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                                    .remove(id)
                                {
                                    let _ = tx.send(event.clone());
                                }
                            }
                            if let Event::Response { .. } = &event {
                                let _ = routed_tx.send(event);
                            } else {
                                let _ = events_tx.send(event);
                            }
                        }
                        Err(_) => break,
                    }
                }
                let _ = events_tx.send(Event::ProcessExited);
            })
            .expect("spawn pi reader thread");
    }

    fn spawn_supervised_writer(
        mut stdin: ChildStdin,
        commands_rx: Receiver<Outgoing>,
        writer_alive: &Arc<AtomicBool>,
        events_tx: &Sender<Event>,
        hello: String,
        state: Arc<SupervisorTransportState>,
    ) {
        let writer_alive = Arc::clone(writer_alive);
        let events_tx = events_tx.clone();
        thread::Builder::new()
            .name("orbit-pi-supervisor-writer".into())
            .spawn(move || {
                // Hello must be the first frame on every bridge connection.
                if write_json_line(&mut stdin, &hello).is_err() {
                    mark_supervisor_disconnected(&state, &writer_alive, &events_tx);
                    return;
                }
                while let Ok(outgoing) = commands_rx.recv() {
                    let (wire, flushed) = if let Some(control) = outgoing.control {
                        (control.wire, Some(control.flushed))
                    } else {
                        // An empty wire is the local drop sentinel, not a command.
                        if outgoing.wire.is_empty() {
                            break;
                        }
                        let envelope = json!({
                            "v": 1,
                            "type": "command",
                            "key": outgoing.key,
                            "line": outgoing.wire,
                        });
                        let Ok(wire) = serde_json::to_string(&envelope) else {
                            mark_supervisor_disconnected(&state, &writer_alive, &events_tx);
                            break;
                        };
                        (wire, None)
                    };
                    if write_json_line(&mut stdin, &wire).is_err() {
                        mark_supervisor_disconnected(&state, &writer_alive, &events_tx);
                        break;
                    }
                    if let Some(flushed) = flushed {
                        let _ = flushed.send(());
                    }
                }
            })
            .expect("spawn pi supervisor writer thread");
    }

    fn spawn_supervised_reader(
        stdout: ChildStdout,
        stderr_done: thread::JoinHandle<()>,
        events_tx: &Sender<Event>,
        pending: &Arc<Mutex<HashMap<String, Sender<Event>>>>,
        state: Arc<SupervisorTransportState>,
        writer_alive: &Arc<AtomicBool>,
    ) {
        let events_tx = events_tx.clone();
        let pending = Arc::clone(pending);
        let writer_alive = Arc::clone(writer_alive);
        thread::Builder::new()
            .name("orbit-pi-supervisor-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            let mut frame = line.as_slice();
                            while frame.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                                frame = &frame[..frame.len() - 1];
                            }
                            if frame.is_empty() {
                                continue;
                            }
                            let Ok(value) = serde_json::from_slice::<Value>(frame) else {
                                continue;
                            };
                            if value.get("v").and_then(Value::as_u64) != Some(1) {
                                continue;
                            }
                            match value.get("type").and_then(Value::as_str).unwrap_or("") {
                                "hello" => {
                                    let run_id = value
                                        .get("run_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or(&state.run_id)
                                        .to_string();
                                    let session_id = value
                                        .get("session_id")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned);
                                    *state
                                        .session_id
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                                        session_id.clone();
                                    let _ = events_tx.send(Event::SupervisorConnected {
                                        run_id,
                                        session_id,
                                        snapshots: value["snapshots"] == true,
                                    });
                                }
                                "snapshot" => {
                                    let _ = events_tx.send(Event::SupervisorSnapshot(value));
                                }
                                "event" => {
                                    if let Some(seq) = value.get("seq").and_then(Value::as_u64) {
                                        state.last_seq.fetch_max(seq, Ordering::AcqRel);
                                    }
                                    if let Some(inner) = value.get("line").and_then(Value::as_str) {
                                        let mut inner = inner.as_bytes();
                                        while inner
                                            .last()
                                            .is_some_and(|b| *b == b'\n' || *b == b'\r')
                                        {
                                            inner = &inner[..inner.len() - 1];
                                        }
                                        if inner.is_empty() {
                                            continue;
                                        }
                                        let inner = String::from_utf8_lossy(inner);
                                        let event = Event::parse_line(&inner);
                                        if let Event::Response {
                                            command,
                                            success: true,
                                            data: Some(data),
                                            ..
                                        } = &event
                                        {
                                            if matches!(
                                                command.as_str(),
                                                "get_state" | "new_session" | "switch_session"
                                            ) {
                                                if let Some(id) = data
                                                    .get("sessionId")
                                                    .or_else(|| data.get("session_id"))
                                                    .and_then(Value::as_str)
                                                {
                                                    *state.session_id.lock().unwrap_or_else(
                                                        |poisoned| poisoned.into_inner(),
                                                    ) = Some(id.to_owned());
                                                }
                                            }
                                        }
                                        route_supervisor_event(event, &events_tx, &pending);
                                    }
                                }
                                "exit" => {
                                    if !state.child_exited.swap(true, Ordering::AcqRel) {
                                        writer_alive.store(false, Ordering::Release);
                                        let _ = events_tx.send(Event::ProcessExited);
                                    }
                                    break;
                                }
                                "error" => {
                                    let code = value
                                        .get("code")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let message = value
                                        .get("message")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let _ =
                                        events_tx.send(Event::SupervisorError { code, message });
                                }
                                // Acknowledgements, stderr tails and pong are
                                // control-plane information, not pi events.
                                "accepted" | "stderr" | "pong" => {}
                                _ => {}
                            }
                        }
                        Err(_) => break,
                    }
                }
                if !state.child_exited.load(Ordering::Acquire) {
                    // SSH writes auth/host-key errors to stderr before exiting.
                    // Wait briefly for its separate drain, never for a stuck pipe.
                    for _ in 0..20 {
                        if stderr_done.is_finished() {
                            break;
                        }
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    mark_supervisor_disconnected(&state, &writer_alive, &events_tx);
                }
            })
            .expect("spawn pi supervisor reader thread");
    }

    fn spawn_stderr_drain(
        stderr: ChildStderr,
        ring: &Arc<Mutex<VecDeque<String>>>,
    ) -> thread::JoinHandle<()> {
        let ring = Arc::clone(ring);
        thread::Builder::new()
            .name("orbit-pi-stderr".into())
            .spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    let mut ring = ring.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    if ring.len() >= STDERR_RING_CAP {
                        ring.pop_front();
                    }
                    ring.push_back(line);
                }
            })
            .expect("spawn pi stderr thread")
    }

    /// Cancel an `extension_ui_request` the host cannot answer, such as a
    /// custom terminal surface opened by a background session.
    /// pi resolves the extension's pending promise on the *top-level*
    /// `cancelled` flag; nesting it under `value` (as this helper used to)
    /// left the extension waiting and the parked run stuck busy forever.
    pub fn cancel_dialog(&self, id: &str) -> Result<()> {
        let wire =
            serde_json::json!({ "type": "extension_ui_response", "id": id, "cancelled": true });
        self.commands_tx
            .send(Outgoing {
                wire: serde_json::to_string(&wire)?,
                key: id.to_owned(),
                control: None,
            })
            .map_err(|_| anyhow!("pi process is not running"))
    }
}

fn route_supervisor_event(
    event: Event,
    events_tx: &Sender<Event>,
    pending: &Arc<Mutex<HashMap<String, Sender<Event>>>>,
) {
    if let Event::Response { id, .. } = &event {
        if let Some(tx) = pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(id)
        {
            let _ = tx.send(event.clone());
        }
    }
    let _ = events_tx.send(event);
}

fn mark_supervisor_disconnected(
    state: &SupervisorTransportState,
    writer_alive: &AtomicBool,
    events_tx: &Sender<Event>,
) {
    writer_alive.store(false, Ordering::Release);
    if state.child_exited.load(Ordering::Acquire) {
        return;
    }
    if !state.disconnected.swap(true, Ordering::AcqRel) {
        let _ = events_tx.send(Event::SupervisorDisconnected);
    }
}

fn write_json_line(stdin: &mut ChildStdin, line: &str) -> std::io::Result<()> {
    stdin.write_all(line.as_bytes())?;
    stdin.write_all(b"\n")?;
    stdin.flush()
}

impl Drop for PiClient {
    fn drop(&mut self) {
        // pi is killed, so its own shutdown never removes the report.
        let token = std::mem::take(&mut self.subagent_status_token);
        terminate(&mut self.child, move || remove_status_file(&token));
        // Break the writer thread out of its channel recv; the write to the
        // dead child's stdin errors and the thread exits.
        let _ = self.commands_tx.send(Outgoing {
            wire: String::new(),
            key: String::new(),
            control: None,
        });
    }
}

/// Remove the report the bundled subagents extension left for this process
/// (`statusPath` in `contrib/orbit-subagents-extension/index.js`). Only the
/// client holding `token` ever reads it.
fn remove_status_file(token: &str) {
    if token.is_empty() {
        return;
    }
    if let Some(home) = home_dir() {
        let name = format!("subagents-status-{token}.json");
        let _ = std::fs::remove_file(home.join(".orbit-pi").join(name));
    }
}

/// Terminate pi **and what it spawned**.
///
/// `Child::kill` reaches the direct child only, and pi's tool children do not
/// die with it: a pi that stopped answering is usually stuck *because* a tool
/// child (bash, `rg`) owns the work, and that child outlives its parent. Killing
/// the tree is what makes dropping the client a real cancel — without it, taking
/// a stuck pi down would leave the stuck command running behind the fresh
/// process that replaces it.
///
/// Unix keeps the plain kill: pi starts its tool children detached there, so
/// only pi's own shutdown path can reach them.
///
/// `after` runs once pi can no longer write anything: on Windows that is later,
/// on the thread that does the killing.
fn terminate(child: &mut Child, after: impl FnOnce() + Send + 'static) {
    // A child that already exited may have had its pid handed to someone else:
    // the tree walk must never start from a stranger's pid.
    if !matches!(child.try_wait(), Ok(None)) {
        after();
        return;
    }
    #[cfg(windows)]
    terminate_tree(child.id(), after);
    #[cfg(not(windows))]
    {
        let _ = child.kill();
        let _ = child.wait();
        after();
    }
}

/// Kill pi's whole process tree (Windows).
///
/// The direct child is `cmd.exe` (npm's `pi.cmd` shim), not node, so killing it
/// alone leaves the node under it — the process that is actually stuck, still
/// burning memory and still writing — alive. `taskkill /T` walks down from the
/// pid, and it has to run *while* the tree is there: killing the direct child
/// first would orphan exactly the descendants this exists for.
///
/// The whole call runs on its own thread. `Drop` happens on the UI thread, and
/// neither the tree walk nor the wait for it belongs in a frame. Windows has no
/// zombie to reap either: closing pi's handle is the only cleanup a dropped
/// `Child` owes, so nothing here needs the caller to wait.
#[cfg(windows)]
fn terminate_tree(pid: u32, after: impl FnOnce() + Send + 'static) {
    thread::spawn(move || {
        let mut taskkill = std::process::Command::new("taskkill");
        taskkill
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut taskkill);
        let _ = taskkill.status();
        after();
    });
}

/// Suppress the console window Windows attaches to a console child process
/// started by a GUI-subsystem parent.
///
/// Orbit's release build has no console of its own (`windows_subsystem`), so
/// without `CREATE_NO_WINDOW` every `pi.cmd`, `git`, or `node` it spawns pops
/// its own console window. `.cmd` shims (`pi.cmd`) are run through `cmd.exe`
/// by `std`, which is why the flashing window shows a command prompt. Call
/// this on a [`std::process::Command`] before spawning; it is a no-op on
/// non-Windows targets.
pub fn hide_console(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // `CREATE_NO_WINDOW`: run the child without a visible console.
        command.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

/// Keep a **long-lived** child from inheriting pipes that are not its own.
///
/// macOS cannot create a pipe that is private from the start: `std` makes it
/// and marks it close-on-exec a moment later. A child another thread starts in
/// that moment is born holding a copy. If the pipe was the output of a `git`
/// or `sw_vers`, [`std::process::Command::output`] then waits for the copy to
/// close, which is when the child exits: for a pi, never in practice.
///
/// So a child that lives on drops what it was not given. Call this on every
/// command that outlives the call that starts it; a command that ends by
/// itself releases the pipe soon enough. Linux creates its pipes private and
/// Windows inherits nothing it is not handed, so this is a no-op there.
pub fn isolate_descriptors(command: &mut std::process::Command) {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt as _;
        /// Far past what the app holds open, and quick to walk.
        const HIGHEST: libc::c_int = 8192;
        // SAFETY: takes no arguments and only reads this process's limit.
        let limit = unsafe { libc::getdtablesize() }.clamp(3, HIGHEST);
        // SAFETY: the closure runs in the forked child before exec, where only
        // async-signal-safe calls are allowed; `fcntl` is one, and nothing here
        // allocates or locks. Marking instead of closing leaves alone the pipe
        // `std` itself reports a failed exec through.
        unsafe {
            command.pre_exec(move || {
                for descriptor in 3..limit {
                    libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC);
                }
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = command;
    }
}

/// The resolved `pi` executable path, for one-shot subprocesses (e.g. the
/// commit-message generator) that do not go through [`PiClient`].
pub fn pi_binary() -> String {
    resolve_pi_bin()
}

/// Resolve the `pi` executable to spawn.
///
/// `PI_BIN` (if set) wins. Otherwise we look for `pi` on `PATH`, then in the
/// common Homebrew/install dirs, then in the user's home install dirs (npm,
/// pnpm, bun, volta, mise, …), and finally fall back to the bare name so any
/// spawn error still names something meaningful.
fn resolve_pi_bin() -> String {
    pi_bin_candidates()
        .into_iter()
        .next()
        .map(|bin| bin.to_string_lossy().into_owned())
        .unwrap_or_else(|| PI_BIN_NAMES[0].to_string())
}

/// Every plausible `pi` launcher, most-preferred first: `PI_BIN`, then each
/// `PATH` dir, then the platform search dirs. Public so a caller that needs to
/// *inspect* the install (the RPC patcher) can, not just spawn it.
pub fn pi_bin_candidates() -> Vec<PathBuf> {
    let mut bins: Vec<PathBuf> = Vec::new();
    if let Ok(bin) = std::env::var(PI_BIN_ENV) {
        if !bin.is_empty() {
            push_unique(&mut bins, PathBuf::from(bin));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in PI_BIN_NAMES {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    push_unique(&mut bins, candidate);
                }
            }
        }
    }
    for dir in search_dirs() {
        for name in PI_BIN_NAMES {
            let candidate = dir.join(name);
            if candidate.is_file() {
                push_unique(&mut bins, candidate);
            }
        }
    }
    bins
}

fn push_unique(bins: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !bins.contains(&candidate) {
        bins.push(candidate);
    }
}

/// Resolve the installed pi **package root** — the directory whose
/// `package.json` is named [`PI_PACKAGE_NAME`].
///
/// Both install layouts Orbit sees are handled, on every platform:
///
/// - **npm/pnpm/bun globals** — walk up from the launcher's real path to the
///   enclosing `node_modules/@earendil-works/pi-coding-agent`.
/// - **pi's managed installer** — the launcher is a script at `<agent>/bin/pi`,
///   so the package sits under
///   `<agent>/install/releases/<version>/node_modules/@earendil-works/pi-coding-agent`.
///   `PI_MANAGED_INSTALL_ROOT` and `install/current-version` are honoured.
///
/// `PI_PACKAGE_ROOT` wins when set. Otherwise every candidate launcher is tried
/// (`PI_BIN`, `PATH`, then the platform search dirs), then the managed install
/// roots directly. Callers persist a success so later launches skip the search.
pub fn pi_package_root() -> Result<PathBuf, String> {
    if let Some(root) = env_package_root()? {
        return Ok(root);
    }

    let mut launchers = Vec::new();
    for bin in pi_bin_candidates() {
        if let Some(root) = pi_package_root_from(&bin) {
            return Ok(root);
        }
        launchers.push(bin);
    }
    for install in install_root_candidates() {
        if let Some(root) = managed_package_root(&install) {
            return Ok(root);
        }
    }

    Err(if launchers.is_empty() {
        "pi package not found (no pi on PATH or in the usual install dirs)".to_string()
    } else {
        let looked = launchers
            .iter()
            .take(3)
            .map(|bin| bin.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        format!("pi package not found from {looked}")
    })
}

/// The pi package root for a known path: the root itself, or a `pi` launcher
/// anywhere inside it. `None` when the path is not a pi install. Validates a
/// path saved by a previous launch without trusting it blindly.
pub fn pi_package_root_from(path: &Path) -> Option<PathBuf> {
    if is_pi_package(path) {
        return Some(path.to_path_buf());
    }
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(root) = walk_up_to_package_root(&real) {
        return Some(root);
    }
    // pi's managed launcher: `<agent>/bin/pi` → `<agent>/install/releases/<v>/…`.
    let dir = if real.is_dir() {
        real.as_path()
    } else {
        real.parent()?
    };
    dir.ancestors()
        .take(3)
        .find_map(|ancestor| managed_package_root(&ancestor.join("install")))
}

/// A `PI_PACKAGE_ROOT` value, validated. An explicitly set but invalid path is
/// an error rather than a silent fall-through, so a typo is visible.
fn env_package_root() -> Result<Option<PathBuf>, String> {
    let Some(value) = std::env::var_os(PI_PACKAGE_ROOT_ENV).filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let path = PathBuf::from(value);
    pi_package_root_from(&path)
        .map(Some)
        .ok_or_else(|| format!("{} is not a pi package root", path.display()))
}

/// Walk up from `start` to a directory whose `package.json` names the pi
/// package. Handles the npm/pnpm/bun global layout.
///
/// Windows npm exposes `pi.cmd` as a *sibling* of `node_modules` rather than a
/// symlink into the package, so each ancestor's own `node_modules` is checked
/// as well as the ancestor itself.
fn walk_up_to_package_root(start: &Path) -> Option<PathBuf> {
    // A path that is not on disk is not a pi install. Without this, any
    // nonexistent `<prefix>/pi` would resolve through `<prefix>/node_modules`
    // on the nested check below.
    if !start.exists() {
        return None;
    }
    let start = if start.is_dir() {
        start
    } else {
        start.parent()?
    };
    let mut dir = start.to_path_buf();
    for _ in 0..12 {
        if is_pi_package(&dir) {
            return Some(dir);
        }
        let nested = dir.join("node_modules").join(PI_PACKAGE_NAME);
        if is_pi_package(&nested) {
            return Some(nested);
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

fn is_pi_package(dir: &Path) -> bool {
    fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|value| {
            value
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .is_some_and(|name| name == PI_PACKAGE_NAME)
}

/// The package root inside a managed install dir (`…/.pi/agent/install`),
/// preferring the recorded `current-version` and falling back to the newest
/// release still carrying the pi package.
fn managed_package_root(install: &Path) -> Option<PathBuf> {
    let package = |version: &str| {
        install
            .join("releases")
            .join(version)
            .join("node_modules")
            .join(PI_PACKAGE_NAME)
    };
    if let Ok(raw) = fs::read_to_string(install.join("current-version")) {
        let version = raw.trim();
        if !version.is_empty() {
            let root = package(version);
            if is_pi_package(&root) {
                return Some(root);
            }
        }
    }
    let mut versions: Vec<String> = fs::read_dir(install.join("releases"))
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    versions.sort_by_key(|version| version_key(version));
    versions.iter().rev().find_map(|version| {
        let root = package(version);
        is_pi_package(&root).then_some(root)
    })
}

/// Managed-install roots to probe when no launcher could be resolved.
fn install_root_candidates() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(env) = std::env::var_os("PI_MANAGED_INSTALL_ROOT").filter(|value| !value.is_empty())
    {
        roots.push(PathBuf::from(env));
    }
    if let Some(home) = home_dir() {
        let root = home.join(".pi").join("agent").join("install");
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

/// `1.0.10` sorts after `1.0.9`, unlike a plain string compare.
fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// Install dirs probed for `pi` when it isn't on `PATH`: the absolute
/// [`PI_SEARCH_DIRS`], the home-relative [`HOME_SEARCH_DIRS`], and the
/// [`fallback_bin_dirs`] (on Windows, the npm/pnpm/bun global dirs and the
/// registry PATH).
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = PI_SEARCH_DIRS.iter().map(PathBuf::from).collect();
    if let Some(home) = home_dir() {
        dirs.extend(HOME_SEARCH_DIRS.iter().map(|sub| home.join(sub)));
    }
    dirs.extend(fallback_bin_dirs());
    dirs
}

/// Install dirs a GUI launch may not see on its own `PATH`, beyond the
/// Unix-style dirs every caller already probes. On Windows: the package- and
/// version-manager dirs, then the user's *current* PATH read from the
/// registry. A process keeps the PATH it was launched with, so a tool
/// installed (or a PATH entry added) after Orbit started would otherwise stay
/// invisible to the setup page's Refresh (issue #124). Empty elsewhere.
pub fn fallback_bin_dirs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut dirs = windows_search_dirs();
        dirs.extend(registry_path_dirs());
        dirs
    }
    #[cfg(not(windows))]
    Vec::new()
}

#[cfg(windows)]
fn windows_search_dirs() -> Vec<PathBuf> {
    windows_search_dirs_from(|name| std::env::var_os(name))
}

/// npm and friends put their global launchers under `%APPDATA%` or
/// `%LOCALAPPDATA%` on Windows, none of which appear in [`HOME_SEARCH_DIRS`];
/// Node.js itself lands wherever its Windows installer or package manager
/// puts it. Takes the variable lookup so tests can fake a Windows host.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_search_dirs_from(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let var = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let mut dirs = Vec::new();
    if let Some(appdata) = var("APPDATA") {
        dirs.push(appdata.join("npm"));
    }
    if let Some(local) = var("LOCALAPPDATA") {
        dirs.push(local.join("pnpm"));
        dirs.push(local.join("Volta").join("bin"));
        dirs.push(local.join("Yarn").join("bin"));
        dirs.push(local.join("mise").join("shims"));
        dirs.push(local.join("Programs").join("bun").join("bin"));
    }
    if let Some(profile) = var("USERPROFILE") {
        dirs.push(profile.join(".bun").join("bin"));
        dirs.push(profile.join(".volta").join("bin"));
    }
    // Scoop puts `apps\nodejs\current` itself on the user PATH rather than
    // shimming `node.exe`, for both user and global (`-g`) installs.
    let scoop = var("SCOOP").or_else(|| var("USERPROFILE").map(|p| p.join("scoop")));
    let scoop_global = var("SCOOP_GLOBAL").or_else(|| var("ProgramData").map(|p| p.join("scoop")));
    for root in [scoop, scoop_global].into_iter().flatten() {
        dirs.push(root.join("shims"));
        for app in ["nodejs", "nodejs-lts"] {
            dirs.push(root.join("apps").join(app).join("current"));
        }
    }
    // Chocolatey shims every package's executables into one bin dir.
    let choco =
        var("ChocolateyInstall").or_else(|| var("ProgramData").map(|p| p.join("chocolatey")));
    if let Some(choco) = choco {
        dirs.push(choco.join("bin"));
    }
    // nvm-windows links the active version here; it defaults to the same
    // `Program Files\nodejs` the official installer and winget use.
    if let Some(symlink) = var("NVM_SYMLINK") {
        dirs.push(symlink);
    }
    if let Some(program_files) = var("ProgramFiles") {
        dirs.push(program_files.join("nodejs"));
    }
    // fnm on Windows keeps `node.exe` directly in each version's
    // `installation` dir, with no `bin` beneath it.
    let fnm = var("FNM_DIR").or_else(|| var("APPDATA").map(|p| p.join("fnm")));
    if let Some(fnm) = fnm {
        dirs.extend(newest_version_bin(
            &fnm.join("node-versions"),
            Path::new("installation"),
        ));
    }
    dirs
}

/// The machine and user `Path` as the registry holds them *now*, system
/// first as Windows builds a new process's PATH. `%VAR%` references are
/// expanded against the process environment, then against the registry's own
/// variables — one a package manager just added (Scoop's `SCOOP`) is not in
/// a process environment that predates it.
#[cfg(windows)]
fn registry_path_dirs() -> Vec<PathBuf> {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
    const SYSTEM_ENVIRONMENT: &str =
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    let system = LOCAL_MACHINE.open(SYSTEM_ENVIRONMENT).ok();
    let user = CURRENT_USER.open("Environment").ok();
    let lookup = |name: &str| {
        std::env::var(name)
            .ok()
            .or_else(|| user.as_ref()?.get_string(name).ok())
            .or_else(|| system.as_ref()?.get_string(name).ok())
    };
    [system.as_ref(), user.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|key| key.get_string("Path").ok())
        .flat_map(|raw| std::env::split_paths(&expand_env_refs(&raw, lookup)).collect::<Vec<_>>())
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect()
}

/// Expand `%NAME%` references the way Windows expands a `REG_EXPAND_SZ`
/// value. An unknown name, an empty `%%` or an unpaired `%` is kept as
/// written.
#[cfg_attr(not(windows), allow(dead_code))]
fn expand_env_refs(value: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut expanded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        expanded.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            expanded.push_str(&rest[start..]);
            return expanded;
        };
        let name = &after[..end];
        match (!name.is_empty()).then(|| lookup(name)).flatten() {
            Some(found) => expanded.push_str(&found),
            None => expanded.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    expanded.push_str(rest);
    expanded
}

/// The user's home directory (`HOME`, falling back to `USERPROFILE`).
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

/// The PATH handed to a pi child: the resolved binary's dir plus common
/// install dirs prepended to whatever PATH the parent process has. Public so
/// every direct pi spawn (updater, version probe) resolves `node` from a
/// bundled `.app`, not just the RPC session.
pub fn augmented_path(bin_dir: Option<&Path>) -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = bin_dir {
        if !dir.as_os_str().is_empty() {
            dirs.push(dir.to_path_buf());
        }
    }
    dirs.extend(PATH_EXTRA_DIRS.iter().map(PathBuf::from));
    if let Some(home) = home_dir() {
        dirs.extend(home_bin_dirs(&home));
    }
    #[cfg(windows)]
    dirs.extend(windows_search_dirs());
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    // Last, so the PATH the app was launched with keeps precedence: a `node`
    // added to the user PATH since then (Scoop, issue #124) still resolves.
    #[cfg(windows)]
    dirs.extend(registry_path_dirs());
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// The home-relative dirs a GUI launch cannot see: the same install dirs
/// [`pi_bin_candidates`] probes, plus the `node` a version manager keeps
/// outside `PATH`. pi's launcher ends in `#!/usr/bin/env node`, so a child
/// PATH without one of these dies with `env: node: No such file or
/// directory` — instantly, and with nothing on stdout (issue #81).
fn home_bin_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = HOME_SEARCH_DIRS.iter().map(|sub| home.join(sub)).collect();
    // pi's managed installer ships its own node. Its launcher prepends that
    // dir itself, but every other pi invocation (update, mcp probe, patches)
    // needs it on PATH too.
    dirs.push(home.join(".local/share/pi-node/current/bin"));
    // nvm and fnm keep node under a version directory, not a stable path.
    // Newest first: an old node cannot run a current pi.
    dirs.extend(newest_version_bin(
        &home.join(".nvm/versions/node"),
        Path::new("bin"),
    ));
    for root in [
        home.join("Library/Application Support/fnm/node-versions"),
        home.join(".local/share/fnm/node-versions"),
    ] {
        dirs.extend(newest_version_bin(&root, Path::new("installation/bin")));
    }
    dirs.retain(|dir| dir.is_dir());
    dirs
}

/// The `bin` dir of the newest version under a version-manager root, when the
/// root exists. Versions are compared numerically: lexically `v9` sorts above
/// `v24`.
fn newest_version_bin(root: &Path, suffix: &Path) -> Option<PathBuf> {
    let mut newest: Option<(Vec<u64>, PathBuf)> = None;
    for entry in fs::read_dir(root).ok()?.flatten() {
        let version = version_key(&entry.file_name().to_string_lossy());
        if version.is_empty() {
            continue;
        }
        let dir = entry.path().join(suffix);
        if !dir.is_dir() {
            continue;
        }
        if newest.as_ref().is_none_or(|(best, _)| version > *best) {
            newest = Some((version, dir));
        }
    }
    newest.map(|(_, dir)| dir)
}

#[cfg(test)]
mod augmented_path_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_home() -> PathBuf {
        let unique = format!(
            "orbit-rpc-home-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let home = std::env::temp_dir().join(unique);
        fs::create_dir_all(&home).unwrap();
        home
    }

    /// A bundled `.app` cannot see nvm/fnm: their node lives under a version
    /// dir no `PATH` entry points at. pi's launcher is `#!/usr/bin/env node`,
    /// so the child PATH has to carry the newest one or pi dies before it can
    /// say why (issue #81).
    #[test]
    fn the_node_a_version_manager_hides_is_on_the_path() {
        let home = scratch_home();
        for version in ["v9.11.2", "v24.1.0"] {
            fs::create_dir_all(home.join(".nvm/versions/node").join(version).join("bin")).unwrap();
        }
        fs::create_dir_all(
            home.join("Library/Application Support/fnm/node-versions/v22.4.1/installation/bin"),
        )
        .unwrap();

        let dirs = home_bin_dirs(&home);
        assert!(
            dirs.contains(&home.join(".nvm/versions/node/v24.1.0/bin")),
            "the newest nvm node is offered: {dirs:?}"
        );
        assert!(
            !dirs.contains(&home.join(".nvm/versions/node/v9.11.2/bin")),
            "v9 sorts above v24 lexically but must not win: {dirs:?}"
        );
        assert!(dirs.contains(
            &home.join("Library/Application Support/fnm/node-versions/v22.4.1/installation/bin")
        ));
        let _ = fs::remove_dir_all(&home);
    }

    /// A Scoop Node.js is never shimmed: Scoop puts `apps\nodejs\current` on
    /// the user PATH instead, which a GUI launch may not have (issue #124).
    /// Chocolatey, the official installer and fnm each have their own dir.
    #[test]
    fn windows_node_installs_are_searched() {
        let home = scratch_home();
        let fnm = home.join("fnm/node-versions");
        for version in ["v20.11.0", "v26.13.1"] {
            fs::create_dir_all(fnm.join(version).join("installation")).unwrap();
        }
        let profile = PathBuf::from(r"C:\Users\me");
        let program_data = PathBuf::from(r"C:\ProgramData");
        let vars = |name: &str| -> Option<OsString> {
            match name {
                "USERPROFILE" => Some(profile.clone().into()),
                "ProgramData" => Some(program_data.clone().into()),
                "ProgramFiles" => Some(r"C:\Program Files".into()),
                "FNM_DIR" => Some(home.join("fnm").into()),
                // Set but empty is the same as unset.
                "SCOOP_GLOBAL" => Some(OsString::new()),
                _ => None,
            }
        };
        let dirs = windows_search_dirs_from(vars);
        for expected in [
            profile
                .join("scoop")
                .join("apps")
                .join("nodejs")
                .join("current"),
            profile
                .join("scoop")
                .join("apps")
                .join("nodejs-lts")
                .join("current"),
            profile.join("scoop").join("shims"),
            program_data
                .join("scoop")
                .join("apps")
                .join("nodejs")
                .join("current"),
            program_data.join("chocolatey").join("bin"),
            PathBuf::from(r"C:\Program Files").join("nodejs"),
            fnm.join("v26.13.1").join("installation"),
        ] {
            assert!(dirs.contains(&expected), "{expected:?} missing: {dirs:?}");
        }
        assert!(!dirs.contains(&fnm.join("v20.11.0").join("installation")));

        // An explicit `SCOOP` root replaces the default under the profile.
        let custom =
            |name: &str| -> Option<OsString> { (name == "SCOOP").then(|| r"D:\scoop".into()) };
        let dirs = windows_search_dirs_from(custom);
        assert!(dirs.contains(
            &PathBuf::from(r"D:\scoop")
                .join("apps")
                .join("nodejs")
                .join("current")
        ));
        assert!(
            !dirs.iter().any(|dir| dir.starts_with(&profile)),
            "{dirs:?}"
        );
        let _ = fs::remove_dir_all(&home);
    }

    /// Registry PATH entries are `REG_EXPAND_SZ`: `%SCOOP%` and friends have
    /// to be expanded before a dir can be probed, and anything unresolvable
    /// is kept verbatim rather than silently mangled.
    #[test]
    fn env_refs_expand_like_windows() {
        let lookup = |name: &str| match name {
            "SCOOP" => Some(r"C:\Users\me\scoop".to_string()),
            "SystemRoot" => Some(r"C:\Windows".to_string()),
            _ => None,
        };
        assert_eq!(
            expand_env_refs(r"%SCOOP%\apps\nodejs\current;%SystemRoot%\system32", lookup),
            r"C:\Users\me\scoop\apps\nodejs\current;C:\Windows\system32"
        );
        assert_eq!(
            expand_env_refs(r"%MISSING%\bin;%SCOOP%\shims", lookup),
            r"%MISSING%\bin;C:\Users\me\scoop\shims"
        );
        assert_eq!(expand_env_refs("100%", lookup), "100%");
        assert_eq!(expand_env_refs("a%%b", lookup), "a%%b");
        assert_eq!(expand_env_refs(r"C:\plain", lookup), r"C:\plain");
    }

    /// Only real dirs go on a child's PATH, and a home with no version
    /// manager is not an error.
    #[test]
    fn absent_install_dirs_are_skipped() {
        let home = scratch_home();
        assert!(home_bin_dirs(&home).is_empty());
        let _ = fs::remove_dir_all(&home);
    }
}

#[cfg(test)]
mod tmp_resolve_probe {
    use super::*;
    #[test]
    fn tmp_probe_resolve() {
        println!("PI_BIN_NAMES = {PI_BIN_NAMES:?}");
        println!("candidates = {:?}", pi_bin_candidates());
        println!("resolved = {}", resolve_pi_bin());
        println!("package_root = {:?}", pi_package_root());
    }
}

#[cfg(test)]
mod package_root_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_dir() -> PathBuf {
        let unique = format!(
            "orbit-rpc-package-root-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_pi_package(root: &Path) {
        fs::create_dir_all(root.join("dist").join("bundle")).unwrap();
        fs::write(
            root.join("package.json"),
            format!(r#"{{"name":"{PI_PACKAGE_NAME}","version":"0.0.0"}}"#),
        )
        .unwrap();
        fs::write(
            root.join("dist").join("bundle").join("cli.js"),
            "#!/usr/bin/env node",
        )
        .unwrap();
    }

    #[test]
    fn walks_up_to_an_npm_global_package() {
        let dir = scratch_dir();
        let root = dir
            .join("node_modules")
            .join("@earendil-works")
            .join("pi-coding-agent");
        write_pi_package(&root);
        let bin = root.join("dist").join("bundle").join("cli.js");

        assert_eq!(
            pi_package_root_from(&bin),
            Some(fs::canonicalize(&root).unwrap())
        );
        assert_eq!(pi_package_root_from(&dir.join("missing")), None);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resolves_a_managed_install_from_its_launcher() {
        // pi's managed layout: the launcher at <agent>/bin/pi is a script, not
        // inside node_modules, so the package is only reachable via
        // <agent>/install/current-version.
        let dir = scratch_dir();
        let agent = dir.join("agent");
        let bin = agent.join("bin").join("pi");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, "#!/bin/sh\n").unwrap();

        let root = agent
            .join("install")
            .join("releases")
            .join("1.0.4")
            .join("node_modules")
            .join(PI_PACKAGE_NAME);
        write_pi_package(&root);
        fs::write(agent.join("install").join("current-version"), "1.0.4\n").unwrap();

        assert_eq!(
            pi_package_root_from(&bin),
            Some(fs::canonicalize(&root).unwrap())
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn managed_uses_current_version_then_newest_release() {
        let dir = scratch_dir();
        let install = dir.join("install");
        fs::create_dir_all(&install).unwrap();
        let install = fs::canonicalize(&install).unwrap();
        let root = |version: &str| {
            install
                .join("releases")
                .join(version)
                .join("node_modules")
                .join(PI_PACKAGE_NAME)
        };
        write_pi_package(&root("1.0.3"));
        write_pi_package(&root("1.0.10"));

        // No current-version: the newest release wins, compared numerically so
        // `1.0.10` beats `1.0.9` rather than sorting as a string.
        assert_eq!(managed_package_root(&install), Some(root("1.0.10")));

        // current-version wins when present.
        fs::write(install.join("current-version"), "1.0.3").unwrap();
        assert_eq!(managed_package_root(&install), Some(root("1.0.3")));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn version_key_orders_numerically() {
        let mut versions = vec![
            "1.0.9".to_string(),
            "1.0.10".to_string(),
            "1.0.2".to_string(),
        ];
        versions.sort_by_key(|version| version_key(version));
        assert_eq!(versions, vec!["1.0.2", "1.0.9", "1.0.10"]);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod isolate_tests {
    use super::isolate_descriptors;

    /// Starting commands from many threads at once is what leaks a pipe: before
    /// `isolate_descriptors` about one child in fifty listed a stray one here.
    #[test]
    fn a_child_keeps_only_its_own_descriptors() {
        let workers: Vec<_> = (0..12)
            .map(|_| {
                std::thread::spawn(|| {
                    for _ in 0..60 {
                        let mut command = std::process::Command::new("/bin/ls");
                        command.arg("/dev/fd");
                        isolate_descriptors(&mut command);
                        let output = command.output().expect("ls runs");
                        let listed = String::from_utf8_lossy(&output.stdout).into_owned();
                        // Its own three, the directory it reads, and that
                        // directory's `/dev/fd` handle.
                        assert!(
                            listed.lines().all(|fd| fd.parse::<u32>().is_ok_and(|fd| fd <= 4)),
                            "stray descriptors: {listed}"
                        );
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().expect("no stray descriptor");
        }
    }

    /// A program that does not exist still reports so: the pipe `std` uses for
    /// that is one of the descriptors walked.
    #[test]
    fn a_failed_start_is_still_an_error() {
        let mut command = std::process::Command::new("/nonexistent/orbit-test");
        isolate_descriptors(&mut command);
        assert!(command.spawn().is_err());
    }
}
