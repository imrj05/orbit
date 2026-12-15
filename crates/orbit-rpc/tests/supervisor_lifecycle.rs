//! Lifecycle coverage for the Unix-only native supervisor (OPI-66).
//!
//! Every test spawns the real `orbit-supervisor` binary with a fake child
//! script, attaches over the owner-only Unix socket, and checks the protocol,
//! replay, writer exclusion, dedupe and metadata behavior. Unix-only: the
//! supervisor has no Windows transport.

#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use orbit_rpc::supervisor::{METADATA_FILE, SOCKET_FILE};
use serde_json::{json, Value};

const WAIT: Duration = Duration::from_secs(8);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_orbit-supervisor")
}

static NEXT_SCRATCH: AtomicU64 = AtomicU64::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    // Keep the path short: macOS caps Unix socket paths at 103 bytes, and the
    // supervisor appends run/supervisor.sock below this directory.
    let sequence = NEXT_SCRATCH.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    PathBuf::from("/tmp").join(format!(
        "orbit-sup-{tag}-{}-{sequence}-{nanos:x}",
        std::process::id()
    ))
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write child script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod child script");
    path
}

fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = Instant::now() + WAIT;
    while !predicate() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_child(child: &mut Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(status) = child.try_wait().expect("poll supervisor") {
            return status;
        }
        assert!(Instant::now() < deadline, "supervisor did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Harness {
    _dir: PathBuf,
    run_dir: PathBuf,
    workspace: PathBuf,
    child: Option<Child>,
}

impl Harness {
    fn start(tag: &str, run_id: &str, trust: &str, script: &Path, extra: &[&str]) -> Self {
        Self::start_with_env(tag, run_id, trust, script, extra, &[])
    }

    fn start_with_env(
        tag: &str,
        run_id: &str,
        trust: &str,
        script: &Path,
        extra: &[&str],
        envs: &[(&str, &Path)],
    ) -> Self {
        let dir = unique_dir(tag);
        let run_dir = dir.join("run");
        let workspace = dir.join("workspace");
        fs::create_dir_all(&workspace).expect("create workspace");
        let mut command = Command::new(bin());
        command
            .arg("--run-dir")
            .arg(&run_dir)
            .arg("--run-id")
            .arg(run_id)
            .arg("--workspace")
            .arg(&workspace)
            .arg("--trust")
            .arg(trust)
            .args(extra)
            .arg("--")
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (key, value) in envs {
            command.env(key, value);
        }
        let child = command.spawn().expect("spawn orbit-supervisor");
        Self {
            _dir: dir,
            run_dir,
            workspace,
            child: Some(child),
        }
    }

    fn socket(&self) -> PathBuf {
        self.run_dir.join(SOCKET_FILE)
    }

    fn metadata(&self) -> Value {
        let bytes = fs::read(self.run_dir.join(METADATA_FILE)).expect("read run.json");
        serde_json::from_slice(&bytes).expect("parse run.json")
    }

    fn wait_socket(&self) {
        let socket = self.socket();
        wait_until(|| socket.exists(), "supervisor socket");
        // Wait until the listener accepts, then drop this probe connection.
        wait_until(
            || UnixStream::connect(&socket).is_ok(),
            "supervisor accept loop",
        );
    }

    fn connect(&self) -> Client {
        let stream = UnixStream::connect(self.socket()).expect("connect supervisor socket");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("read timeout");
        Client::new(stream)
    }

    fn workspace_arg(&self) -> String {
        fs::canonicalize(&self.workspace)
            .expect("canonical workspace")
            .to_string_lossy()
            .into_owned()
    }

    fn wait_child(&mut self) -> std::process::ExitStatus {
        wait_child(self.child.as_mut().expect("supervisor child"))
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self._dir);
    }
}

struct Client {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
}

impl Client {
    fn new(stream: UnixStream) -> Self {
        let reader = BufReader::new(stream.try_clone().expect("clone client socket"));
        Self {
            writer: stream,
            reader,
        }
    }

    fn send(&mut self, value: Value) {
        let mut bytes = serde_json::to_vec(&value).expect("encode frame");
        bytes.push(b'\n');
        self.writer.write_all(&bytes).expect("write frame");
        self.writer.flush().expect("flush frame");
    }

    fn recv(&mut self) -> Value {
        let mut line = Vec::new();
        let read = self
            .reader
            .read_until(b'\n', &mut line)
            .expect("read frame");
        assert!(read > 0, "connection closed while waiting for a frame");
        serde_json::from_slice(&line).expect("parse frame")
    }

