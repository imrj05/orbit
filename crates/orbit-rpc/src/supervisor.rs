//! Unix-only native supervisor for durable remote pi sessions (OPI-66).
//!
//! The supervisor owns one `pi --mode rpc` child for one run. It drains the
//! child's stdout/stderr even while no client is attached, keeps a bounded
//! replay ring of stdout lines, and exposes an owner-only Unix socket. A
//! client attaches to that socket, proves the run identity, replays the events
//! it missed, and then writes commands. The child is never spawned by an
//! attach: the caller starts this supervisor explicitly, with the child
//! command after `--` (normally an `exec` script).
//!
//! ## Wire protocol
//!
//! LF-delimited JSON envelopes, `"v":1`. Client frames larger than
//! [`MAX_FRAME_BYTES`] are rejected. Envelopes are deliberately separate from
//! pi's unchanged RPC lines, which travel as strings in `event.line`.
//!
//! Client to supervisor:
//!
//! ```jsonc
//! {"v":1,"type":"hello","run_id":"…","workspace":"/canonical/path","trust":"trusted","last_seq":12}
//! {"v":1,"type":"command","key":"stable-unique-key","line":"{\"type\":\"get_state\"}"}
//! {"v":1,"type":"detach"}
//! {"v":1,"type":"stop"}
//! {"v":1,"type":"ping"}
//! ```
//!
//! Supervisor to client:
//!
//! ```jsonc
//! {"v":1,"type":"hello","run_id":"…","protocol":1,"pid":123,"child_pid":124,
//!  "session_id":"…","next_seq":13,"oldest_seq":1,"replay_gap":false,"snapshots":true}
//! {"v":1,"type":"snapshot","id":"…","session_id":"…","active":true,
//!  "queue":null,"partial":null,"requests":[]}
//! {"v":1,"type":"event","seq":12,"line":"{…pi JSON…}"}
//! {"v":1,"type":"accepted","key":"…","duplicate":false}
//! {"v":1,"type":"error","code":"…","message":"…"}
//! {"v":1,"type":"pong"}
//! {"v":1,"type":"exit","code":0}
//! {"v":1,"type":"stderr","line":"…"}
//! ```
//!
//! Sequence numbers start at 1 and increase by one per retained stdout line.
//! `next_seq` is the next number that will be assigned; `oldest_seq` is the
//! oldest line still in the replay ring (or `next_seq` when the ring is empty).
//! On hello, `last_seq` asks for events after that sequence. If the requested
//! continuation has fallen out of the ring, or is ahead of the supervisor,
//! `replay_gap` is true; the client must rebuild from pi's own state instead
//! of treating the replay as complete. Without `last_seq`, all retained events
//! are replayed; `replay_gap` reports whether any earlier events were evicted.
//! Each fresh get_messages success is immediately followed by its snapshot.
//! A recovered client discards history through this pair, then drains live events.
//!
//! ## Security model
//!
//! There is no TCP listener and no implicit attach/start. The run directory is
//! created owner-only (0700); the socket is 0600 inside it. Before every
//! accept the supervisor checks that the run directory and socket are still
//! the same owner-only filesystem objects it created. On Unix, a 0600 socket
//! inside a 0700 directory is reachable only by the same uid (and root), so
//! this filesystem ownership check is the peer-uid check; the prototype does
//! not use `SO_PEERCRED`, which would require libc. A peer that is a different
//! non-root uid cannot traverse the directory or open the socket. Replacing
//! the socket or loosening either mode makes the supervisor stop accepting.
//!
//! One writer is admitted at a time. A second concurrent hello is rejected
//! with an error; after the current writer disconnects, a new hello may
//! attach. Every accepted hello advances a generation, invalidating any
//! writer state from an older generation before commands are accepted.
//!
//! ## Run directory files
//!
//! * [`METADATA_FILE`] (`run.json`) — atomic 0600 snapshot of the run identity
//!   and live/exited state.
//! * [`SOCKET_FILE`] (`supervisor.sock`) — 0600 Unix listener.
//!
//! ## CLI
//!
//! ```text
//! orbit-supervisor --run-dir DIR --run-id ID --workspace DIR \
//!     --trust trusted|untrusted [--session-id ID] [--ring-bytes N] \
//!     [--stderr-bytes N] [--stderr-lines N] -- COMMAND [ARG...]
//! ```

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// Envelope/protocol version. Every frame carries `"v": 1`.
pub const PROTOCOL_VERSION: u32 = 1;
/// Largest client-to-supervisor envelope payload accepted, excluding the LF.
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// Default stdout replay ring budget in bytes (line bytes plus entry overhead).
pub const DEFAULT_RING_BYTES: usize = 8 * 1024 * 1024;
/// Default stderr tail budget in bytes (line bytes plus entry overhead).
pub const DEFAULT_STDERR_TAIL_BYTES: usize = 64 * 1024;
/// Default maximum number of stderr lines retained for an attaching client.
pub const DEFAULT_STDERR_TAIL_LINES: usize = 256;
/// Metadata snapshot filename inside the private run directory.
pub const METADATA_FILE: &str = "run.json";
/// Unix socket filename inside the private run directory.
pub const SOCKET_FILE: &str = "supervisor.sock";
/// Durable command-acceptance journal, one metadata record per line.
pub const COMMANDS_FILE: &str = "commands.jsonl";
/// Maximum command dedupe key length.
pub const MAX_COMMAND_KEY_BYTES: usize = 1024;

/// Per-entry accounting overhead, so even empty lines cannot make the bounded
/// rings grow without bound.
const ENTRY_OVERHEAD: usize = 64;
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const IO_DRAIN_GRACE: Duration = Duration::from_secs(5);
const WRITER_FLUSH_GRACE: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// The project-trust decision bound to a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    Untrusted,
}

impl Trust {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Untrusted => "untrusted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "trusted" => Some(Self::Trusted),
            "untrusted" => Some(Self::Untrusted),
            _ => None,
        }
    }
}

/// Everything needed to start one supervised child.
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    /// Private run directory. Created with mode 0700 when absent.
    pub run_dir: PathBuf,
    /// Unique run identity; hello must match it exactly.
    pub run_id: String,
    /// Workspace the child runs in and hello must match canonically.
    pub workspace: PathBuf,
    /// Trust decision bound to this run.
    pub trust: Trust,
    /// Child argv, without a shell. The caller normally passes an exec script.
    pub command: Vec<OsString>,
    /// Initial pi session id, if the caller already knows it.
    pub session_id: Option<String>,
    /// Stdout replay ring budget.
    pub ring_bytes: usize,
    /// Stderr tail byte budget.
    pub stderr_tail_bytes: usize,
    /// Stderr tail line budget.
    pub stderr_tail_lines: usize,
}

impl SupervisorConfig {
    fn validate(&self) -> Result<()> {
        if self.run_id.is_empty()
            || self.run_id.len() > 256
            || self.run_id.contains('/')
            || self.run_id.chars().any(char::is_control)
        {
            bail!("run id must be 1..=256 non-control bytes and contain no '/'");
        }
        if self.command.is_empty() {
            bail!("a child command is required after --");
        }
        if self.ring_bytes == 0 || self.ring_bytes > 1024 * 1024 * 1024 {
            bail!("ring size must be between 1 byte and 1 GiB");
        }
        if self.stderr_tail_bytes == 0 || self.stderr_tail_bytes > 256 * 1024 * 1024 {
            bail!("stderr tail size must be between 1 byte and 256 MiB");
        }
        if self.stderr_tail_lines == 0 || self.stderr_tail_lines > 1_000_000 {
            bail!("stderr tail line count must be between 1 and 1,000,000");
        }
        Ok(())
    }
}

/// CLI help text, also printed by `--help`.
pub const USAGE: &str = "Usage: orbit-supervisor --run-dir DIR --run-id ID --workspace DIR \
--trust trusted|untrusted [--session-id ID] [--ring-bytes N] \
[--stderr-bytes N] [--stderr-lines N] -- COMMAND [ARG...]

Unix-only native supervisor for one pi RPC child. The run directory is
created 0700 and holds run.json and supervisor.sock. The child is never
started by an attach.";

/// Parse CLI arguments and run the supervisor. Returns the child's exit code.
pub fn run_from_args<I, S>(args: I) -> Result<i32>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    match parse_args(args)? {
        Some(config) => run(config),
        None => Ok(0),
    }
}

