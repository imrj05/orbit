//! First-use trust is separate from credential entry. OpenSSH resolves the
//! alias, selects a key, checks known_hosts and owns any authorized write.

use super::RemoteTarget;
use anyhow::{ensure, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKeyFingerprint {
    pub algorithm: String,
    pub fingerprint: String,
    host: String,
    port: Option<u16>,
}

impl HostKeyFingerprint {
    /// A fingerprint bound to the exact host and port it was inspected for.
    /// Approval rechecks that binding and the server's actual key.
    pub fn new(
        algorithm: impl Into<String>,
        fingerprint: impl Into<String>,
        target: &RemoteTarget,
    ) -> Result<Self> {
        let algorithm = algorithm.into();
        let fingerprint = fingerprint.into();
        validate(&algorithm, &fingerprint)?;
        Ok(Self {
            algorithm,
            fingerprint,
            host: target.host.trim().into(),
            port: target.port,
        })
    }
}

/// Blocking. Only a first-use confirmation produces a candidate, never a
/// changed key, an already trusted host or a credential prompt.
pub fn inspect_host_key(target: &RemoteTarget) -> Result<HostKeyFingerprint> {
    probe(target, None)
}

/// Blocking. Reconnect and let OpenSSH compare the approved SHA256 fingerprint
/// against the actual key before adding it to the configured known_hosts.
pub fn approve_host_key(target: &RemoteTarget, key: &HostKeyFingerprint) -> Result<()> {
    ensure!(
        key.host == target.host.trim() && key.port == target.port,
        "SSH target changed since inspection"
    );
    validate(&key.algorithm, &key.fingerprint)?;
    probe(target, Some(key))?;
    Ok(())
}

fn validate(algorithm: &str, fingerprint: &str) -> Result<()> {
    ensure!(
        (1..=64).contains(&algorithm.len())
            && algorithm
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && fingerprint.strip_prefix("SHA256:").is_some_and(|hash| {
                hash.len() == 43
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
            }),
        "Invalid SSH host key fingerprint"
    );
    Ok(())
}

#[cfg(not(unix))]
fn probe(_: &RemoteTarget, _: Option<&HostKeyFingerprint>) -> Result<HostKeyFingerprint> {
    anyhow::bail!("SSH host key approval requires Unix")
}

#[cfg(unix)]
use unix::probe;

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::remote::{ASKPASS_SECRET_ENV, HOST_KEY_POLICY};
    use anyhow::bail;
    use std::fs;
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    // A ProxyJump subprocess must not collect or approve its own prompt here.
    // Never answer "yes": ssh itself checks our answer against the negotiated key.
    const HELPER: &str = r#"#!/bin/sh
[ "$PPID" = "$ORBIT_SSH_PID" ] || exit 1
case "$1" in
  "The authenticity of host '"*"can't be established."*"Are you sure you want to continue connecting (yes/no/[fingerprint])?"*) ;;
  *) exit 1 ;;
esac
{
  IFS= read -r first && IFS= read -r key || exit 1
} <<EOF
$1
EOF
set -C
printf '%s' "$key" > "$ORBIT_KEY_PROMPT" || exit 1
if [ -n "$ORBIT_KEY_FINGERPRINT" ]; then
  case "$key" in
    "$ORBIT_KEY_ALGORITHM key fingerprint is: $ORBIT_KEY_FINGERPRINT"|\
    "$ORBIT_KEY_ALGORITHM key fingerprint is $ORBIT_KEY_FINGERPRINT.")
      printf '%s\n' "$ORBIT_KEY_FINGERPRINT"; exit 0 ;;
  esac
