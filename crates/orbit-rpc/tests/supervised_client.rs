//! PiClient over a supervised transport (OPI-66). The supervisor and the
//! bridge are the real binary; a deterministic fake pi avoids model use.

#![cfg(unix)]

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use orbit_rpc::client::SupervisorAttach;
use orbit_rpc::supervisor::{METADATA_FILE, SOCKET_FILE};
use orbit_rpc::{CommandBody, Event, PiClient};
use serde_json::{json, Value};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_orbit-supervisor")
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(Instant::now() < deadline, "condition timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_client_reattaches_with_its_sequence_and_explicit_stop_ends_the_agent() {
    let dir = std::path::PathBuf::from("/tmp").join(format!(
        "orbit-sc-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = dir.join("workspace");
    let run_dir = dir.join("run");
    std::fs::create_dir_all(&workspace).unwrap();
    let child = dir.join("child.sh");
    std::fs::write(
        &child,
        r#"#!/bin/sh
n=0
while IFS= read -r line; do
  n=$((n+1))
  id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
  printf '{"type":"response","id":"%s","command":"get_state","success":true,"data":{"sessionId":"live-session"},"n":%s}\n' "$id" "$n"
  printf '{"type":"agent_start","n":%s}\n' "$n"
done
"#,
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&child, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let started = Command::new(bin())
        .arg("launch")
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("--run-id")
        .arg("client-run")
        .arg("--workspace")
        .arg(&workspace)
        .arg("--trust")
        .arg("trusted")
        .arg("--")
        .arg(&child)
        .output()
        .unwrap();
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    let bridge_args = |run_dir: &std::path::Path| {
        vec![
            "bridge".to_string(),
            "--run-dir".to_string(),
            run_dir.display().to_string(),
        ]
    };
    let attach = |last_seq| SupervisorAttach {
        run_id: "client-run".into(),
        workspace: workspace.clone(),
        trust: true,
        last_seq,
    };
    let client =
        PiClient::spawn_supervised_with_bin(bin(), &bridge_args(&run_dir), attach(0)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let event = client
            .events()
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        if let Event::SupervisorConnected { run_id, .. } = event {
            assert_eq!(run_id, "client-run");
            break;
        }
        assert!(Instant::now() < deadline, "no supervisor hello");
    }
    let response = client
        .send_blocking(CommandBody::GetState, Duration::from_secs(3))
        .unwrap();
    assert!(matches!(response, Event::Response { success: true, .. }));
    wait_until(|| {
        client
            .supervisor_state()
            .is_some_and(|state| state.session_id.as_deref() == Some("live-session"))
    });
    wait_until(|| {
        client
            .supervisor_state()
            .is_some_and(|state| state.last_seq >= 2)
    });
    let first = client.supervisor_state().unwrap();
    assert_eq!(first.session_id.as_deref(), Some("live-session"));
    assert!(first.last_seq >= 2);

    // The SSH bridge is disposable. Dropping it must not kill the agent.
    drop(client);
    wait_until(|| {
        std::fs::read(run_dir.join(METADATA_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|meta| meta["state"] == "live")
    });
    let reattached =
        PiClient::spawn_supervised_with_bin(bin(), &bridge_args(&run_dir), attach(first.last_seq))
            .unwrap();
    let response = reattached
        .send_blocking(CommandBody::GetState, Duration::from_secs(3))
        .unwrap();
    assert!(matches!(response, Event::Response { success: true, .. }));
    assert!(!reattached.supervisor_state().unwrap().disconnected);
    reattached.stop_supervised().unwrap();
    wait_until(|| {
        std::fs::read(run_dir.join(METADATA_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|meta| meta["state"] == "exited")
    });
    assert!(!run_dir.join(SOCKET_FILE).exists());
    let meta: Value =
        serde_json::from_slice(&std::fs::read(run_dir.join(METADATA_FILE)).unwrap()).unwrap();
    assert_eq!(meta["session_id"], "live-session");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wrong_workspace_cannot_attach_to_a_run() {
    let dir = std::path::PathBuf::from("/tmp").join(format!(
        "orbit-sc-denied-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = dir.join("workspace");
    let other = dir.join("other");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let child = dir.join("child.sh");
    std::fs::write(&child, "#!/bin/sh\nsleep 30\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&child, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(Command::new(bin())
        .args([
            "launch",
            "--run-dir",
            &dir.join("run").display().to_string(),
            "--run-id",
            "denied",
            "--workspace",
            &workspace.display().to_string(),
            "--trust",
            "trusted",
            "--",
        ])
        .arg(&child)
        .status()
        .unwrap()
        .success());
    let attach = SupervisorAttach {
        run_id: "denied".into(),
        workspace: other,
        trust: true,
        last_seq: 0,
    };
    let client = PiClient::spawn_supervised_with_bin(
        bin(),
        &[
            "bridge".into(),
            "--run-dir".into(),
            dir.join("run").display().to_string(),
        ],
        attach,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut rejected = false;
    while Instant::now() < deadline {
        if let Ok(Event::SupervisorError { code, .. }) =
            client.events().recv_timeout(Duration::from_secs(1))
        {
            assert_eq!(code, "identity_mismatch");
            rejected = true;
            break;
        }
    }
    assert!(rejected);
    // Clean up through the real owner, not by leaving a sleep process behind.
    let mut stop = Command::new(bin())
        .args([
            "bridge",
            "--run-dir",
            &dir.join("run").display().to_string(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    writeln!(
        stop.stdin.as_mut().unwrap(),
        "{}",
        json!({"v":1,"type":"hello","run_id":"denied","workspace":workspace,"trust":"trusted"})
    )
    .unwrap();
    writeln!(
        stop.stdin.as_mut().unwrap(),
        "{}",
        json!({"v":1,"type":"stop"})
    )
    .unwrap();
    drop(stop.stdin.take());
    let _ = stop.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn recovery_distinguishes_transport_loss_from_refusal() {
    use orbit_rpc::client::RecoveryFailure::{Refused, Transport};
    for (script, expected) in [
        ("echo 'Permission denied (publickey).' >&2", Refused),
        ("echo 'Host key verification failed.' >&2", Refused),
        ("echo 'Connection reset by peer' >&2", Transport),
        (
            r#"echo '{"v":1,"type":"error","code":"identity_mismatch"}'"#,
            Refused,
        ),
        (
            r#"echo '{"v":1,"type":"hello","run_id":"run","session_id":"other","snapshots":true}'"#,
            Refused,
        ),
        (
            r#"echo '{"v":1,"type":"hello","run_id":"run","session_id":"expected"}'"#,
            Refused,
        ),
    ] {
        let client = PiClient::spawn_supervised_with_bin(
            "/bin/sh",
            &["-c".into(), format!("read -r hello; {script}")],
            SupervisorAttach {
                run_id: "run".into(),
                workspace: "/tmp".into(),
                trust: false,
                last_seq: 0,
            },
        )
        .unwrap();
        assert_eq!(
            client
                .recover_supervised(Some("expected"), &false.into())
                .unwrap_err(),
            expected
        );
    }
}

#[test]
#[ignore = "requires a local pi installation"]
fn local_real_pi_answers_over_a_supervisor() {
    let pi = orbit_rpc::pi_binary();
    if pi.is_empty() {
        return;
    }
    let dir = std::path::PathBuf::from("/tmp").join(format!(
        "orbit-sup-pi-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = dir.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let run_dir = dir.join("run");
    let started = Command::new(bin())
        .arg("launch")
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("--run-id")
        .arg("local-pi")
        .arg("--workspace")
        .arg(&workspace)
        .arg("--trust")
        .arg("untrusted")
        .arg("--")
        .arg(pi)
        .args(["--mode", "rpc", "--no-approve"])
        .output()
        .unwrap();
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    let attach = SupervisorAttach {
        run_id: "local-pi".into(),
        workspace,
        trust: false,
        last_seq: 0,
    };
    let client = PiClient::spawn_supervised_with_bin(
        bin(),
        &[
            "bridge".into(),
            "--run-dir".into(),
            run_dir.display().to_string(),
        ],
        attach,
    )
    .unwrap();
    let recovered = client.recover_supervised(None, &false.into()).unwrap();
    assert!(recovered.state["sessionId"].is_string());
    assert!(recovered.messages["messages"].is_array());
    // Returns only once the host's exit frame arrived.
    client
        .stop_supervised_and_wait(Duration::from_secs(10))
        .unwrap();
    wait_until(|| !run_dir.join(SOCKET_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_active_turn_finishes_on_the_host_and_replays_after_bridge_loss() {
    let dir = std::path::PathBuf::from("/tmp").join(format!(
        "orbit-sc-active-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = dir.join("workspace");
    let run_dir = dir.join("run");
    std::fs::create_dir_all(&workspace).unwrap();
    let child = dir.join("child.sh");
    std::fs::write(
        &child,
        r#"#!/bin/sh
while IFS= read -r line; do
  printf '%s
' '{"type":"agent_start"}'
  sleep 2
  printf '%s
' '{"type":"agent_end","willRetry":false}'
done
"#,
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&child, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(Command::new(bin())
        .arg("launch")
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("--run-id")
        .arg("active")
        .arg("--workspace")
        .arg(&workspace)
        .arg("--trust")
        .arg("trusted")
        .arg("--")
        .arg(&child)
        .status()
        .unwrap()
        .success());
    let bridge_args = vec![
        "bridge".to_string(),
        "--run-dir".to_string(),
        run_dir.display().to_string(),
    ];
    let attach = |last_seq| SupervisorAttach {
        run_id: "active".into(),
        workspace: workspace.clone(),
        trust: true,
        last_seq,
    };
    let client = PiClient::spawn_supervised_with_bin(bin(), &bridge_args, attach(0)).unwrap();
    client
        .send(CommandBody::Prompt {
            message: "keep working".into(),
            images: None,
            streaming_behavior: None,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut started = false;
    while Instant::now() < deadline {
        if let Ok(Event::AgentStart) = client.events().recv_timeout(Duration::from_secs(1)) {
            started = true;
            break;
        }
    }
    assert!(started);
    wait_until(|| {
        client
            .supervisor_state()
            .is_some_and(|state| state.last_seq >= 1)
    });
    let last_seq = client.supervisor_state().unwrap().last_seq;
    drop(client);

    // The child finishes the turn while there is no bridge attached.
    std::thread::sleep(Duration::from_secs(3));
    let client =
        PiClient::spawn_supervised_with_bin(bin(), &bridge_args, attach(last_seq)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ended = false;
    while Instant::now() < deadline {
        if let Ok(Event::AgentEnd { .. }) = client.events().recv_timeout(Duration::from_secs(1)) {
            ended = true;
            break;
        }
    }
    assert!(ended, "the host-side turn did not survive the bridge");
    client.stop_supervised().unwrap();
    wait_until(|| {
        std::fs::read(run_dir.join(METADATA_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|meta| meta["state"] == "exited")
    });
    let _ = std::fs::remove_dir_all(&dir);
}