/// Start a supervisor in the background and return once its private socket
/// accepts a same-user connection. The launcher exits; the supervisor and the
/// agent do not depend on its lifetime.
///
/// `args` is the same argument list accepted by [`run_from_args`]. A separate
/// mode, [`bridge_from_args`], carries SSH stdio to an already-running socket.
pub fn launch_from_args<I, S>(args: I) -> Result<i32>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let config =
        parse_args(args.clone())?.ok_or_else(|| anyhow!("launch needs a child command"))?;
    let run_dir = config.run_dir.clone();
    fs::create_dir_all(&run_dir).with_context(|| format!("create {}", run_dir.display()))?;
    let _ = fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700));
    let log_path = run_dir.join("launch.log");
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| format!("open {}", log_path.display()))?;
    let _ = log.set_permissions(fs::Permissions::from_mode(0o600));
    let executable = std::env::current_exe().context("find orbit-supervisor")?;
    // Put the agent in its own session. SSH may signal the launcher's process
    // group when the connection ends; a separate session (and no controlling
    // terminal) is what makes "transport lost" different from "agent stopped".
    // util-linux setsid --fork is available on the Linux hosts Orbit targets.
    // Elsewhere fall back to nohup, which at least ignores SIGHUP.
    let detached = Path::new("/usr/bin/setsid").exists();
    let mut launcher = if detached {
        let mut command = Command::new("/usr/bin/setsid");
        command.arg("--fork").arg(&executable);
        command
    } else if Path::new("/usr/bin/nohup").exists() {
        let mut command = Command::new("/usr/bin/nohup");
        command.arg(&executable);
        command
    } else {
        Command::new(&executable)
    };
    let mut child = launcher
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log))
        .spawn()
        .context("start orbit-supervisor")?;

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut launcher_status = None;
    loop {
        if launcher_status.is_none() {
            launcher_status = child.try_wait().context("poll orbit-supervisor")?;
        }
        if let Some(status) = launcher_status {
            if !detached && !status.success() {
                bail!(
                    "orbit-supervisor exited during startup ({status}); see {}",
                    log_path.display()
                );
            }
        }
        let metadata_ready = fs::read(run_dir.join(METADATA_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(|meta| meta.get("state").and_then(Value::as_str) == Some("live"))
            .filter(|meta| {
                meta.get("run_id").and_then(Value::as_str) == Some(config.run_id.as_str())
            });
        let socket_ready = UnixStream::connect(run_dir.join(SOCKET_FILE)).is_ok();
        if let (Some(meta), true) = (metadata_ready, socket_ready) {
            println!(
                "{}",
                serde_json::json!({
                    "type": "supervisor_started",
                    "protocol": PROTOCOL_VERSION,
                    "run_id": config.run_id,
                    "pid": meta.get("pid").cloned().unwrap_or(Value::Null),
                    "child_pid": meta.get("child_pid").cloned().unwrap_or(Value::Null),
                    "socket": run_dir.join(SOCKET_FILE),
                    "workspace": config.workspace,
                    "trust": config.trust.as_str(),
                })
            );
            return Ok(0);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "timed out waiting for orbit-supervisor to start; see {}",
                log_path.display()
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Connect this process's stdio to an already-running supervisor's Unix
/// socket. SSH runs this as a disposable bridge; when it dies, the supervised
/// agent keeps running. This function never starts or stops the child.
pub fn bridge_from_args<I, S>(args: I) -> Result<i32>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let mut run_dir: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].to_str() {
            Some("--run-dir") => {
                i += 1;
                run_dir = args.get(i).map(PathBuf::from);
            }
            Some(other) => bail!("unknown bridge argument: {other}"),
            None => bail!("bridge arguments must be UTF-8"),
        }
        i += 1;
    }
    let run_dir = run_dir.unwrap_or(default_run_dir("unused")?);
    let socket = UnixStream::connect(run_dir.join(SOCKET_FILE))
        .with_context(|| format!("connect to supervisor at {}", run_dir.display()))?;
    let mut to_socket = socket.try_clone()?;
    let from_socket = socket.try_clone()?;
    let stdout = Arc::new(Mutex::new(io::stdout()));
    // A disconnected SSH client may leave its remote command's stdin open.
    // A periodic stdout write gives a dead channel something to reject, so
    // the disposable bridge (and its writer) goes away instead of stranding
    // the supervisor's single attachment slot.
    let heartbeat = Arc::clone(&stdout);
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(2));
        let mut out = heartbeat.lock().unwrap_or_else(|p| p.into_inner());
        if out
            .write_all(b"{\"v\":1,\"type\":\"bridge_ping\"}\n")
            .and_then(|()| out.flush())
            .is_err()
        {
            std::process::exit(0);
        }
    });
    let writer = thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let _ = io::copy(&mut stdin, &mut to_socket);
        // FIN after the final command lets the supervisor detach promptly;
        // an explicit stop keeps its writer alive long enough to answer exit.
        let _ = to_socket.shutdown(Shutdown::Write);
    });
    let reader_stdout = Arc::clone(&stdout);
    let reader = thread::spawn(move || {
        let mut reader = BufReader::new(from_socket);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let mut out = reader_stdout.lock().unwrap_or_else(|p| p.into_inner());
                    if out.write_all(&line).and_then(|()| out.flush()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let _ = writer.join();
    // Shutting our read side as soon as stdin closes would cut off the
    // stop/exit response. The writer above sent FIN; the supervisor sees it,
    // answers, then closes.
    let _ = reader.join();
    Ok(0)
}

/// Run one supervisor until the child exits and its final state is durable.
/// Returns the child's exit code (128 + signal when it was signalled).
pub fn run(config: SupervisorConfig) -> Result<i32> {
    config.validate()?;
    let workspace = fs::canonicalize(&config.workspace).with_context(|| {
        format!(
            "workspace {} cannot be resolved",
            config.workspace.display()
        )
    })?;
    if !workspace.is_dir() {
        bail!("workspace {} is not a directory", workspace.display());
    }
    let (run_dir, owner_uid) = prepare_run_dir(&config.run_dir)?;
    let metadata_path = run_dir.join(METADATA_FILE);
    let socket_path = run_dir.join(SOCKET_FILE);
    let journal_path = run_dir.join(COMMANDS_FILE);
    let accepted_keys = load_command_journal(&journal_path, owner_uid)?;

    let previous = check_existing_metadata(&metadata_path, owner_uid, &config, &workspace)?;
    let initial_session_id = config.session_id.clone().or_else(|| match previous {
        Some((state, session_id)) if state == "live" => session_id,
        _ => None,
    });
    let (listener, socket_id) = bind_socket(&socket_path, owner_uid)?;

    let mut child = match spawn_child(&config, &workspace) {
        Ok(child) => child,
        Err(err) => {
            remove_socket_parts(&socket_path, owner_uid, Some(socket_id));
            return Err(err);
        }
    };
    let child_pid = child.id();
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let initial = MetadataSnapshot {
        protocol: PROTOCOL_VERSION,
        run_id: config.run_id.clone(),
        pid: std::process::id(),
        child_pid,
        workspace: workspace.to_string_lossy().into_owned(),
        trust: config.trust.as_str(),
        state: RunState::Live.as_str(),
        exit_code: None,
        session_id: initial_session_id.clone(),
    };
    if let Err(err) = write_metadata_snapshot_file(&metadata_path, &initial) {
        let _ = child.kill();
        let _ = child.wait();
        remove_socket_parts(&socket_path, owner_uid, Some(socket_id));
        return Err(err).context("write initial run metadata");
    }

    let shared = Arc::new(Shared {
        run_dir,
        socket_path,
        metadata_path,
        owner_uid,
        socket_id,
        run_id: config.run_id.clone(),
        workspace,
        trust: config.trust,
        pid: std::process::id(),
        child_pid,
        ring_limit: config.ring_bytes,
        stderr_limit: config.stderr_tail_bytes,
        stderr_line_limit: config.stderr_tail_lines,
        state: Mutex::new(State::new(initial_session_id, accepted_keys)),
        cv: Condvar::new(),
        metadata_io: Mutex::new(()),
        stdin: Mutex::new(stdin),
        child: Mutex::new(child),
        next_conn_id: AtomicU64::new(1),
    });

    if let Err(err) = spawn_io_threads(&shared, stdout, stderr) {
        request_stop(&shared);
        remove_socket(&shared);
        return Err(err);
    }

    let accept_result = accept_loop(&shared, &listener);
    if let Err(err) = &accept_result {
        eprintln!("orbit-supervisor: accept loop stopped: {err:#}");
        request_stop(&shared);
    }

    // The waiter writes the exited state before finalizing. If the accept loop
    // failed, request_stop above still lets that happen.
    if !wait_for_exit(&shared, Duration::from_secs(10)) {
        request_stop(&shared);
        wait_for_exit(&shared, Duration::from_secs(2));
    }
    wait_for_writer_flush(&shared, WRITER_FLUSH_GRACE);

    let code = {
        let state = lock(&shared.state);
        state.exit_code.unwrap_or(0)
    };
    remove_socket(&shared);
    accept_result.map(|()| code)
}

struct Shared {
    run_dir: PathBuf,
    socket_path: PathBuf,
    metadata_path: PathBuf,
    owner_uid: u32,
    socket_id: (u64, u64),
    run_id: String,
    workspace: PathBuf,
    trust: Trust,
    pid: u32,
    child_pid: u32,
    ring_limit: usize,
    stderr_limit: usize,
    stderr_line_limit: usize,
    state: Mutex<State>,
    cv: Condvar,
    /// Serializes metadata snapshot+write. Lock order is metadata_io -> state.
    metadata_io: Mutex<()>,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Child>,
    next_conn_id: AtomicU64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunState {
    Live,
    Exited,
}

impl RunState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Exited => "exited",
        }
    }
}