fi
printf 'no\n'
"#;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Result<Self> {
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let path =
                std::env::temp_dir().join(format!("orbit-key-{}-{nonce}", std::process::id()));
            fs::DirBuilder::new().mode(0o700).create(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn probe(
        target: &RemoteTarget,
        expected: Option<&HostKeyFingerprint>,
    ) -> Result<HostKeyFingerprint> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "export ORBIT_SSH_PID=$$; exec ssh \"$@\"", "orbit"]);
        run(command, target, expected)
    }

    fn run(
        mut command: Command,
        target: &RemoteTarget,
        expected: Option<&HostKeyFingerprint>,
    ) -> Result<HostKeyFingerprint> {
        target.validate()?;
        let scratch = Scratch::new()?;
        let helper = scratch.0.join("askpass");
        let prompt = scratch.0.join("prompt");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&helper)?
            .write_all(HELPER.as_bytes())?;
        command
            .args([
                "-NT",
                "-S",
                "none",
                "-oBatchMode=no",
                "-oStrictHostKeyChecking=ask",
                "-oFingerprintHash=sha256",
                "-oPreferredAuthentications=none",
                "-oPasswordAuthentication=no",
                "-oKbdInteractiveAuthentication=no",
                "-oPubkeyAuthentication=no",
                "-oClearAllForwardings=yes",
                "-oPermitLocalCommand=no",
                "-oRemoteCommand=none",
                "-oForkAfterAuthentication=no",
                "-oConnectTimeout=10",
                "-oConnectionAttempts=1",
                "-oLogLevel=INFO",
            ])
            .args(HOST_KEY_POLICY);
        if let Some(port) = target.port {
            command.arg("-p").arg(port.to_string());
        }
        let (mut reader, writer) = UnixStream::pair()?;
        reader.set_nonblocking(true)?;
        let mut child = command
            .args(["--", target.host.trim()])
            .env_remove(ASKPASS_SECRET_ENV)
            .env("LC_ALL", "C")
            .env("DISPLAY", "orbit")
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("SSH_ASKPASS", helper)
            .env("ORBIT_KEY_PROMPT", &prompt)
            .env("ORBIT_KEY_ALGORITHM", expected.map_or("", |k| &k.algorithm))
            .env(
                "ORBIT_KEY_FINGERPRINT",
                expected.map_or("", |k| &k.fingerprint),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(OwnedFd::from(writer))
            .spawn()?;
        // ConnectTimeout doesn't bound DNS, proxies or a server that accepts
        // unauthenticated connections. Never wait on an inherited stderr pipe.
        let deadline = Instant::now() + Duration::from_secs(15);
        const LIMIT: usize = 64 * 1024;
        let mut stderr = Vec::new();
        loop {
            let exited = child.try_wait()?.is_some();
            let _ = (&mut reader)
                .take((LIMIT - stderr.len()) as u64)
                .read_to_end(&mut stderr);
            if exited && stderr.len() < LIMIT {
                break;
            }
            if Instant::now() >= deadline || stderr.len() >= LIMIT {
                let _ = child.kill();
                let _ = child.wait();
                bail!("SSH host key check exceeded time or output limit");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let stderr = String::from_utf8_lossy(&stderr);
        ensure!(
            !stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
            "REMOTE HOST IDENTIFICATION HAS CHANGED"
        );
        let line = fs::read_to_string(prompt).unwrap_or_default();
        let (algorithm, fingerprint) = line
            .split_once(" key fingerprint is")
            .ok_or_else(|| anyhow::anyhow!("SSH did not request first-use host verification"))?;
        let fingerprint = fingerprint
            .strip_prefix(": ")
            .or_else(|| fingerprint.strip_prefix(' ')?.strip_suffix('.'))
            .unwrap_or_default();
        let key = HostKeyFingerprint::new(algorithm, fingerprint, target)?;
        if let Some(expected) = expected {
            ensure!(&key == expected, "SSH host key changed since inspection");
            ensure!(
                stderr
                    .lines()
                    .any(|l| l.starts_with("Warning: Permanently added '")
                        && l.ends_with("to the list of known hosts.")),
                "SSH did not confirm saving the host key"
            );
        }
        Ok(key)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::remote::{remote_shell_args, ssh_args};

        fn target() -> RemoteTarget {
            RemoteTarget {
                host: "orbit.invalid".into(),
                port: Some(2122),
                dir: "/".into(),
            }
        }

        #[test]
        fn normal_paths_override_permissive_config() {
            let target = target();
            for args in [
                ssh_args(&target, "true", false),
                ssh_args(&target, "true", true),
                remote_shell_args(&target).unwrap(),
            ] {
                assert!(args.iter().any(|s| s == "-oStrictHostKeyChecking=yes"));
                assert!(args.iter().any(|s| s == "-oControlPath=none"));
                assert!(args.iter().any(|s| s == "-oVerifyHostKeyDNS=no"));
            }
        }

        #[test]
        fn askpass_only_returns_the_exact_approved_fingerprint() {
            let target = target();
            let fingerprint = format!("SHA256:{}", "A".repeat(43));
            let prompt = format!("The authenticity of host 'orbit.invalid' can't be established.\nED25519 key fingerprint is {fingerprint}.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ");
            let fake = |text: &str, answer: &str| {
                let mut cmd = Command::new("/bin/sh");
                cmd.args([
                    "-c",
                    r#"export ORBIT_SSH_PID=$$
"$SSH_ASKPASS" "$PROMPT" > "$ORBIT_KEY_PROMPT.answer"
IFS= read -r answer < "$ORBIT_KEY_PROMPT.answer"
[ "$answer" = "$EXPECTED" ] || { rm -f "$ORBIT_KEY_PROMPT"; exit 1; }
printf "Warning: Permanently added 'orbit.invalid' (ED25519) to the list of known hosts.\n" >&2
exit 255"#,
                    "ssh",
                ])
                .env("PROMPT", text)
                .env("EXPECTED", answer);
                cmd
            };
            let key = run(fake(&prompt, "no"), &target, None).unwrap();
            assert_eq!(key.fingerprint, fingerprint);
            run(fake(&prompt, &fingerprint), &target, Some(&key)).unwrap();
            let changed = prompt.replace("AAAA", "BBBB");
            assert!(run(fake(&changed, "no"), &target, Some(&key)).is_err());
            assert!(run(fake("Password: ", ""), &target, None).is_err());
            assert!(approve_host_key(
                &RemoteTarget {
                    port: None,
                    ..target
                },
                &key
            )
            .is_err());
        }

        #[test]
        #[ignore = "requires OpenSSH sshd with inetd support; no network or user known_hosts"]
        fn openssh_inspects_pins_and_refuses_replacement() {
            let tmp = Scratch::new().unwrap();
            let known = tmp.0.join("known");
            let connect = |name: &str, expected: Option<&HostKeyFingerprint>| {
                let path = tmp.0.join(name);
                if !path.exists() {
                    assert!(Command::new("ssh-keygen")
                        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                        .arg(&path)
                        .status()
                        .unwrap()
                        .success());
                }
                let mut command = Command::new("/bin/sh");
                command
                    .args([
                        "-c",
                        "export ORBIT_SSH_PID=$$; exec ssh \"$@\"",
                        "orbit",
                        "-F",
                        "/dev/null",
                        "-oGlobalKnownHostsFile=none",
                    ])
                    .arg(format!("-oUserKnownHostsFile=\"{}\"", known.display()))
                    .arg(format!(
                        "-oProxyCommand=/usr/sbin/sshd -i -f /dev/null -h {}",
                        crate::remote::shell_quote(path.to_str().unwrap())
                    ));
                run(command, &target(), expected)
            };
            let key = connect("first", None).unwrap();
            assert_eq!(key.algorithm, "ED25519");
            assert!(connect("second", Some(&key)).is_err());
            assert!(!known.exists());
            connect("first", Some(&key)).unwrap();
            let saved = fs::read_to_string(&known).unwrap();
            assert!(saved.contains("[orbit.invalid]:2122"));
            assert!(connect("first", None).is_err());
            assert!(connect("second", None)
                .unwrap_err()
                .to_string()
                .contains("HAS CHANGED"));
            assert_eq!(fs::read_to_string(known).unwrap(), saved);
        }
    }
}