    fn recv_type(&mut self, kind: &str) -> Value {
        loop {
            let frame = self.recv();
            if frame["type"] == kind {
                return frame;
            }
        }
    }

    fn read_to_eof(&mut self) {
        let mut rest = Vec::new();
        let _ = self.reader.read_to_end(&mut rest);
    }
}

const ECHO_CHILD: &str = r#"#!/bin/sh
printf '%s\n' '{"type":"session","id":"sess-1"}'
n=0
while IFS= read -r line; do
  n=$((n+1))
  printf '{"type":"response","command":"get_state","success":true,"data":{"sessionId":"sess-1"},"n":%d}\n' "$n"
done
"#;

#[test]
fn hello_replay_dedupe_detach_and_stop() {
    let dir = unique_dir("lifecycle-script");
    fs::create_dir_all(&dir).unwrap();
    let script = write_script(&dir, "child.sh", ECHO_CHILD);
    let mut harness = Harness::start("lifecycle", "run-1", "trusted", &script, &[]);
    harness.wait_socket();
    wait_until(
        || {
            fs::read(harness.run_dir.join(METADATA_FILE))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|value| {
                    value
                        .get("session_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .as_deref()
                == Some("sess-1")
        },
        "session id in metadata",
    );

    let metadata = harness.metadata();
    assert_eq!(metadata["protocol"], 1);
    assert_eq!(metadata["run_id"], "run-1");
    assert_eq!(metadata["pid"], harness.child.as_ref().unwrap().id());
    assert_eq!(metadata["state"], "live");
    assert_eq!(metadata["trust"], "trusted");
    assert_eq!(metadata["workspace"], harness.workspace_arg());
    assert_eq!(metadata["exit_code"], Value::Null);
    let run_meta = fs::symlink_metadata(&harness.run_dir).unwrap();
    assert_eq!(run_meta.mode() & 0o777, 0o700);
    let metadata_meta = fs::symlink_metadata(harness.run_dir.join(METADATA_FILE)).unwrap();
    assert_eq!(metadata_meta.mode() & 0o777, 0o600);
    let socket_meta = fs::symlink_metadata(harness.socket()).unwrap();
    assert!(socket_meta.file_type().is_socket());
    assert_eq!(socket_meta.mode() & 0o777, 0o600);
    assert_eq!(socket_meta.uid(), run_meta.uid());

    let mut a = harness.connect();
    a.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-1",
        "workspace": harness.workspace_arg(),
        "trust": "trusted",
        "last_seq": 0,
    }));
    let hello = a.recv();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["protocol"], 1);
    assert_eq!(hello["run_id"], "run-1");
    assert_eq!(hello["session_id"], "sess-1");
    assert_eq!(hello["pid"], harness.child.as_ref().unwrap().id());
    assert!(hello["child_pid"].as_u64().unwrap() > 0);
    assert_eq!(hello["next_seq"], 2);
    assert_eq!(hello["oldest_seq"], 1);
    assert_eq!(hello["replay_gap"], false);
    let event = a.recv();
    assert_eq!(event["type"], "event");
    assert_eq!(event["seq"], 1);
    assert!(event["line"].as_str().unwrap().contains("sess-1"));

    a.send(json!({"v": 1, "type": "ping"}));
    assert_eq!(a.recv_type("pong")["type"], "pong");

    let command = |key: &str, message: &str| {
        json!({
            "v": 1,
            "type": "command",
            "key": key,
            "line": json!({"type": "prompt", "message": message}).to_string(),
        })
    };
    a.send(command("command-1", "first"));
    let accepted = a.recv();
    assert_eq!(accepted["type"], "accepted");
    assert_eq!(accepted["key"], "command-1");
    assert_eq!(accepted["duplicate"], false);
    let event = a.recv();
    assert_eq!(event["type"], "event");
    assert_eq!(event["seq"], 2);
    assert!(event["line"].as_str().unwrap().contains("\"n\":1"));

    a.send(command("command-1", "duplicate must not run"));
    let accepted = a.recv();
    assert_eq!(accepted["type"], "accepted");
    assert_eq!(accepted["duplicate"], true);

    a.send(command("command-2", "second"));
    assert_eq!(a.recv()["duplicate"], false);
    let event = a.recv();
    assert_eq!(event["seq"], 3);
    // The duplicate did not reach the child: this is n=2, not n=3.
    assert!(event["line"].as_str().unwrap().contains("\"n\":2"));

    a.send(json!({"v": 1, "type": "detach"}));
    a.read_to_eof();

    // Reattach with the last applied sequence: only the later event replays.
    let mut b = harness.connect();
    b.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-1",
        "workspace": harness.workspace_arg(),
        "trust": "trusted",
        "last_seq": 1,
    }));
    let hello = b.recv();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["next_seq"], 4);
    assert_eq!(hello["oldest_seq"], 1);
    assert_eq!(hello["replay_gap"], false);
    let event = b.recv();
    assert_eq!(event["seq"], 2);
    assert!(event["line"].as_str().unwrap().contains("\"n\":1"));
    let event = b.recv();
    assert_eq!(event["seq"], 3);
    assert!(event["line"].as_str().unwrap().contains("\"n\":2"));

    b.send(json!({"v": 1, "type": "stop"}));
    let exit = b.recv_type("exit");
    assert_eq!(exit["type"], "exit");
    assert!(exit["code"].is_number());
    b.read_to_eof();

    harness.wait_child();
    let metadata = harness.metadata();
    assert_eq!(metadata["state"], "exited");
    assert!(metadata["exit_code"].is_number());
    assert!(!harness.socket().exists(), "stop removes the socket");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn identity_protocol_and_writer_failures_are_closed() {
    let dir = unique_dir("identity-script");
    fs::create_dir_all(&dir).unwrap();
    let script = write_script(&dir, "child.sh", ECHO_CHILD);
    let mut harness = Harness::start("identity", "run-2", "trusted", &script, &[]);
    harness.wait_socket();

    let mut wrong = harness.connect();
    wrong.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "other-run",
        "workspace": harness.workspace_arg(),
        "trust": "trusted",
    }));
    assert_eq!(wrong.recv()["type"], "error");
    wrong.read_to_eof();

    let other_workspace = harness.workspace.join("other");
    fs::create_dir_all(&other_workspace).unwrap();
    let mut wrong = harness.connect();
    wrong.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-2",
        "workspace": other_workspace,
        "trust": "trusted",
    }));
    assert_eq!(wrong.recv()["type"], "error");

    let mut wrong = harness.connect();
    wrong.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-2",
        "workspace": harness.workspace_arg(),
        "trust": "untrusted",
    }));
    assert_eq!(wrong.recv()["type"], "error");

    let mut wrong = harness.connect();
    wrong.send(json!({
        "v": 2,
        "type": "hello",
        "run_id": "run-2",
        "workspace": harness.workspace_arg(),
        "trust": "trusted",
    }));
    assert_eq!(wrong.recv()["type"], "error");

    // First writer wins; the second is rejected and does not disturb it.
    let mut a = harness.connect();
    a.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-2",
        "workspace": harness.workspace_arg(),
        "trust": "trusted",
        "last_seq": 1,
    }));
    assert_eq!(a.recv()["type"], "hello");

    let mut b = harness.connect();
    b.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-2",
        "workspace": harness.workspace_arg(),
        "trust": "trusted",
    }));
    let error = b.recv();
    assert_eq!(error["type"], "error");
    assert_eq!(error["code"], "writer_attached");
    b.read_to_eof();

    a.send(json!({"v": 1, "type": "ping"}));
    assert_eq!(a.recv_type("pong")["type"], "pong");
    a.send(json!({"v": 1, "type": "detach"}));
    a.read_to_eof();

    // After disconnect a new writer is admitted.
    let mut b = harness.connect();
    b.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-2",
        "workspace": harness.workspace_arg(),
        "trust": "trusted",
        "last_seq": 1,
    }));
    assert_eq!(b.recv()["type"], "hello");
    b.send(json!({"v": 1, "type": "stop"}));
    assert_eq!(b.recv_type("exit")["type"], "exit");
    harness.wait_child();
}