struct EventEntry {
    seq: u64,
    line: Vec<u8>,
}

struct Attached {
    conn_id: u64,
    generation: u64,
    tx: mpsc::Sender<Outbound>,
    alive: Arc<AtomicBool>,
    min_generation: Arc<AtomicU64>,
}

struct LocalWriter {
    conn_id: u64,
    generation: u64,
    tx: mpsc::Sender<Outbound>,
}

struct Outbound {
    generation: u64,
    payload: OutboundPayload,
}

enum OutboundPayload {
    Frame(Vec<u8>),
    Close,
}

/// State not present in pi's get_messages. Kept in memory, independently of
/// ring eviction. pi's blocking UI methods are answered by request id.
#[derive(Default)]
struct LiveTurn {
    active: bool,
    queue: Value,
    partial: Value,
    requests: HashMap<String, (Value, Option<Instant>)>,
}

impl LiveTurn {
    fn expire(&mut self) {
        let now = Instant::now();
        self.requests
            .retain(|_, (_, until)| until.is_none_or(|t| t > now));
    }

    fn observe(&mut self, event: &Value) {
        match event["type"].as_str().unwrap_or_default() {
            "agent_start" => self.active = true,
            "agent_settled" => *self = Self::default(),
            "turn_start" => self.requests.clear(),
            "queue_update" => self.queue = event.clone(),
            "message_start" | "message_update" if event["message"]["role"] == "assistant" => {
                self.partial = event["message"].clone();
            }
            "message_end" => self.partial = Value::Null,
            "extension_ui_request"
                if matches!(
                    event["method"].as_str(),
                    Some("select" | "input" | "confirm" | "editor")
                ) =>
            {
                if let Some(id) = event["id"].as_str().filter(|id| !id.is_empty()) {
                    self.expire();
                    let until = event["timeout"]
                        .as_u64()
                        .filter(|ms| *ms > 0)
                        .and_then(|ms| Instant::now().checked_add(Duration::from_millis(ms)));
                    self.requests.insert(id.to_owned(), (event.clone(), until));
                }
            }
            "response"
                if event["success"] == true
                    && matches!(
                        event["command"].as_str(),
                        Some("switch_session" | "new_session")
                    ) =>
            {
                *self = Self::default()
            }
            _ => {}
        }
    }
}

struct State {
    turn: LiveTurn,
    next_seq: u64,
    ring: VecDeque<EventEntry>,
    ring_bytes: usize,
    stderr_tail: VecDeque<Vec<u8>>,
    stderr_bytes: usize,
    session_id: Option<String>,
    writer: Option<Attached>,
    generation: u64,
    accepted_keys: HashMap<String, u64>,
    run_state: RunState,
    exit_code: Option<i32>,
    stop_requested: bool,
    accepting: bool,
    exit_finalized: bool,
    stdout_done: bool,
    stderr_done: bool,
}

impl State {
    fn new(session_id: Option<String>, accepted_keys: HashMap<String, u64>) -> Self {
        Self {
            turn: LiveTurn::default(),
            next_seq: 1,
            ring: VecDeque::new(),
            ring_bytes: 0,
            stderr_tail: VecDeque::new(),
            stderr_bytes: 0,
            session_id,
            writer: None,
            generation: 0,
            accepted_keys,
            run_state: RunState::Live,
            exit_code: None,
            stop_requested: false,
            accepting: true,
            exit_finalized: false,
            stdout_done: false,
            stderr_done: false,
        }
    }

    fn oldest_seq(&self) -> u64 {
        self.ring.front().map_or(self.next_seq, |entry| entry.seq)
    }

    fn snapshot(&self, shared: &Shared) -> MetadataSnapshot {
        MetadataSnapshot {
            protocol: PROTOCOL_VERSION,
            run_id: shared.run_id.clone(),
            pid: shared.pid,
            child_pid: shared.child_pid,
            workspace: shared.workspace.to_string_lossy().into_owned(),
            trust: shared.trust.as_str(),
            state: self.run_state.as_str(),
            exit_code: self.exit_code,
            session_id: self.session_id.clone(),
        }
    }
}

#[derive(Serialize)]
struct MetadataSnapshot {
    protocol: u32,
    run_id: String,
    pid: u32,
    child_pid: u32,
    workspace: String,
    trust: &'static str,
    state: &'static str,
    exit_code: Option<i32>,
    session_id: Option<String>,
}

struct AttachError {
    code: &'static str,
    message: String,
}

impl AttachError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn parse_args(args: Vec<OsString>) -> Result<Option<SupervisorConfig>> {
    let mut run_dir: Option<PathBuf> = None;
    let mut run_id: Option<String> = None;
    let mut workspace: Option<PathBuf> = None;
    let mut trust: Option<Trust> = None;
    let mut session_id: Option<String> = None;
    let mut ring_bytes = DEFAULT_RING_BYTES;
    let mut stderr_tail_bytes = DEFAULT_STDERR_TAIL_BYTES;
    let mut stderr_tail_lines = DEFAULT_STDERR_TAIL_LINES;
    let mut command: Option<Vec<OsString>> = None;

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            command = Some(args[i + 1..].to_vec());
            break;
        }
        let text = arg
            .to_str()
            .ok_or_else(|| anyhow!("arguments before -- must be UTF-8"))?;
        let (flag, inline) = match text.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (text, None),
        };
        let mut value = |name: &str| -> Result<OsString> {
            if let Some(value) = inline {
                return Ok(OsString::from(value));
            }
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| anyhow!("{name} needs a value"))
        };
        match flag {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--run-dir" => run_dir = Some(PathBuf::from(value("--run-dir")?)),
            "--run-id" => {
                run_id = Some(
                    value("--run-id")?
                        .to_str()
                        .ok_or_else(|| anyhow!("run id must be UTF-8"))?
                        .to_owned(),
                )
            }
            "--workspace" => workspace = Some(PathBuf::from(value("--workspace")?)),
            "--trust" => {
                let raw = value("--trust")?;
                let raw = raw.to_str().ok_or_else(|| anyhow!("trust must be UTF-8"))?;
                trust = Some(
                    Trust::parse(raw)
                        .ok_or_else(|| anyhow!("trust must be trusted or untrusted"))?,
                );
            }
            "--session-id" => {
                session_id = Some(
                    value("--session-id")?
                        .to_str()
                        .ok_or_else(|| anyhow!("session id must be UTF-8"))?
                        .to_owned(),
                )
            }
            "--ring-bytes" => ring_bytes = parse_usize(value("--ring-bytes")?, "--ring-bytes")?,
            "--stderr-bytes" => {
                stderr_tail_bytes = parse_usize(value("--stderr-bytes")?, "--stderr-bytes")?
            }
            "--stderr-lines" => {
                stderr_tail_lines = parse_usize(value("--stderr-lines")?, "--stderr-lines")?
            }
            "--protocol" => {
                let protocol = parse_usize(value("--protocol")?, "--protocol")?;
                if protocol != PROTOCOL_VERSION as usize {
                    bail!("unsupported protocol {protocol}; this build speaks {PROTOCOL_VERSION}");
                }
            }
            _ => bail!("unknown argument: {flag}\n{USAGE}"),
        }
        i += 1;
    }

    let command = command.ok_or_else(|| anyhow!("child command after -- is required\n{USAGE}"))?;
    if command.is_empty() {
        bail!("child command after -- is required");
    }
    let run_id = run_id.ok_or_else(|| anyhow!("--run-id is required\n{USAGE}"))?;
    let workspace = workspace.ok_or_else(|| anyhow!("--workspace is required\n{USAGE}"))?;
    let trust = trust.ok_or_else(|| anyhow!("--trust is required\n{USAGE}"))?;
    let run_dir = match run_dir {
        Some(dir) => dir,
        None => default_run_dir(&run_id)?,
    };

    Ok(Some(SupervisorConfig {
        run_dir,
        run_id,
        workspace,
        trust,
        command,
        session_id,
        ring_bytes,
        stderr_tail_bytes,
        stderr_tail_lines,
    }))
}

