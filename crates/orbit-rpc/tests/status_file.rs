//! Dropping a client kills pi outright, so pi's own shutdown hook never runs
//! and the client has to remove the status report that pi's process left.
//! Alone in its file: it points `HOME` at a scratch directory. Unix-only
//! because the fake pi is a shell script.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use orbit_rpc::PiClient;

#[test]
fn a_dropped_client_takes_its_status_file_with_it() {
    let home = std::env::temp_dir().join(format!("orbit-status-file-{}", std::process::id()));
    let data = home.join(".orbit-pi");
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("HOME", &home);
    let bin = home.join("fake-pi");
    std::fs::write(
        &bin,
        "#!/bin/sh\necho '{}' > \"$HOME/.orbit-pi/subagents-status-$ORBIT_SUBAGENT_STATUS_TOKEN.json\"\nexec sleep 60\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let other = data.join("subagents-status-1-2-3.json");
    std::fs::write(&other, "{}").unwrap();

    let client = PiClient::spawn_with_bin(bin.to_str().unwrap(), &home, None).unwrap();
    let file = data.join(format!("subagents-status-{}.json", client.subagent_status_token()));
    let deadline = Instant::now() + Duration::from_secs(8);
    while !file.exists() {
        assert!(Instant::now() < deadline, "the fake pi never reported");
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(client);

    assert!(!file.exists(), "its own report goes");
    assert!(other.exists(), "another process's report stays");
    let _ = std::fs::remove_dir_all(&home);
}