#[test]
fn replay_gap_and_bounded_stderr_tail_reach_a_late_writer() {
    let dir = unique_dir("ring-script");
    fs::create_dir_all(&dir).unwrap();
    let script = write_script(
        &dir,
        "child.sh",
        r#"#!/bin/sh
printf '%s\n' '{"n":1,"pad":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}'
printf '%s\n' '{"n":2,"pad":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}'
printf '%s\n' '{"n":3,"pad":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}'
printf '%s\n' '{"n":4,"pad":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}'
printf '%s\n' '{"n":5,"pad":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}'
printf 'err-one\n' >&2
printf 'err-two\n' >&2
: > "$ORBIT_TEST_MARKER"
while IFS= read -r line; do :; done
"#,
    );
    let marker = dir.join("marker");
    let mut harness = Harness::start_with_env(
        "ring",
        "run-3",
        "untrusted",
        &script,
        &["--ring-bytes", "260", "--stderr-lines", "1"],
        &[("ORBIT_TEST_MARKER", &marker)],
    );
    harness.wait_socket();
    wait_until(|| marker.exists(), "child output drained");

    let mut client = harness.connect();
    client.send(json!({
        "v": 1,
        "type": "hello",
        "run_id": "run-3",
        "workspace": harness.workspace_arg(),
        "trust": "untrusted",
        "last_seq": 0,
    }));
    let hello = client.recv();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["next_seq"], 6);
    let oldest = hello["oldest_seq"].as_u64().unwrap();
    assert!((2..6).contains(&oldest), "ring evicted old lines: {hello}");
    assert_eq!(hello["replay_gap"], true);

    client.send(json!({"v": 1, "type": "ping"}));
    let mut seqs = Vec::new();
    let mut stderr = Vec::new();
    loop {
        let frame = client.recv();
        match frame["type"].as_str().unwrap() {
            "event" => seqs.push(frame["seq"].as_u64().unwrap()),
            "stderr" => stderr.push(frame["line"].as_str().unwrap().to_owned()),
            "pong" => break,
            other => panic!("unexpected frame {other}: {frame}"),
        }
    }
    assert_eq!(seqs, (oldest..6).collect::<Vec<_>>());
    assert_eq!(
        stderr,
        vec!["err-two".to_owned()],
        "tail is bounded to one line"
    );

    client.send(json!({"v": 1, "type": "stop"}));
    assert_eq!(client.recv()["type"], "exit");
    harness.wait_child();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cold_recovery_after_ring_eviction_restores_only_live_work_and_rejects_stale_answers() {
    use orbit_rpc::{client::SupervisorAttach, CommandBody, Event, PiClient};
    let dir = unique_dir("restore");
    fs::create_dir_all(&dir).unwrap();
    let script = write_script(
        &dir,
        "child.sh",
        r#"#!/bin/sh
printf '%s\n' '{"type":"agent_start"}' \
 '{"type":"queue_update","steering":["first"],"followUp":["later"]}' \
 '{"type":"message_update","message":{"role":"assistant","content":"partial"}}' \
 '{"type":"extension_ui_request","method":"confirm","id":"ask","title":"Permit?"}' \
 '{"type":"extension_ui_request","method":"notify","id":"old","message":"old"}' \
 '{"type":"session","id":"session-1"}'
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *get_state*) printf '{"type":"response","id":"%s","command":"get_state","success":true,"data":{"sessionId":"session-1"}}\n' "$id" ;;
    *get_messages*) printf '{"type":"response","id":"%s","command":"get_messages","success":true,"data":{"messages":[{"role":"user","content":"once"}]}}\n' "$id"
      printf '%s\n' '{"type":"turn_end"}' ;;
    *extension_ui_response*) printf '%s\n' '{"type":"agent_settled"}' ;;
  esac