fn parse_usize(value: OsString, flag: &str) -> Result<usize> {
    value
        .to_str()
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| anyhow!("{flag} needs a non-negative integer"))
}

fn default_run_dir(run_id: &str) -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("ORBIT_SUPERVISOR_RUN_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME")
        .ok_or_else(|| anyhow!("HOME is not set; pass --run-dir explicitly"))?;
    Ok(PathBuf::from(home)
        .join(".orbit-pi")
        .join("runs")
        .join(run_id))
}

fn prepare_run_dir(path: &Path) -> Result<(PathBuf, u32)> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_dir() {
                bail!("run directory {} is not a real directory", path.display());
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder
                .create(path)
                .with_context(|| format!("create run directory {}", path.display()))?;
        }
        Err(err) => return Err(err).context("inspect run directory"),
    }

    let run_dir = fs::canonicalize(path).context("canonicalize run directory")?;
    let meta = fs::symlink_metadata(&run_dir).context("inspect run directory")?;
    if !meta.file_type().is_dir() {
        bail!(
            "run directory {} is not a real directory",
            run_dir.display()
        );
    }
    fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("chmod 0700 {}", run_dir.display()))?;

    // A file we create is owned by our effective uid. Compare the directory to
    // it rather than trusting a path supplied by the caller.
    let probe = run_dir.join(format!(
        ".owner-probe-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&probe)
        .with_context(|| format!("create ownership probe in {}", run_dir.display()))?;
    let our_uid = file.metadata().context("stat ownership probe")?.uid();
    drop(file);
    let _ = fs::remove_file(&probe);

    let meta = fs::symlink_metadata(&run_dir).context("inspect run directory")?;
    if meta.uid() != our_uid {
        bail!(
            "run directory {} is owned by another user",
            run_dir.display()
        );
    }
    if meta.mode() & 0o777 != 0o700 {
        bail!("run directory {} is not owner-only 0700", run_dir.display());
    }
    Ok((run_dir, our_uid))
}

fn load_command_journal(path: &Path, owner_uid: u32) -> Result<HashMap<String, u64>> {
    let mut entries = HashMap::new();
    let mut bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(entries),
        Err(err) => return Err(err).context("read supervisor command journal"),
    };
    if bytes.len() > 16 * 1024 * 1024 {
        bail!("supervisor command journal exceeds 16 MiB");
    }
    let meta = fs::symlink_metadata(path).context("inspect supervisor command journal")?;
    if !meta.file_type().is_file() || meta.uid() != owner_uid || meta.mode() & 0o777 != 0o600 {
        bail!("supervisor command journal is not an owner-only regular file");
    }
    // A partial final line can only be an interrupted, unaccepted write: the
    // record is synced before any command is forwarded.
    if !bytes.ends_with(b"\n") {
        if let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') {
            bytes.truncate(end + 1);
        } else {
            bytes.clear();
        }
    }
    for line in bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let value: Value = serde_json::from_slice(line)
            .context("supervisor command journal is corrupt; refusing to reuse the run")?;
        let key = value
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("supervisor command journal has no key"))?;
        let hash = value
            .get("hash")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow!("supervisor command journal has no hash"))?;
        entries.insert(key.to_owned(), hash);
    }
    Ok(entries)
}

fn command_hash(line: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    line.hash(&mut hasher);
    hasher.finish()
}

fn record_acceptance(shared: &Shared, key: &str, hash: u64) -> io::Result<()> {
    let path = shared.run_dir.join(COMMANDS_FILE);
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() || meta.uid() != shared.owner_uid || meta.mode() & 0o777 != 0o600
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "command journal ownership or mode changed",
        ));
    }
    let line = serde_json::to_vec(&json!({ "key": key, "hash": hash }))
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    file.write_all(&line)?;
    file.write_all(b"\n")?;
    file.sync_data()
}

fn check_existing_metadata(
    path: &Path,
    owner_uid: u32,
    config: &SupervisorConfig,
    workspace: &Path,
) -> Result<Option<(String, Option<String>)>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).context("read existing run metadata"),
    };
    let meta = fs::symlink_metadata(path).context("inspect existing run metadata")?;
    if !meta.file_type().is_file() || meta.uid() != owner_uid {
        bail!("existing run metadata is not an owner-only regular file");
    }
    if meta.mode() & 0o777 != 0o600 {
        bail!("existing run metadata is not mode 0600");
    }
    let value: Value = serde_json::from_slice(&bytes)
        .context("existing run metadata is not valid JSON; refusing to reuse the run")?;
    if value.get("run_id").and_then(Value::as_str) != Some(config.run_id.as_str()) {
        bail!("run directory belongs to a different run id");
    }
    let expected_workspace = workspace.to_string_lossy();
    if value.get("workspace").and_then(Value::as_str) != Some(expected_workspace.as_ref()) {
        bail!("run directory belongs to a different workspace");
    }
    if value.get("trust").and_then(Value::as_str) != Some(config.trust.as_str()) {
        bail!("run directory belongs to a different trust decision");
    }
    let state = value
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let session_id = value
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(Some((state, session_id)))
}

fn bind_socket(path: &Path, owner_uid: u32) -> Result<(UnixListener, (u64, u64))> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_socket() || meta.uid() != owner_uid {
                bail!("refusing to replace a socket not owned by this user");
            }
            match UnixStream::connect(path) {
                Ok(stream) => {
                    let _ = stream.shutdown(Shutdown::Both);
                    bail!("run already has a live supervisor socket");
                }
                Err(_) => {
                    fs::remove_file(path).context("remove stale supervisor socket")?;
                }
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err).context("inspect supervisor socket"),
    }

    let listener =
        UnixListener::bind(path).with_context(|| format!("bind Unix socket {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("chmod 0600 {}", path.display()))?;
    let meta = fs::symlink_metadata(path).context("inspect bound supervisor socket")?;
    if !meta.file_type().is_socket() || meta.uid() != owner_uid || meta.mode() & 0o777 != 0o600 {
        let _ = fs::remove_file(path);
        bail!("bound supervisor socket is not an owner-only 0600 socket");
    }
    Ok((listener, (meta.dev(), meta.ino())))
}

fn verify_socket_access(
    run_dir: &Path,
    socket_path: &Path,
    owner_uid: u32,
    socket_id: (u64, u64),
) -> Result<()> {
    let dir = fs::symlink_metadata(run_dir).context("run directory disappeared")?;
    if !dir.file_type().is_dir() || dir.uid() != owner_uid || dir.mode() & 0o777 != 0o700 {
        bail!("run directory ownership or permissions changed");
    }
    let socket = fs::symlink_metadata(socket_path).context("supervisor socket disappeared")?;
    if !socket.file_type().is_socket()
        || socket.uid() != owner_uid
        || socket.mode() & 0o777 != 0o600
    {
        bail!("supervisor socket ownership or permissions changed");
    }
    if (socket.dev(), socket.ino()) != socket_id {
        bail!("supervisor socket was replaced");
    }
    Ok(())
}

fn remove_socket(shared: &Shared) {
    remove_socket_parts(
        &shared.socket_path,
        shared.owner_uid,
        Some(shared.socket_id),
    );
}

fn remove_socket_parts(path: &Path, owner_uid: u32, socket_id: Option<(u64, u64)>) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if !meta.file_type().is_socket() || meta.uid() != owner_uid {
        return;
    }
    if let Some(socket_id) = socket_id {
        if (meta.dev(), meta.ino()) != socket_id {
            return;
        }
    }
    let _ = fs::remove_file(path);
}

fn write_metadata_snapshot_file(path: &Path, snapshot: &MetadataSnapshot) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(snapshot)?;
    bytes.push(b'\n');
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(METADATA_FILE);
    let temp = path.with_file_name(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn write_metadata_snapshot(shared: &Shared, snapshot: &MetadataSnapshot) {
    if let Err(err) = write_metadata_snapshot_file(&shared.metadata_path, snapshot) {
        eprintln!("orbit-supervisor: metadata update failed: {err:#}");
    }
}

fn spawn_child(config: &SupervisorConfig, workspace: &Path) -> Result<Child> {
    let mut command = Command::new(&config.command[0]);
    command
        .args(&config.command[1..])
        .current_dir(workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
        .spawn()
        .with_context(|| format!("spawn child {:?}", config.command[0]))
}

fn spawn_io_threads(
    shared: &Arc<Shared>,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
) -> Result<()> {
    let stdout = stdout.ok_or_else(|| anyhow!("child stdout was not piped"))?;
    let stderr = stderr.ok_or_else(|| anyhow!("child stderr was not piped"))?;

    let waiter_shared = Arc::clone(shared);
    thread::Builder::new()
        .name("orbit-supervisor-waiter".into())
        .spawn(move || child_waiter(waiter_shared))
        .context("spawn child waiter thread")?;

    let stdout_shared = Arc::clone(shared);
    thread::Builder::new()
        .name("orbit-supervisor-stdout".into())
        .spawn(move || stdout_reader(stdout_shared, stdout))
        .context("spawn stdout reader thread")?;

    let stderr_shared = Arc::clone(shared);
    thread::Builder::new()
        .name("orbit-supervisor-stderr".into())
        .spawn(move || stderr_reader(stderr_shared, stderr))
        .context("spawn stderr reader thread")?;
    Ok(())
}

fn accept_loop(shared: &Arc<Shared>, listener: &UnixListener) -> Result<()> {
    listener
        .set_nonblocking(true)
        .context("set supervisor socket nonblocking")?;
    loop {
        {
            let state = lock(&shared.state);
            if state.exit_finalized || state.stop_requested || state.run_state == RunState::Exited {
                break;
            }
        }
        if let Err(err) = verify_socket_access(
            &shared.run_dir,
            &shared.socket_path,
            shared.owner_uid,
            shared.socket_id,
        ) {
            let state = lock(&shared.state);
            if state.stop_requested || state.run_state == RunState::Exited {
                break;
            }
            return Err(err);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                // The checks above happen before accept; this second check
                // closes the small replacement window before the peer is
                // handed to a connection thread.
                if let Err(err) = verify_socket_access(
                    &shared.run_dir,
                    &shared.socket_path,
                    shared.owner_uid,
                    shared.socket_id,
                ) {
                    let _ = stream.shutdown(Shutdown::Both);
                    return Err(err);
                }
                let conn_id = shared.next_conn_id.fetch_add(1, Ordering::Relaxed);
                let connection_shared = Arc::clone(shared);
                let name = format!("orbit-supervisor-conn-{conn_id}");
                if let Err(err) = thread::Builder::new().name(name).spawn(move || {
                    handle_connection(connection_shared, stream, conn_id);
                }) {
                    eprintln!("orbit-supervisor: failed to spawn connection thread: {err}");
                }
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err).context("accept supervisor connection"),
        }
    }
    Ok(())
}

fn wait_for_exit(shared: &Shared, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut state = lock(&shared.state);
    while !state.exit_finalized {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let (guard, _) = match shared.cv.wait_timeout(state, deadline - now) {
            Ok(result) => result,
            Err(poisoned) => poisoned.into_inner(),
        };
        state = guard;
    }
    true
}

fn wait_for_writer_flush(shared: &Shared, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut state = lock(&shared.state);
    while state.writer.is_some() {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let (guard, _) = match shared.cv.wait_timeout(state, deadline - now) {
            Ok(result) => result,
            Err(poisoned) => poisoned.into_inner(),
        };
        state = guard;
    }
}

fn child_waiter(shared: Arc<Shared>) {
    let status = loop {
        let result = {
            let mut child = lock(&shared.child);
            child.try_wait()
        };
        match result {
            Ok(Some(status)) => break Some(status),
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(err) => {
                eprintln!("orbit-supervisor: waiting for child failed: {err}");
                break None;
            }
        }
    };
    let code = status.as_ref().and_then(exit_status_code);

    {
        let _metadata_guard = lock(&shared.metadata_io);
        let mut state = lock(&shared.state);
        state.run_state = RunState::Exited;
        state.exit_code = code;
        state.accepting = false;
        let snapshot = state.snapshot(&shared);
        drop(state);
        write_metadata_snapshot(&shared, &snapshot);
    }
    remove_socket(&shared);

    // stdout/stderr reach EOF when the child's descriptors close. Give the
    // readers a bounded chance to publish every final line before `exit`.
    let deadline = Instant::now() + IO_DRAIN_GRACE;
    let mut state = lock(&shared.state);
    while !(state.stdout_done && state.stderr_done) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let (guard, _) = match shared.cv.wait_timeout(state, deadline - now) {
            Ok(result) => result,
            Err(poisoned) => poisoned.into_inner(),
        };
        state = guard;
    }
    drop(state);
    finalize_exit(&shared);
}

fn exit_status_code(status: &ExitStatus) -> Option<i32> {
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
}

fn finalize_exit(shared: &Shared) {
    let mut state = lock(&shared.state);
    if state.exit_finalized {
        return;
    }
    state.exit_finalized = true;
    let code = state.exit_code;
    if let Some(writer) = state.writer.as_ref() {
        let frame = encode_json_line(&json!({
            "v": PROTOCOL_VERSION,
            "type": "exit",
            "run_id": shared.run_id,
            "code": code,
        }));
        let _ = writer.tx.send(Outbound {
            generation: writer.generation,
            payload: OutboundPayload::Frame(frame),
        });
        let _ = writer.tx.send(Outbound {
            generation: writer.generation,
            payload: OutboundPayload::Close,
        });
    }
    shared.cv.notify_all();
}

fn stdout_reader(shared: Arc<Shared>, stdout: ChildStdout) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                handle_child_line(&shared, std::mem::take(&mut line));
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                eprintln!("orbit-supervisor: stdout read failed: {err}");
                break;
            }
        }
    }
    let mut state = lock(&shared.state);
    state.stdout_done = true;
    shared.cv.notify_all();
}

fn stderr_reader(shared: Arc<Shared>, stderr: ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                handle_stderr_line(&shared, std::mem::take(&mut line));
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                eprintln!("orbit-supervisor: stderr read failed: {err}");
                break;
            }
        }
    }
    let mut state = lock(&shared.state);
    state.stderr_done = true;
    shared.cv.notify_all();
}

fn handle_child_line(shared: &Shared, line: Vec<u8>) {
    let event = serde_json::from_slice::<Value>(&line).unwrap_or_default();
    let sniffed = sniff_session_id(&event);
    // Lock order: metadata_io -> state. Only session-id-bearing lines need the
    // metadata lock, and they never hold state while waiting for it.
    let metadata_guard = sniffed.is_some().then(|| lock(&shared.metadata_io));

    let mut state = lock(&shared.state);
    state.turn.observe(&event);
    let seq = state.next_seq;
    state.next_seq = state.next_seq.saturating_add(1);
    let cost = line.len().saturating_add(ENTRY_OVERHEAD);
    state.ring_bytes = state.ring_bytes.saturating_add(cost);
    state.ring.push_back(EventEntry { seq, line });
    while state.ring.len() > 1 && state.ring_bytes > shared.ring_limit {
        if let Some(old) = state.ring.pop_front() {
            state.ring_bytes = state
                .ring_bytes
                .saturating_sub(old.line.len().saturating_add(ENTRY_OVERHEAD));
        }
    }

    let mut snapshot = None;
    if let Some(id) = sniffed {
        if state.session_id.as_deref() != Some(id.as_str()) {
            state.session_id = Some(id);
            snapshot = Some(state.snapshot(shared));
        }
    }
    if let Some(entry) = state.ring.back() {
        let frame = encode_event(entry.seq, &entry.line);
        send_current(&mut state, frame);
    }
    // Fence the snapshot and the response under the same lock. Later pi
    // events cannot overtake either frame. Never replay old snapshots.
    if event["type"] == "response"
        && event["command"] == "get_messages"
        && event["success"] == true
        && state.writer.is_some()
    {
        state.turn.expire();
        let frame = encode_json_line(&json!({
            "v": PROTOCOL_VERSION, "type": "snapshot", "id": event["id"],
            "session_id": state.session_id, "active": state.turn.active,
            "partial": state.turn.partial, "queue": state.turn.queue,
            "requests": state.turn.requests.values().map(|(request, _)| request).collect::<Vec<_>>(),
        }));
        send_current(&mut state, frame);
    }
    drop(state);

    if let Some(snapshot) = snapshot {
        write_metadata_snapshot(shared, &snapshot);
    }
    drop(metadata_guard);
}