done
"#,
    );
    let log = dir.join("commands");
    let mut harness = Harness::start_with_env(
        "restore",
        "restore",
        "trusted",
        &script,
        &["--ring-bytes", "128"],
        &[("LOG", &log)],
    );
    harness.wait_socket();
    wait_until(
        || harness.metadata()["session_id"] == "session-1",
        "initial state",
    );
    let client = PiClient::spawn_supervised_with_bin(
        bin(),
        &[
            "bridge".into(),
            "--run-dir".into(),
            harness.run_dir.display().to_string(),
        ],
        SupervisorAttach {
            run_id: "restore".into(),
            workspace: harness.workspace.clone(),
            trust: true,
            last_seq: 0,
        },
    )
    .unwrap();
    let recovered = client
        .recover_supervised(Some("session-1"), &false.into())
        .unwrap();
    assert_eq!(recovered.messages["messages"][0]["content"], "once");
    assert_eq!(recovered.turn["active"], true);
    assert_eq!(recovered.turn["partial"]["content"], "partial");
    assert_eq!(recovered.turn["queue"]["steering"][0], "first");
    assert_eq!(recovered.turn["queue"]["followUp"][0], "later");
    assert_eq!(recovered.turn["requests"].as_array().unwrap().len(), 1);
    assert_eq!(recovered.turn["requests"][0]["id"], "ask");
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 2);
    assert!(matches!(
        client.events().recv_timeout(WAIT),
        Ok(Event::TurnEnd { .. })
    ));
    let reply =
        || CommandBody::Raw(json!({"type":"extension_ui_response","id":"ask","confirmed":false}));
    client.send(reply()).unwrap();
    client.send(reply()).unwrap();
    let mut stale = false;
    let mut settled = false;
    while !stale || !settled {
        match client.events().recv_timeout(WAIT).unwrap() {
            Event::AgentSettled { .. } => settled = true,
            Event::SupervisorError { code, .. } if code == "stale_request" => stale = true,
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap()
            .matches("extension_ui_response")
            .count(),
        1
    );
    client.request_supervised_stop().unwrap();
    harness.wait_child();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn natural_child_exit_clears_live_state_and_removes_socket() {
    let dir = unique_dir("exit-script");
    fs::create_dir_all(&dir).unwrap();
    let script = write_script(
        &dir,
        "child.sh",
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"session\",\"id\":\"sess-exit\"}'\nexit 7\n",
    );
    let mut harness = Harness::start("exit", "run-4", "trusted", &script, &[]);
    let status = harness.wait_child();
    assert!(status.success() || status.code() == Some(7));
    let metadata = harness.metadata();
    assert_eq!(metadata["state"], "exited");
    assert_eq!(metadata["exit_code"], 7);
    assert_eq!(metadata["session_id"], "sess-exit");
    assert!(!harness.socket().exists());
}

#[test]
fn a_launch_outlives_its_launcher_and_bridge() {
    use std::io::{BufRead, BufReader, Write};

    let dir = unique_dir("launcher");
    let run_dir = dir.join("run");
    let workspace = dir.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let script = write_script(&dir, "child.sh", ECHO_CHILD);
    let workspace_arg = fs::canonicalize(&workspace).unwrap();
    let output = Command::new(bin())
        .arg("launch")
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("--run-id")
        .arg("detached")
        .arg("--workspace")
        .arg(&workspace_arg)
        .arg("--trust")
        .arg("trusted")
        .arg("--")
        .arg(&script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let started: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(started["type"], "supervisor_started");
    let supervisor_pid = started["pid"].as_u64().unwrap() as u32;
    assert_ne!(supervisor_pid, std::process::id());

    let connect_bridge = || {
        let mut child = Command::new(bin())
            .arg("bridge")
            .arg("--run-dir")
            .arg(&run_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        (child, stdin, reader)
    };
    let hello = json!({
        "v":1,"type":"hello","run_id":"detached",
        "workspace":workspace_arg,"trust":"trusted","last_seq":0
    });
    wait_until(
        || {
            fs::read(run_dir.join(METADATA_FILE))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|meta| meta["session_id"] == "sess-1")
        },
        "child session id",
    );
    let (mut bridge, mut input, mut reader) = connect_bridge();
    writeln!(input, "{hello}").unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(response["type"], "hello");
    assert_eq!(response["session_id"], "sess-1");
    drop(input);
    let _ = bridge.kill();
    let _ = bridge.wait();
    wait_until(
        || {
            fs::read(run_dir.join(METADATA_FILE))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|meta| meta["state"] == "live")
        },
        "child alive after bridge loss",
    );

    let (mut bridge, mut input, mut reader) = connect_bridge();
    writeln!(input, "{hello}").unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["type"],
        "hello"
    );
    writeln!(input, "{}", json!({"v":1,"type":"stop"})).unwrap();
    drop(input);
    let mut saw_exit = false;
    for line in reader.lines() {
        let line = line.unwrap();
        if let Ok(value) = serde_json::from_str::<Value>(&line) {
            saw_exit |= value["type"] == "exit";
        }
    }
    assert!(saw_exit);
    let _ = bridge.wait();
    assert!(!run_dir.join(SOCKET_FILE).exists());
    let meta: Value =
        serde_json::from_slice(&fs::read(run_dir.join(METADATA_FILE)).unwrap()).unwrap();
    assert_eq!(meta["state"], "exited");
    assert_eq!(meta["pid"].as_u64().unwrap() as u32, supervisor_pid);
    let _ = fs::remove_dir_all(&dir);
}