fn handle_stderr_line(shared: &Shared, line: Vec<u8>) {
    let mut state = lock(&shared.state);
    let cost = line.len().saturating_add(ENTRY_OVERHEAD);
    state.stderr_bytes = state.stderr_bytes.saturating_add(cost);
    state.stderr_tail.push_back(line);
    while state.stderr_tail.len() > 1
        && (state.stderr_bytes > shared.stderr_limit
            || state.stderr_tail.len() > shared.stderr_line_limit)
    {
        if let Some(old) = state.stderr_tail.pop_front() {
            state.stderr_bytes = state
                .stderr_bytes
                .saturating_sub(old.len().saturating_add(ENTRY_OVERHEAD));
        }
    }
    if let Some(line) = state.stderr_tail.back() {
        let frame = encode_stderr(line);
        send_current(&mut state, frame);
    }
}

fn sniff_session_id(value: &Value) -> Option<String> {
    let kind = value.get("type").and_then(Value::as_str)?;
    match kind {
        "response" => {
            if value.get("success").and_then(Value::as_bool) == Some(false) {
                return None;
            }
            let command = value.get("command").and_then(Value::as_str)?;
            if !matches!(command, "get_state" | "new_session" | "switch_session") {
                return None;
            }
            value
                .pointer("/data/sessionId")
                .or_else(|| value.pointer("/data/session_id"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        }
        "session" | "session_info" | "session_started" => value
            .get("id")
            .or_else(|| value.get("sessionId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    }
}

fn encode_json_line(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).unwrap_or_else(|_| {
        b"{\"v\":1,\"type\":\"error\",\"code\":\"encode_failed\",\"message\":\"frame encoding failed\"}"
            .to_vec()
    });
    bytes.push(b'\n');
    bytes
}

fn encode_event(seq: u64, line: &[u8]) -> Vec<u8> {
    let line = String::from_utf8_lossy(line);
    encode_json_line(&json!({
        "v": PROTOCOL_VERSION,
        "type": "event",
        "seq": seq,
        "line": line.as_ref(),
    }))
}

fn encode_stderr(line: &[u8]) -> Vec<u8> {
    let line = String::from_utf8_lossy(line);
    encode_json_line(&json!({
        "v": PROTOCOL_VERSION,
        "type": "stderr",
        "line": line.as_ref(),
    }))
}

fn encode_accepted(key: &str, duplicate: bool) -> Vec<u8> {
    encode_json_line(&json!({
        "v": PROTOCOL_VERSION,
        "type": "accepted",
        "key": key,
        "duplicate": duplicate,
    }))
}

fn encode_error(code: &str, message: &str) -> Vec<u8> {
    encode_json_line(&json!({
        "v": PROTOCOL_VERSION,
        "type": "error",
        "code": code,
        "message": message,
    }))
}

fn send_current(state: &mut State, payload: Vec<u8>) -> bool {
    if state.exit_finalized {
        return true;
    }
    let Some(writer) = state.writer.as_ref() else {
        return true;
    };
    let message = Outbound {
        generation: writer.generation,
        payload: OutboundPayload::Frame(payload),
    };
    if writer.tx.send(message).is_err() {
        let writer = state.writer.take().expect("writer existed");
        writer.alive.store(false, Ordering::Release);
        return false;
    }
    true
}

fn writer_matches(state: &State, local: &LocalWriter) -> bool {
    state.writer.as_ref().is_some_and(|writer| {
        writer.conn_id == local.conn_id && writer.generation == local.generation
    })
}

fn send_local_error(local: &LocalWriter, code: &str, message: &str) -> bool {
    local
        .tx
        .send(Outbound {
            generation: local.generation,
            payload: OutboundPayload::Frame(encode_error(code, message)),
        })
        .is_ok()
}

fn handle_connection(shared: Arc<Shared>, mut stream: UnixStream, conn_id: u64) {
    // Darwin inherits the listener's nonblocking flag on accept; the
    // connection threads are allowed to block.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let mut reader = match stream.try_clone() {
        Ok(clone) => BufReader::new(clone),
        Err(_) => return,
    };
    let mut local: Option<LocalWriter> = None;

    loop {
        let frame = match read_lf_frame(&mut reader, MAX_FRAME_BYTES) {
            Ok(FrameRead::Frame(frame)) => frame,
            Ok(FrameRead::Eof) => break,
            Ok(FrameRead::TooLarge) => {
                if let Some(writer) = local.as_ref() {
                    let _ = send_local_error(
                        writer,
                        "frame_too_large",
                        "envelope exceeds the 8 MiB limit",
                    );
                } else {
                    let _ = write_all_frame(
                        &mut stream,
                        &encode_error("frame_too_large", "envelope exceeds the 8 MiB limit"),
                    );
                }
                break;
            }
            Err(_) => break,
        };
        if frame.is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_slice(&frame) {
            Ok(value) => value,
            Err(err) => {
                let message = format!("invalid JSON envelope: {err}");
                if let Some(writer) = local.as_ref() {
                    let _ = send_local_error(writer, "bad_json", &message);
                } else {
                    let _ = write_all_frame(&mut stream, &encode_error("bad_json", &message));
                }
                break;
            }
        };
        if value.get("v").and_then(Value::as_u64) != Some(PROTOCOL_VERSION as u64) {
            let message = "unsupported or missing envelope version";
            if let Some(writer) = local.as_ref() {
                let _ = send_local_error(writer, "bad_version", message);
            } else {
                let _ = write_all_frame(&mut stream, &encode_error("bad_version", message));
            }
            break;
        }
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");

        match local.as_ref() {
            None => match kind {
                "hello" => match attach_from_hello(&shared, &stream, conn_id, &value) {
                    Ok(writer) => local = Some(writer),
                    Err(err) => {
                        let _ = write_all_frame(&mut stream, &encode_error(err.code, &err.message));
                        break;
                    }
                },
                // A same-uid health check may ping or close before choosing a
                // run generation. Commands and stop still require hello.
                "ping" => {
                    let pong = encode_json_line(&json!({
                        "v": PROTOCOL_VERSION,
                        "type": "pong",
                    }));
                    if write_all_frame(&mut stream, &pong).is_err() {
                        break;
                    }
                }
                "detach" => break,
                _ => {
                    let _ = write_all_frame(
                        &mut stream,
                        &encode_error("expected_hello", "hello is required before commands"),
                    );
                    break;
                }
            },
            Some(writer) => match kind {
                "hello" => match attach_from_hello(&shared, &stream, conn_id, &value) {
                    Ok(new_writer) => local = Some(new_writer),
                    Err(err) => {
                        let _ = send_local_error(writer, err.code, &err.message);
                        break;
                    }
                },
                "command" => {
                    if !handle_command(&shared, writer, &value) {
                        break;
                    }
                }
                "ping" => {
                    if !handle_ping(&shared, writer) {
                        break;
                    }
                }
                "detach" => break,
                "stop" => {
                    if !handle_stop(&shared, writer) {
                        break;
                    }
                }
                _ => {
                    let _ = send_local_error(writer, "unknown_type", "unknown frame type");
                    break;
                }
            },
        }
    }

    if let Some(writer) = local {
        let stopping = lock(&shared.state).stop_requested;
        if stopping {
            // The client half-closed stdin after asking us to stop. Keep the
            // writer alive until the waiter has queued exit; cleaning up now
            // would set `alive=false` and discard the final frame.
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let state = lock(&shared.state);
                if state.exit_finalized {
                    break;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let _ = shared.cv.wait_timeout(state, remaining);
            }
        } else {
            cleanup_writer(&shared, conn_id, writer.generation);
        }
    }
    // Dropping our read half does not close the writer clone. The writer
    // thread owns the final shutdown after queued exit frames are flushed.
}

fn attach_from_hello(
    shared: &Shared,
    stream: &UnixStream,
    conn_id: u64,
    value: &Value,
) -> Result<LocalWriter, AttachError> {
    let last_seq = validate_hello(shared, value)?;
    attach_writer(shared, stream, conn_id, last_seq)
}

fn validate_hello(shared: &Shared, value: &Value) -> Result<Option<u64>, AttachError> {
    let bad = |message: &str| AttachError::new("bad_hello", message);
    if value.get("run_id").and_then(Value::as_str) != Some(shared.run_id.as_str()) {
        return Err(AttachError::new(
            "identity_mismatch",
            "run id does not match this supervisor",
        ));
    }
    let workspace = value
        .get("workspace")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("hello requires a workspace"))?;
    let canonical = fs::canonicalize(workspace)
        .map_err(|_| AttachError::new("identity_mismatch", "workspace cannot be resolved"))?;
    if canonical != shared.workspace {
        return Err(AttachError::new(
            "identity_mismatch",
            "workspace does not match this run",
        ));
    }
    let trust = value
        .get("trust")
        .and_then(Value::as_str)
        .and_then(Trust::parse)
        .ok_or_else(|| bad("hello requires trust trusted or untrusted"))?;
    if trust != shared.trust {
        return Err(AttachError::new(
            "identity_mismatch",
            "trust does not match this run",
        ));
    }
    if let Some(protocol) = value.get("protocol") {
        let ok = protocol.as_u64() == Some(PROTOCOL_VERSION as u64)
            || protocol
                .as_str()
                .is_some_and(|value| value == "1" || value == "orbit-supervisor/1");
        if !ok {
            return Err(AttachError::new(
                "protocol_mismatch",
                "unsupported supervisor protocol",
            ));
        }
    }
    match value.get("last_seq") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| bad("last_seq must be a non-negative integer")),
    }
}

fn attach_writer(
    shared: &Shared,
    stream: &UnixStream,
    conn_id: u64,
    last_seq: Option<u64>,
) -> Result<LocalWriter, AttachError> {
    let mut state = lock(&shared.state);
    if state.run_state != RunState::Live || !state.accepting {
        return Err(AttachError::new(
            "run_not_live",
            "run is not accepting attachments",
        ));
    }

    let existing = state.writer.as_ref().map(|writer| {
        (
            writer.conn_id,
            writer.tx.clone(),
            writer.alive.clone(),
            writer.min_generation.clone(),
        )
    });
    let (tx, alive, min_generation) = match existing {
        Some((other_conn, _, _, _)) if other_conn != conn_id => {
            return Err(AttachError::new(
                "writer_attached",
                "another writer is attached to this run",
            ));
        }
        Some((_, _, alive, _)) if !alive.load(Ordering::Acquire) => {
            return Err(AttachError::new(
                "writer_unavailable",
                "the previous writer is shutting down",
            ));
        }
        Some((_, tx, alive, min_generation)) => (tx, alive, min_generation),
        None => {
            let (tx, rx) = mpsc::channel();
            let alive = Arc::new(AtomicBool::new(true));
            let min_generation = Arc::new(AtomicU64::new(0));
            let writer_stream = stream.try_clone().map_err(|err| {
                AttachError::new("writer_unavailable", format!("clone socket: {err}"))
            })?;
            spawn_writer(writer_stream, rx, Arc::clone(&min_generation)).map_err(|err| {
                AttachError::new("writer_unavailable", format!("spawn writer: {err}"))
            })?;
            (tx, alive, min_generation)
        }
    };

    state.generation = state.generation.wrapping_add(1);
    if state.generation == 0 {
        state.generation = 1;
    }
    let generation = state.generation;
    // Frames queued by an older hello on this connection are now stale.
    min_generation.store(generation, Ordering::SeqCst);
    state.writer = Some(Attached {
        conn_id,
        generation,
        tx: tx.clone(),
        alive: Arc::clone(&alive),
        min_generation: Arc::clone(&min_generation),
    });

    let next_seq = state.next_seq;
    let oldest_seq = state.oldest_seq();
    let replay_gap = match last_seq {
        None => oldest_seq > 1,
        Some(last) => last < oldest_seq.saturating_sub(1) || last >= next_seq,
    };
    let hello = json!({
        "v": PROTOCOL_VERSION,
        "type": "hello",
        "run_id": shared.run_id,
        "protocol": PROTOCOL_VERSION,
        "pid": shared.pid,
        "child_pid": shared.child_pid,
        "session_id": state.session_id,
        "next_seq": next_seq,
        "oldest_seq": oldest_seq,
        "replay_gap": replay_gap,
        "snapshots": true,
    });
    let mut frames = Vec::new();
    frames.push(encode_json_line(&hello));
    for entry in &state.ring {
        if last_seq.is_none_or(|last| entry.seq > last) {
            frames.push(encode_event(entry.seq, &entry.line));
        }
    }
    for line in &state.stderr_tail {
        frames.push(encode_stderr(line));
    }
    for frame in frames {
        if tx
            .send(Outbound {
                generation,
                payload: OutboundPayload::Frame(frame),
            })
            .is_err()
        {
            state.writer = None;
            alive.store(false, Ordering::Release);
            return Err(AttachError::new(
                "writer_unavailable",
                "writer disconnected during attach",
            ));
        }
    }

    Ok(LocalWriter {
        conn_id,
        generation,
        tx,
    })
}

fn handle_command(shared: &Shared, local: &LocalWriter, value: &Value) -> bool {
    let key = match value.get("key").and_then(Value::as_str) {
        Some(key) if !key.is_empty() && key.len() <= MAX_COMMAND_KEY_BYTES => key,
        _ => {
            return send_local_error(local, "bad_command", "command key must be 1..=1024 bytes");
        }
    };
    let line = match value.get("line").and_then(Value::as_str) {
        Some(line) => line,
        None => return send_local_error(local, "bad_command", "command requires a line"),
    };
    if line.bytes().any(|byte| byte == b'\n' || byte == b'\r') {
        return send_local_error(
            local,
            "bad_command",
            "command line must not contain raw CR or LF",
        );
    }
    let Ok(command) = serde_json::from_str::<Value>(line) else {
        return send_local_error(local, "bad_command", "command line is not valid JSON");
    };

    let mut state = lock(&shared.state);
    if !writer_matches(&state, local) {
        return false;
    }
    let hash = command_hash(line);
    // A repeat is answered as a duplicate even after the original reply has
    // left the replay ring, and even if the run is already stopping.
    if state.accepted_keys.contains_key(key) {
        return send_current(&mut state, encode_accepted(key, true));
    }
    if state.run_state != RunState::Live || state.stop_requested {
        drop(state);
        return send_local_error(local, "run_not_live", "child is not running");
    }
    if state.accepted_keys.len() >= 10_000 {
        drop(state);
        return send_local_error(
            local,
            "journal_full",
            "command journal is full; start a new run",
        );
    }
    let answer = command["type"] == "extension_ui_response";
    let request_id = command["id"].as_str().unwrap_or_default();
    if answer {
        state.turn.expire();
        if !state.turn.requests.contains_key(request_id) {
            drop(state);
            return send_local_error(local, "stale_request", "UI request is no longer pending");
        }
    }
    // Persist acceptance before forwarding and before acknowledging. A
    // crash can then only repeat a command we are entitled to reject.
    if let Err(err) = record_acceptance(shared, key, hash) {
        drop(state);
        return send_local_error(
            local,
            "journal_unavailable",
            &format!("cannot record command acceptance: {err}"),
        );
    }
    // The answered request leaves the live turn, but is kept here until the
    // answer reaches pi: a failed write puts it back so a reattach can still
    // offer it.
    let answered = match answer {
        true => state.turn.requests.remove_entry(request_id),
        false => None,
    };
    state.accepted_keys.insert(key.to_owned(), hash);
    // The acknowledgement can fail when the bridge drops mid-reply. The
    // command is already journaled as accepted, so it is delivered anyway:
    // skipping it would leave pi waiting on an answer no reattach can resend.
    let acknowledged = send_current(&mut state, encode_accepted(key, false));
    drop(state);

    if let Err(err) = write_child_line(shared, line) {
        if let Some((id, request)) = answered {
            lock(&shared.state).turn.requests.insert(id, request);
        }
        return acknowledged
            && send_local_error(
                local,
                "child_unavailable",
                &format!("failed to write to child stdin: {err}"),
            );
    }
    acknowledged
}

fn write_child_line(shared: &Shared, line: &str) -> io::Result<()> {
    let mut stdin = lock(&shared.stdin);
    let stdin = stdin
        .as_mut()
        .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "child stdin is closed"))?;
    stdin.write_all(line.as_bytes())?;
    stdin.write_all(b"\n")?;
    stdin.flush()
}

fn handle_ping(shared: &Shared, local: &LocalWriter) -> bool {
    let mut state = lock(&shared.state);
    if !writer_matches(&state, local) {
        return false;
    }
    send_current(
        &mut state,
        encode_json_line(&json!({
            "v": PROTOCOL_VERSION,
            "type": "pong",
        })),
    )
}

fn handle_stop(shared: &Shared, local: &LocalWriter) -> bool {
    {
        let state = lock(&shared.state);
        if !writer_matches(&state, local) {
            return false;
        }
    }
    request_stop(shared);
    // Keep the connection open: the waiter sends exit after the child is
    // confirmed dead. The writer thread then closes the socket.
    true
}

fn request_stop(shared: &Shared) {
    let first = {
        let mut state = lock(&shared.state);
        let first = !state.stop_requested;
        state.stop_requested = true;
        state.accepting = false;
        first
    };
    if first {
        remove_socket(shared);
        if let Err(err) = kill_child(shared) {
            eprintln!("orbit-supervisor: failed to stop child: {err}");
        }
    }
}

fn kill_child(shared: &Shared) -> io::Result<()> {
    let mut child = lock(&shared.child);
    match child.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => child.kill(),
        Err(_) => child.kill(),
    }
}

fn cleanup_writer(shared: &Shared, conn_id: u64, generation: u64) {
    let mut state = lock(&shared.state);
    let matches = state
        .writer
        .as_ref()
        .is_some_and(|writer| writer.conn_id == conn_id && writer.generation == generation);
    if matches {
        if let Some(writer) = state.writer.take() {
            // Dropping the sender closes the channel after queued frames;
            // the writer thread drains them before it closes the socket.
            drop(writer.tx);
        }
    }
    shared.cv.notify_all();
}

fn spawn_writer(
    mut stream: UnixStream,
    rx: mpsc::Receiver<Outbound>,
    min_generation: Arc<AtomicU64>,
) -> io::Result<()> {
    thread::Builder::new()
        .name("orbit-supervisor-writer".into())
        .spawn(move || {
            let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
            while let Ok(message) = rx.recv() {
                // Drain already queued frames before closing. Setting the
                // writer's alive flag on detach must not discard a final
                // response or an exit frame.
                if message.generation < min_generation.load(Ordering::Acquire) {
                    continue;
                }
                match message.payload {
                    OutboundPayload::Frame(frame) => {
                        if stream.write_all(&frame).is_err() || stream.flush().is_err() {
                            break;
                        }
                    }
                    OutboundPayload::Close => break,
                }
            }
            let _ = stream.shutdown(Shutdown::Both);
        })?;
    Ok(())
}

enum FrameRead {
    Frame(Vec<u8>),
    Eof,
    TooLarge,
}

/// Read one LF-delimited frame without letting an over-long frame grow memory
/// without bound. The rest of an over-long frame is drained so the caller can
/// report the error on a synchronized stream.
fn read_lf_frame<R: BufRead>(reader: &mut R, max: usize) -> io::Result<FrameRead> {
    let mut buffer = Vec::new();
    let mut too_large = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            if too_large {
                return Ok(FrameRead::TooLarge);
            }
            if buffer.is_empty() {
                return Ok(FrameRead::Eof);
            }
            return Ok(FrameRead::Frame(buffer));
        }
        if let Some(newline) = chunk.iter().position(|byte| *byte == b'\n') {
            if !too_large {
                if buffer.len().saturating_add(newline) > max {
                    too_large = true;
                    buffer.clear();
                } else {
                    buffer.extend_from_slice(&chunk[..newline]);
                }
            }
            reader.consume(newline + 1);
            return Ok(if too_large {
                FrameRead::TooLarge
            } else {
                FrameRead::Frame(buffer)
            });
        }
        if !too_large {
            if buffer.len().saturating_add(chunk.len()) > max {
                too_large = true;
                buffer.clear();
            } else {
                buffer.extend_from_slice(chunk);
            }
        }
        let consumed = chunk.len();
        reader.consume(consumed);
    }
}

fn write_all_frame(stream: &mut UnixStream, frame: &[u8]) -> io::Result<()> {
    stream.write_all(frame)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_waits_for_this_socket_name() {
        assert!(crate::remote::supervisor_bridge_script("run-1", true)
            .unwrap()
            .contains(&format!("$run_dir/{SOCKET_FILE}")));
    }

    #[test]
    fn frame_reader_caps_and_resynchronizes() {
        let input = b"one\nsecond-line-too-long\nthree\n".to_vec();
        let mut reader = io::BufReader::new(io::Cursor::new(input));
        assert!(matches!(
            read_lf_frame(&mut reader, 8).unwrap(),
            FrameRead::Frame(frame) if frame == b"one"
        ));
        assert!(matches!(
            read_lf_frame(&mut reader, 8).unwrap(),
            FrameRead::TooLarge
        ));
        assert!(matches!(
            read_lf_frame(&mut reader, 8).unwrap(),
            FrameRead::Frame(frame) if frame == b"three"
        ));
        assert!(matches!(
            read_lf_frame(&mut reader, 8).unwrap(),
            FrameRead::Eof
        ));
    }

    #[test]
    fn timed_out_and_superseded_requests_cannot_be_restored() {
        let mut turn = LiveTurn::default();
        let request = json!({"type":"extension_ui_request","id":"q","method":"input","timeout":10});
        turn.observe(&request);
        turn.requests.get_mut("q").unwrap().1 = Some(Instant::now());
        turn.expire();
        assert!(turn.requests.is_empty());
        for boundary in ["turn_start", "agent_settled"] {
            turn.observe(&request);
            turn.observe(&json!({"type":boundary}));
            assert!(turn.requests.is_empty());
        }
    }

    /// The bridge drops between journaling an approval and acknowledging it.
    /// The answer must still reach pi, or pi waits forever on a request no
    /// reattach can show again.
    #[test]
    fn an_accepted_answer_reaches_pi_even_when_the_acknowledgement_fails() {
        let dir = std::env::temp_dir().join(format!(
            "orbit-sv-ack-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let received = dir.join("child-stdin");
        let mut child = Command::new("sh")
            .arg("-c")
            .arg("cat > \"$1\"")
            .arg("sh")
            .arg(&received)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let child_pid = child.id();
        // The bridge is gone: every frame sent to it fails.
        let (tx, rx) = mpsc::channel();
        drop(rx);
        let mut state = State::new(None, HashMap::new());
        state.writer = Some(Attached {
            conn_id: 1,
            generation: 1,
            tx: tx.clone(),
            alive: Arc::new(AtomicBool::new(true)),
            min_generation: Arc::new(AtomicU64::new(0)),
        });
        state.turn.observe(&json!({
            "type": "extension_ui_request",
            "id": "ask",
            "method": "confirm",
        }));
        let shared = Shared {
            run_dir: dir.clone(),
            socket_path: dir.join("socket"),
            metadata_path: dir.join("metadata"),
            owner_uid: fs::metadata(&dir).unwrap().uid(),
            socket_id: (0, 0),
            run_id: "run".into(),
            workspace: dir.clone(),
            trust: Trust::Trusted,
            pid: std::process::id(),
            child_pid,
            ring_limit: 1024,
            stderr_limit: 1024,
            stderr_line_limit: 256,
            state: Mutex::new(state),
            cv: Condvar::new(),
            metadata_io: Mutex::new(()),
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            next_conn_id: AtomicU64::new(2),
        };
        let answer = r#"{"type":"extension_ui_response","id":"ask","confirmed":true}"#;
        let kept = handle_command(
            &shared,
            &LocalWriter {
                conn_id: 1,
                generation: 1,
                tx,
            },
            &json!({ "key": "k1", "line": answer }),
        );
        assert!(!kept, "the dead bridge is closed");
        assert!(lock(&shared.state).turn.requests.is_empty());
        drop(lock(&shared.stdin).take());
        lock(&shared.child).wait().unwrap();
        assert_eq!(
            fs::read_to_string(&received).unwrap().trim(),
            answer,
            "pi received the answer"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_sniffing_ignores_auth_login_sessions() {
        let sniff_session_id =
            |line: &[u8]| super::sniff_session_id(&serde_json::from_slice(line).unwrap());
        assert_eq!(
            sniff_session_id(
                br#"{"type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-1"}}"#
            )
            .as_deref(),
            Some("pi-1")
        );
        assert!(sniff_session_id(
            br#"{"type":"auth_login_started","sessionId":"login-1","provider":"x","method":"browser"}"#
        )
        .is_none());
        assert_eq!(
            sniff_session_id(br#"{"type":"session","id":"file-1"}"#).as_deref(),
            Some("file-1")
        );
    }
}
