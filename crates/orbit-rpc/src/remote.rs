//! Remote pi sessions over SSH.
//!
//! `ssh <host> sh -c '<login dispatch>' orbit '<launch script>'` runs `pi --mode rpc` on another
//! machine. The RPC protocol is already JSONL over stdio, and ssh forwards
//! stdio unchanged, so the same [`PiClient`](crate::PiClient) transport drives
//! the remote agent. Short host scripts also supply Git and explorer data
//! (see `crates/orbit-pi/docs/remote-sessions.md`).
//!
//! Safety: the launch script installs Orbit's access guard on the host and
//! refuses to start pi unless the guard file is in place, so a remote session
//! never runs unguarded. The host's access mode is pinned to `supervised` on
//! every launch.

use anyhow::{bail, Result};

mod host_key;
pub use host_key::{approve_host_key, inspect_host_key, HostKeyFingerprint};

// Command-line values win over permissive host and wildcard config stanzas.
// The proxy-command bypass is only present in newer OpenSSH releases.
const HOST_KEY_POLICY: &[&str] = &[
    "-oIgnoreUnknown=NoHostAuthenticationForProxyCommand",
    "-oNoHostAuthenticationForProxyCommand=no",
    "-oNoHostAuthenticationForLocalhost=no",
    "-oVerifyHostKeyDNS=no",
    "-oUpdateHostKeys=no",
];

fn strict_host_key(args: &mut Vec<String>) {
    args.push("-oStrictHostKeyChecking=yes".into());
    args.extend(HOST_KEY_POLICY.iter().map(|s| s.to_string()));
    // An existing external master would bypass host verification entirely.
    if !args.iter().any(|arg| arg == "-S") {
        args.push("-oControlPath=none".into());
    }
}

/// Where the guard lives on the remote host, relative to `$HOME`.
pub const REMOTE_GUARD_DIR: &str = ".orbit-pi/remote-guard";

/// Exit status when the guard is missing (`EX_CONFIG`). Reported by the launch
/// script so the app can explain it instead of showing a bare exit.
pub const GUARD_MISSING_EXIT: i32 = 78;

/// The variable the askpass helper reads the password from. It is set on the
/// one ssh process that needs it and never written anywhere.
pub const ASKPASS_SECRET_ENV: &str = "ORBIT_SSH_AUTH_SECRET";

/// Set on the ssh process so a Windows native askpass re-exec of Orbit knows
/// it is acting as the helper, not starting the workbench.
pub const ASKPASS_HELPER_ENV: &str = "ORBIT_SSH_ASKPASS_HELPER";

/// What the native askpass says to one ssh prompt. Kept as data so the same
/// decision is unit-testable on every platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskpassReply {
    /// Print this line (a password or the host-trust `no`).
    Answer(String),
    /// Refuse an unknown host key. Never sends the account password.
    RefuseHostKey,
    /// Decline a local key passphrase so the password is never offered as one.
    DeclinePassphrase,
    /// ssh asked for a password but this process was given no secret.
    MissingSecret,
}

/// Decide the reply to an ssh askpass prompt using the same rules as
/// [`ASKPASS_SCRIPT`]. Host trust and key passphrases are handled before the
/// password is ever consulted.
pub fn askpass_reply(prompt: &str, secret: Option<&str>) -> AskpassReply {
    let lower = prompt.to_ascii_lowercase();
    if lower.contains("yes/no") {
        return AskpassReply::RefuseHostKey;
    }
    if lower.contains("assphrase") {
        return AskpassReply::DeclinePassphrase;
    }
    match secret {
        Some(secret) => AskpassReply::Answer(secret.to_owned()),
        None => AskpassReply::MissingSecret,
    }
}

fn emit_askpass_reply(
    reply: &AskpassReply,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    match reply {
        AskpassReply::Answer(answer) => {
            let _ = writeln!(out, "{answer}");
            let _ = out.flush();
            0
        }
        AskpassReply::RefuseHostKey => {
            let _ = writeln!(out, "no");
            let _ = out.flush();
            0
        }
        AskpassReply::DeclinePassphrase => 1,
        AskpassReply::MissingSecret => {
            let _ = writeln!(err, "orbit: ssh-askpass called without a password");
            1
        }
    }
}

/// Windows' native ssh-askpass is this same executable. When ssh launches it
/// with the helper marker and the prompt argument, this writes the answer to
/// stdout and returns the process exit code; otherwise `None` means the normal
/// app should start. The secret is read from the environment ssh inherited, so
/// it never appears in argv, a file or a log.
pub fn run_askpass_helper() -> Option<i32> {
    std::env::var_os(ASKPASS_HELPER_ENV)?;
    let prompt = std::env::args_os()
        .nth(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_default();
    let secret =
        std::env::var_os(ASKPASS_SECRET_ENV).map(|value| value.to_string_lossy().into_owned());
    let reply = askpass_reply(&prompt, secret.as_deref());
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut out = stdout.lock();
    let mut err = stderr.lock();
    Some(emit_askpass_reply(&reply, &mut out, &mut err))
}

/// The `SSH_ASKPASS` helper (POSIX sh). ssh runs it for every question it
/// would otherwise ask on a terminal, with the question as `$1`:
///
/// - "(yes/no…)" — trusting an unknown host key. Answered `no`: a host key is
///   verified separately, never accepted by the password helper.
/// - "passphrase" — unlocking a local key. Declined, so the account password
///   is never offered as a key passphrase; ssh moves on to the next method.
/// - anything else — a password or keyboard-interactive code: the secret.
pub const ASKPASS_SCRIPT: &str = r#"#!/bin/sh
# Orbit's ssh-askpass helper. Orbit asks for the password in its own dialog and
# passes it to this one ssh process in ORBIT_SSH_AUTH_SECRET; nothing is stored.
case "$1" in
  *yes/no*) printf 'no
'; exit 0 ;;
  *assphrase*) exit 1 ;;
esac
if [ "${ORBIT_SSH_AUTH_SECRET+x}" = "x" ]; then
  printf '%s
' "$ORBIT_SSH_AUTH_SECRET"
  exit 0
fi
printf 'orbit: ssh-askpass called without a password
' >&2
exit 1
"#;

/// A password for one ssh run: the helper script on disk and the secret.
#[derive(Clone, Copy)]
pub struct SshPassword<'a> {
    pub askpass: &'a std::path::Path,
    pub secret: &'a str,
}

/// Point `command` at the askpass helper with `password`. `SSH_ASKPASS_REQUIRE
/// =force` makes ssh use the helper with no terminal; a `DISPLAY` is supplied
/// when unset because older ssh builds only consult askpass when one exists.
pub fn apply_password(command: &mut std::process::Command, password: SshPassword<'_>) {
    command
        .env("SSH_ASKPASS", password.askpass)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env(ASKPASS_HELPER_ENV, "1")
        .env(ASKPASS_SECRET_ENV, password.secret);
    if std::env::var_os("DISPLAY").is_none() {
        command.env("DISPLAY", "orbit");
    }
}

/// Whether ssh's stderr says the server refused every credential offered —
/// the case a password can fix.
pub fn is_auth_failure(stderr: &str) -> bool {
    let text = stderr.to_lowercase();
    let denied = text.match_indices("permission denied (").any(|(ix, _)| {
        let methods = &text[ix + "permission denied (".len()..];
        [
            "publickey",
            "password",
            "keyboard-interactive",
            "hostbased",
            "gssapi-with-mic",
        ]
        .iter()
        .any(|method| methods.starts_with(method))
    });
    denied
        || text.contains("authentication failed")
        || text.contains("too many authentication failures")
}

/// Whether the server allows password (or keyboard-interactive) logins at
/// all, read from the methods ssh lists after `Permission denied`.
pub fn offers_password(stderr: &str) -> bool {
    let text = stderr.to_lowercase();
    text.contains("password") || text.contains("keyboard-interactive")
}

/// Why ssh refused the host key, when it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyProblem {
    /// The host is not in `known_hosts` yet.
    Unknown,
    /// The host's key differs from the one trusted before.
    Changed,
}

/// Read a host-key refusal out of ssh's stderr.
pub fn host_key_problem(stderr: &str) -> Option<HostKeyProblem> {
    if stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        Some(HostKeyProblem::Changed)
    } else if stderr.contains("Host key verification failed") {
        Some(HostKeyProblem::Unknown)
    } else {
        None
    }
}

/// A remote working directory reached over SSH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTarget {
    /// An `~/.ssh/config` alias or `user@host`. Passed to ssh after `--`.
    pub host: String,
    pub port: Option<u16>,
    /// Absolute path on the remote host, where pi is rooted.
    pub dir: String,
}

/// One file the launch script writes into [`REMOTE_GUARD_DIR`].
#[derive(Debug, Clone, Copy)]
pub struct RemoteFile<'a> {
    pub name: &'a str,
    pub contents: &'a str,
}

/// An extension the launch script installs beside the guard, in
/// `~/.orbit-pi/<dir>` on the host, and loads with `--extension`. Unlike the
/// guard it is not a safety boundary: it adds behavior (the workflow scope),
/// so a session never refuses to start over one.
#[derive(Debug, Clone, Copy)]
pub struct RemoteExtension<'a> {
    /// A plain directory name under `~/.orbit-pi` (`remote-workflow`).
    pub dir: &'a str,
    /// Its files; one must be `index.js`, the entry point.
    pub files: &'a [RemoteFile<'a>],
}

/// Everything a remote session launch carries besides the target.
#[derive(Debug, Clone, Copy, Default)]
pub struct RemoteLaunch<'a> {
    /// The access guard, written into [`REMOTE_GUARD_DIR`]. Required: the
    /// script refuses to start pi without it.
    pub guard: &'a [RemoteFile<'a>],
    /// More extensions, each in its own directory.
    pub extensions: &'a [RemoteExtension<'a>],
    /// Environment for pi (`ORBIT_WORKFLOW_MODE`). Names must be plain
    /// `[A-Z_][A-Z0-9_]*`; values are shell-quoted. Never a secret: the
    /// script travels on the ssh command line.
    pub env: &'a [(&'a str, &'a str)],
    /// Whether to load trust-gated project resources on the host. Defaults to
    /// false so constructing a launch cannot grant trust accidentally.
    pub approve_project: bool,
}

impl RemoteTarget {
    /// Reject anything that could change the meaning of the ssh command line
    /// or the remote script. Values are also shell-quoted; this is the second
    /// line of defense, and it turns bad config into a clear error.
    pub fn validate(&self) -> Result<()> {
        let host = self.host.trim();
        if host.is_empty() {
            bail!("remote host is empty");
        }
        if host.starts_with('-') {
            bail!("remote host `{host}` must not start with `-`");
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            bail!("remote host `{host}` contains whitespace or control characters");
        }
        if self.port == Some(0) {
            bail!("remote port must be between 1 and 65535");
        }
        if !self.dir.starts_with('/') {
            bail!("remote directory `{}` must be an absolute path", self.dir);
        }
        if self
            .dir
            .chars()
            .any(|c| c == '\n' || c == '\r' || c == '\0')
        {
            bail!("remote directory contains a line break or NUL");
        }
        Ok(())
    }
}

/// Quote one word for POSIX `sh`: wrap in single quotes, escaping embedded
/// single quotes. Always safe for any input.
pub fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Runs a script in the user's own login environment, the way t3code
/// launches: bash, zsh and ksh read their own login files (where installers put
/// `PATH`), then hand the script to a plain `sh`, so the script never depends
/// on the login shell's dialect. Any other shell gets `sh -l`. `$1` is the
/// script.
pub const LOGIN_DISPATCH: &str = r#"case "${SHELL##*/}" in bash|zsh|ksh) exec "$SHELL" -l -c 'exec sh -c "$1"' orbit "$1" ;; *) exec sh -l -c "$1" ;; esac"#;

/// Exit status when no `pi` is found, on PATH or in the usual install places.
pub const PI_MISSING_EXIT: i32 = 127;

/// What the scripts print (on stderr) when no `pi` is found.
pub const PI_MISSING_MESSAGE: &str = "orbit: pi is not installed on this host";

/// Find `pi` and leave its path in `$PI`. Login `PATH` first; then the places
/// pi's installers and npm put it, which a non-interactive login shell often
/// misses (Ubuntu's `~/.bashrc` stops early outside a terminal, so a `PATH`
/// line added there never applies). A pi found outside `PATH` brings its own
/// directory onto `PATH`, so the `node` beside an npm or nvm install resolves.
fn locate_pi() -> String {
    format!(
        r#"PI=$(command -v pi 2>/dev/null || true)
if [ -z "$PI" ]; then
  for c in "$HOME/.pi/agent/bin/pi" "$HOME/.local/bin/pi" "$HOME/.npm-global/bin/pi" "$HOME/.bun/bin/pi" "$HOME/.local/share/pnpm/pi" /usr/local/bin/pi /opt/homebrew/bin/pi "$HOME"/.nvm/versions/node/*/bin/pi; do
    if [ -x "$c" ]; then PI=$c; break; fi
  done
fi
[ -n "$PI" ] || {{ echo '{PI_MISSING_MESSAGE}' >&2; exit {PI_MISSING_EXIT}; }}
PATH="${{PI%/*}}:$PATH"; export PATH
"#
    )
}

#[cfg(unix)]
mod sharing {
    use std::collections::HashMap;
    use std::fs;
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::Path;
    use std::process::Command;
    use std::sync::{LazyLock, Mutex};

    use super::RemoteTarget;

    // Background helpers refresh eligibility. The foreground RPC spawn only
    // reads the last result, never running ssh -G or touching disk on a frame.
    type Account = (String, Option<u16>);
    static SOCKETS: LazyLock<Mutex<HashMap<Account, String>>> = LazyLock::new(Mutex::default);

    fn account(target: &RemoteTarget) -> Account {
        (target.host.trim().to_owned(), target.port)
    }

    pub(super) fn path(target: &RemoteTarget) -> Option<String> {
        SOCKETS.lock().unwrap().get(&account(target)).cloned()
    }

    pub(super) fn prepare(target: &RemoteTarget) {
        let path = discover(target);
        let mut sockets = SOCKETS.lock().unwrap();
        let key = account(target);
        if let Some(path) = path {
            sockets.insert(key, path);
        } else {
            sockets.remove(&key);
        }
    }

    fn discover(target: &RemoteTarget) -> Option<String> {
        target.validate().ok()?;
        let mut ssh = Command::new("ssh");
        ssh.args(["-G", "-T", "-o", "BatchMode=yes"]);
        if let Some(port) = target.port {
            ssh.arg("-p").arg(port.to_string());
        }
        let config = ssh.args(["--", target.host.trim()]).output().ok()?;
        if !config.status.success() || !eligible(std::str::from_utf8(&config.stdout).ok()?) {
            return None;
        }
        let home = std::env::var_os("HOME")?;
        let home = Path::new(&home);
        let path = socket_path(home, target)?;
        private_dir(home, &home.join(".orbit-pi/ssh"))?;
        Some(path)
    }

    fn eligible(config: &str) -> bool {
        // Leave user-managed masters and forwarding lifetimes to OpenSSH.
        config
            .lines()
            .any(|l| matches!(l, "controlmaster false" | "controlmaster no"))
            && config.lines().all(|line| match line.split_once(' ') {
                Some(("controlpath" | "localforward" | "remoteforward" | "dynamicforward", _)) => {
                    false
                }
                Some(("controlpersist" | "forwardagent" | "forwardx11", value)) => {
                    matches!(value, "no" | "false")
                }
                _ => true,
            })
    }

    fn socket_path(home: &Path, target: &RemoteTarget) -> Option<String> {
        // %C includes the resolved host, user and port. Also separate aliases
        // with different identities/routes to the same endpoint.
        let mut hash = DefaultHasher::new();
        // Never attach to a pre-strict-checking Orbit master.
        ("strict", account(target)).hash(&mut hash);
        let home_str = home.to_str()?;
        let dir = home.join(".orbit-pi/ssh");
        let path = format!("{}/{:010x}%C", dir.to_str()?, hash.finish() >> 24);
        // %C expands to 40 bytes. OpenSSH 10.5 adds a dot and 16 random
        // characters before linking the final socket. macOS allows 103 bytes.
        if !home.is_absolute() || home_str.contains(['%', '$']) || path.len() - 2 + 40 + 17 >= 104 {
            return None;
        }
        Some(path)
    }

    fn private_dir(home: &Path, dir: &Path) -> Option<()> {
        let owner = fs::metadata(home).ok()?.uid();
        for parent in [dir.parent()?, dir] {
            if let Err(e) = fs::DirBuilder::new().mode(0o700).create(parent) {
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return None;
                }
            }
            let meta = fs::symlink_metadata(parent).ok()?;
            let forbidden = if parent == dir { 0o077 } else { 0o022 };
            if !meta.is_dir() || meta.uid() != owner || meta.mode() & (0o700 | forbidden) != 0o700 {
                return None;
            }
        }
        Some(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        use std::os::unix::fs::{symlink, PermissionsExt};

        #[test]
        fn socket_fits_with_openssh_suffix_and_separates_aliases_not_projects() {
            let home = Path::new("/Users/example-user12");
            let mut target = RemoteTarget {
                host: "prod".into(),
                port: None,
                dir: "/one".into(),
            };
            let path = socket_path(home, &target).unwrap();
            assert_eq!(path.replace("%C", &"a".repeat(40)).len() + 17, 103);
            assert!(socket_path(Path::new("/Users/example-user123"), &target).is_none());
            target.dir = "/two".into();
            assert_eq!(socket_path(home, &target).unwrap(), path);
            target.host = "staging".into();
            assert_ne!(socket_path(home, &target).unwrap(), path);
        }

        #[test]
        fn existing_multiplexing_and_forwards_are_not_overridden() {
            let base = "controlmaster false\ncontrolpersist no\nforwardagent no\n";
            assert!(eligible(base));
            assert!(!eligible("controlmaster auto\n"));
            assert!(!eligible(""));
            for option in [
                "controlpath /private/socket",
                "localforward 8080 localhost:80",
                "remoteforward 9000 localhost:90",
                "forwardagent yes",
                "forwardx11 yes",
            ] {
                assert!(!eligible(&format!("{base}{option}\n")), "{option}");
            }
        }

        #[test]
        fn control_directory_must_be_private_and_not_a_symlink() {
            let home = std::env::temp_dir().join(format!("orbit-ssh-dir-{}", std::process::id()));
            fs::create_dir(&home).unwrap();
            let dir = home.join(".orbit-pi/ssh");
            private_dir(&home, &dir).unwrap();
            private_dir(&home, &dir).unwrap();
            assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(private_dir(&home, &dir).is_none());
            fs::remove_dir(&dir).unwrap();
            symlink(&home, &dir).unwrap();
            assert!(private_dir(&home, &dir).is_none());
            fs::remove_dir_all(home).unwrap();
        }
    }
}

/// Refresh sharing for this SSH account from a background helper, before
/// building its argv. Unsupported clients and unsafe paths keep direct SSH.
pub fn prepare_ssh_sharing(target: &RemoteTarget) {
    #[cfg(unix)]
    sharing::prepare(target);
    #[cfg(not(unix))]
    let _ = target;
}

/// The argv passed to `ssh` (everything after the binary name).
///
/// `-T` and `BatchMode=yes` make ssh non-interactive: a host that needs a
/// password fails fast with its own message instead of hanging the app. The
/// keepalive lets a dead link surface as an exited process.
///
/// `askpass` is whether ssh may ask once for a password through the askpass
/// helper; it is a mode switch, and no secret ever appears in argv.
pub fn ssh_args(target: &RemoteTarget, remote_script: &str, askpass: bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "-T",
        "-o",
        // Without a password, never ask: keys and the agent only. With one,
        // ssh may ask once, through the askpass helper (see `apply_password`).
        if askpass {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        },
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    // An Orbit-managed master must never inherit the askpass secret.
    #[cfg(unix)]
    if !askpass {
        if let Some(path) = sharing::path(target) {
            args.extend([
                "-o".into(),
                "ControlMaster=auto".into(),
                "-o".into(),
                "ControlPersist=60".into(),
                "-S".into(),
                path,
            ]);
        }
    }
    strict_host_key(&mut args);
    if askpass {
        // One try: the helper answers every prompt with the same secret, so a
        // wrong password would otherwise be sent three times.
        args.push("-o".into());
        args.push("NumberOfPasswordPrompts=1".into());
    }
    if let Some(port) = target.port {
        args.push("-p".into());
        args.push(port.to_string());
    }
    args.push("--".into());
    args.push(target.host.trim().to_string());
    // ssh joins its remote arguments with spaces and the remote login shell
    // parses the result, so the dispatcher and the script each travel as one
    // quoted word (`orbit` is the dispatcher's `$0`, the script its `$1`).
    args.push(remote_command(remote_script));
    args
}

/// The one remote word ssh hands the host's login shell: the login dispatcher
/// with `script` as its `$1`.
fn remote_command(script: &str) -> String {
    format!(
        "sh -c {} orbit {}",
        shell_quote(LOGIN_DISPATCH),
        shell_quote(script)
    )
}

/// `pi /login <provider>` on the host, for a terminal the user is watching:
/// pi is found the way sessions find it, then replaces the shell so the login
/// flow owns the terminal. `provider` must be a plain id (it reaches a shell).
pub fn login_script(provider: Option<&str>) -> Result<String> {
    let arg = match provider {
        // No provider: pi's own `/login` picker, which offers every OAuth and
        // API-key provider.
        None => String::new(),
        Some(id) => {
            let plain = !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            if !plain {
                bail!("provider id `{id}` is not a plain id");
            }
            format!(" {id}")
        }
    };
    Ok(format!(
        "set -eu\n{}exec \"$PI\" /login{arg}\n",
        locate_pi()
    ))
}

/// What [`list_models_script`] prints before anything else.
pub const LIST_MODELS_STARTED: &str = "orbit-models: started";

/// List the models the host's pi can use, the providers signed in there
/// included: `pi --list-models` reads the host's own credentials and prints
/// one row per usable model (provider, id, context, max output, thinking,
/// images) and never a credential. Read-only.
pub fn list_models_script() -> String {
    format!(
        "set -eu\nprintf '%s\\n' '{LIST_MODELS_STARTED}'\n{}PI_SKIP_VERSION_CHECK=1 \"$PI\" --list-models </dev/null\n",
        locate_pi()
    )
}

/// A whole command line for a local shell that runs `script` on the host in
/// an interactive terminal, every word quoted. `-t` gives the remote side a
/// terminal for passwords and pi login prompts, not host-key approval.
pub fn interactive_ssh_command(target: &RemoteTarget, script: &str) -> Result<String> {
    let words = interactive_ssh_args(target, script)?;
    Ok(std::iter::once("ssh")
        .chain(words.iter().map(String::as_str))
        .map(shell_quote)
        .collect::<Vec<_>>()
        .join(" "))
}

/// Direct PTY argv, not a local shell command. A missing workspace must
/// terminate the tab rather than leave a prompt in the host's home directory.
pub fn remote_shell_args(target: &RemoteTarget) -> Result<Vec<String>> {
    let script = format!(
        r#"cd -- {} || exit 66
exec "${{SHELL:-/bin/sh}}" -i"#,
        shell_quote(&target.dir)
    );
    interactive_ssh_args(target, &script)
}

fn interactive_ssh_args(target: &RemoteTarget, script: &str) -> Result<Vec<String>> {
    target.validate()?;
    let mut words = vec!["-t".to_string()];
    strict_host_key(&mut words);
    if let Some(port) = target.port {
        words.push("-p".into());
        words.push(port.to_string());
    }
    words.push("--".into());
    words.push(target.host.trim().to_string());
    words.push(remote_command(script));
    Ok(words)
}

/// A dedicated loopback forward for one remote port. It never joins an
/// Orbit-managed master (forwardings belong to the channel that requested
/// them), so adding or closing one cannot disturb a session's connection
/// sharing. User-configured forwards still apply to this ssh process, as they
/// would to any dedicated ssh invocation.
pub fn forward_args(
    target: &RemoteTarget,
    local_port: u16,
    remote_port: u16,
    password: bool,
) -> Result<Vec<String>> {
    target.validate()?;
    if local_port == 0 || remote_port == 0 {
        bail!("port must be between 1 and 65535");
    }
    let mut args: Vec<String> = vec![
        "-N".into(),
        "-T".into(),
        "-o".into(),
        if password { "BatchMode=no" } else { "BatchMode=yes" }.into(),
        "-o".into(),
        "ExitOnForwardFailure=yes".into(),

        "-o".into(),
        "ConnectTimeout=15".into(),
        "-o".into(),
        "ServerAliveInterval=15".into(),
        "-o".into(),
        "ServerAliveCountMax=3".into(),
        "-o".into(),
        "PermitLocalCommand=no".into(),
        "-o".into(),
        "RemoteCommand=none".into(),
        "-o".into(),
        "RequestTTY=no".into(),
    ];
    strict_host_key(&mut args);
    args.extend([
        "-L".into(),
        format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}"),
    ]);
    if let Some(port) = target.port {
        args.push("-p".into());
        args.push(port.to_string());
    }
    args.push("--".into());
    args.push(target.host.trim().to_string());
    Ok(args)
}

/// Build the POSIX script that installs the guard (and any other extensions),
/// pins the access mode and execs `pi --mode rpc`. Files are written with
/// quoted heredocs, so their contents are never interpreted by the shell.
///
/// Fails if a file's contents would end the heredoc early, or a name, a
/// directory or an environment variable is not plain.
pub fn launch_script(target: &RemoteTarget, launch: &RemoteLaunch<'_>) -> Result<String> {
    target.validate()?;
    let mut script = String::from("set -eu\n");
    script.push_str(&format!("G=\"$HOME/{REMOTE_GUARD_DIR}\"\n"));
    script.push_str("mkdir -p \"$G\" \"$HOME/.orbit-pi\"\n");
    write_files(&mut script, "$G", launch.guard)?;
    let mut extension_args = String::new();
    for extension in launch.extensions {
        if !is_plain_file_name(extension.dir) || extension.dir == "remote-guard" {
            bail!(
                "extension directory `{}` is not a plain name",
                extension.dir
            );
        }
        if !extension.files.iter().any(|file| file.name == "index.js") {
            bail!("extension `{}` has no index.js", extension.dir);
        }
        let dir = format!("$HOME/.orbit-pi/{}", extension.dir);
        script.push_str(&format!("mkdir -p \"{dir}\"\n"));
        write_files(&mut script, &dir, extension.files)?;
        extension_args.push_str(&format!(" --extension \"{dir}/index.js\""));
    }
    let mut env = String::new();
    for (name, value) in launch.env {
        if !is_env_name(name) {
            bail!("environment variable `{name}` is not a plain name");
        }
        env.push_str(&format!(" {name}={}", shell_quote(value)));
    }
    // Orbit owns `~/.orbit-pi` on the host. The guard reads this file fresh on
    // every tool call; pinning it keeps a remote session supervised no matter
    // what the host's file said before.
    script
        .push_str("printf '%s\\n' '{\"mode\":\"supervised\"}' > \"$HOME/.orbit-pi/access.json\"\n");
    script.push_str(&format!(
        "cd -- {dir} || exit 66\n",
        dir = shell_quote(&target.dir)
    ));
    script.push_str(&format!(
        "[ -f \"$G/index.js\" ] || {{ echo 'orbit: access guard missing on host; refusing to start pi' >&2; exit {GUARD_MISSING_EXIT}; }}\n"
    ));
    script.push_str(&locate_pi());
    let project_trust = if launch.approve_project {
        "--approve"
    } else {
        "--no-approve"
    };
    script.push_str(&format!(
        "exec env PI_SKIP_VERSION_CHECK=1{env} \"$PI\" --mode rpc {project_trust} --extension \"$G/index.js\"{extension_args}\n",
    ));
    Ok(script)
}

/// The supervisor binary's path in the login account's home.
pub const SUPERVISOR_PATH: &str = "$HOME/.orbit-pi/bin/orbit-supervisor";

/// A run id is also a directory name and a protocol identity. Keep it to
/// characters that are safe in both a quoted shell word and a JSON string.
pub fn validate_run_id(run_id: &str) -> Result<()> {
    let mut chars = run_id.chars();
    if run_id.is_empty()
        || run_id.len() > 128
        || !chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        bail!("invalid supervisor run id");
    }
    Ok(())
}

/// Launch a durable supervisor that owns the guarded pi child. The command
/// returns only after the supervisor's socket accepts a connection; the SSH
/// session that ran it can then close without stopping pi.
pub fn supervisor_launch_script(
    target: &RemoteTarget,
    launch: &RemoteLaunch<'_>,
    run_id: &str,
) -> Result<String> {
    validate_run_id(run_id)?;
    let inner = launch_script(target, launch)?;
    let trust = if launch.approve_project {
        "trusted"
    } else {
        "untrusted"
    };
    // A failed launch leaves [`SUPERVISOR_LAUNCH_FAILED`] in the run folder,
    // so a bridge waiting for this run gives up at once instead of timing out.
    Ok(format!(
        "\"{SUPERVISOR_PATH}\" launch --run-dir \"$HOME/.orbit-pi/runs/{run_id}\" --run-id {run_id} --workspace {dir} --trust {trust} -- sh -c {inner} || {{ status=$?; mkdir -p \"$HOME/.orbit-pi/runs/{run_id}\" && : > \"$HOME/.orbit-pi/runs/{run_id}/{SUPERVISOR_LAUNCH_FAILED}\"; exit \"$status\"; }}
",
        dir = shell_quote(&target.dir),
        inner = shell_quote(&inner),
    ))
}

/// The run folder's socket name; `supervisor::SOCKET_FILE` on the host. The
/// supervisor module is Unix-only, while this script is built on any client.
const SUPERVISOR_SOCKET_FILE: &str = "supervisor.sock";

/// Left in a run folder by [`supervisor_launch_script`] when the launch failed.
pub const SUPERVISOR_LAUNCH_FAILED: &str = "launch-failed";

/// How long a bridge started beside its launch waits for the supervisor.
pub const SUPERVISOR_START_WAIT_SECS: u32 = 90;

/// Attach SSH stdio to an existing supervisor. The bridge never starts or
/// stops pi; losing it only disconnects the transport.
///
/// With `wait_for_start` the bridge is opened while the install and launch
/// still run on their own connections (so the app never waits on them): it
/// waits on the host, up to [`SUPERVISOR_START_WAIT_SECS`], for the run's
/// socket, and gives up as soon as the launch reports failure.
pub fn supervisor_bridge_script(run_id: &str, wait_for_start: bool) -> Result<String> {
    validate_run_id(run_id)?;
    let wait = match wait_for_start {
        true => format!(
            r#"run_dir="$HOME/.orbit-pi/runs/{run_id}"
waited=0
while [ ! -S "$run_dir/{socket}" ]; do
  if [ -e "$run_dir/{failed}" ]; then echo 'orbit: the supervisor could not start the agent' >&2; exit 69; fi
  if [ "$waited" -ge {limit} ]; then echo 'orbit: the supervisor did not start in time' >&2; exit 69; fi
  sleep 1
  waited=$((waited + 1))
done
"#,
            socket = SUPERVISOR_SOCKET_FILE,
            failed = SUPERVISOR_LAUNCH_FAILED,
            limit = SUPERVISOR_START_WAIT_SECS,
        ),
        false => String::new(),
    };
    Ok(format!(
        "{wait}exec \"{SUPERVISOR_PATH}\" bridge --run-dir \"$HOME/.orbit-pi/runs/{run_id}\"
"
    ))
}

/// Install the supervisor from stdin without exposing credentials in argv or
/// modifying an existing file in place. The caller supplies raw bytes.
pub fn supervisor_install_script() -> &'static str {
    r#"set -eu
mkdir -p "$HOME/.orbit-pi/bin"
tmp="$HOME/.orbit-pi/bin/.orbit-supervisor.$$"
trap 'rm -f "$tmp"' EXIT HUP INT TERM
cat > "$tmp"
[ -s "$tmp" ] || { echo 'orbit: empty supervisor binary' >&2; exit 65; }
chmod 700 "$tmp"
mv -f "$tmp" "$HOME/.orbit-pi/bin/orbit-supervisor"
trap - EXIT HUP INT TERM
"#
}

/// Append one quoted heredoc per file, writing it into the shell directory
/// expression `dir` (already quoted where it expands).
fn write_files(script: &mut String, dir: &str, files: &[RemoteFile<'_>]) -> Result<()> {
    let delimiter = "ORBIT_GUARD_EOF";
    for file in files {
        if !is_plain_file_name(file.name) {
            bail!("guard file name `{}` is not a plain name", file.name);
        }
        if file.contents.lines().any(|line| line == delimiter) {
            bail!(
                "guard file `{}` collides with the heredoc delimiter",
                file.name
            );
        }
        script.push_str(&format!(
            "cat > \"{dir}/{name}\" <<'{delimiter}'\n{contents}\n{delimiter}\n",
            name = file.name,
            contents = file.contents.trim_end_matches('\n'),
        ));
    }
    Ok(())
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// A read-only check that a host can run a remote session: ssh connects, the
/// directory exists, and `pi` is on the login PATH. It writes nothing on the
/// host (the guard and mode file are installed only by [`launch_script`]) and
/// prints `pi --version` on success, so "Test connection" can show what
/// answered. The exit codes match the launch script's.
pub fn probe_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    let dir = shell_quote(&target.dir);
    let mut script = String::from("set -eu\n");
    // The first thing Orbit's own script does. Its absence on stdout means the
    // host's login profile (`sh -l` reads /etc/profile and ~/.profile) ended
    // the connection before the check ran.
    script.push_str(&format!("printf '%s\\n' '{PROBE_STARTED}'\n"));
    script.push_str(&format!(
        "cd -- {dir} 2>/dev/null || {{ echo 'orbit: directory not found on host' >&2; exit 66; }}\n"
    ));
    script.push_str(&locate_pi());
    // Started the way a session starts it: no stdin, no update check. A
    // failure names its status and pi's own last line instead of ending the
    // connection with a bare code.
    script.push_str(
        "pibin=$PI; rc=0; out=$(PI_SKIP_VERSION_CHECK=1 \"$PI\" --version </dev/null 2>&1) || rc=$?\n",
    );
    script.push_str(&format!(
        "if [ \"$rc\" -ne 0 ]; then printf 'orbit: pi --version (%s) failed with status %s: %s\\n' \"$pibin\" \"$rc\" \"$(printf '%s\\n' \"$out\" | tail -n 1)\" >&2; exit {PI_FAILED_EXIT}; fi\n"
    ));
    script.push_str("printf '%s\\n' \"$out\" | tail -n 1\n");
    Ok(script)
}

/// Settings-only diagnostics. No agent launch, project loading, write test or
/// update check. Keep tool stderr and help text out of the report.
pub fn diagnostics_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        r#"set -eu
printf '%s\n' '{PROBE_STARTED}'
{node}export LC_ALL=C PI_CODING_AGENT_DIR=/dev/null PI_SKIP_VERSION_CHECK=1
version=$("$PI" --version </dev/null 2>/dev/null) || version=unknown
help=$("$PI" --no-approve --help </dev/null 2>/dev/null) || help=
for flag in '--mode ' rpc '--extension' '--approve' '--no-approve'; do
  case "$help" in *"$flag"*) ;; *) version=unsupported ;; esac
done
git_version=$(git --version 2>/dev/null) || git_version=missing
git_version=${{git_version#git version }}
space=directory
if cd -- {dir} 2>/dev/null && [ -r . ] && [ -x . ] && [ -w . ]; then
  space=$(df -Pk . 2>/dev/null | awk 'NR == 2 {{print $4}}') || space=unknown
fi
printf 'orbit-check:%s|%s|%s\n' "$version" "${{git_version%% *}}" "$space"
"#,
        node = node_on_path(),
        dir = shell_quote(&target.dir),
    ))
}

/// What [`probe_script`] prints before anything else.
pub const PROBE_STARTED: &str = "orbit-probe: started";

/// [`probe_script`]'s exit status when `pi --version` fails (`EX_SOFTWARE`).
pub const PI_FAILED_EXIT: i32 = 70;

/// The signal behind a shell exit status above 128 (a process killed by
/// signal N exits 128 + N), named the way `kill -l` names it.
pub fn signal_name(status: i32) -> Option<&'static str> {
    let name = match status.checked_sub(128)? {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        6 => "SIGABRT",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        24 => "SIGXCPU",
        25 => "SIGXFSZ",
        _ => return None,
    };
    Some(name)
}

/// What [`install_script`] prints, on stdout, at each stage. The app shows
/// the latest one as progress.
pub const INSTALL_STAGE_PREFIX: &str = "orbit-install: ";

/// Install pi for the login account, without a terminal and without sudo.
///
/// pi's installer (`https://pi.dev/install.sh`) runs unattended when there is
/// no `/dev/tty`: it installs with its defaults and leaves shell profiles
/// alone. It only stops when Node.js 22.19+ and npm are missing, because it
/// offers to install Node only after asking. So this script does that step
/// itself, the way the installer would: the latest Node 22 from nodejs.org,
/// checked against the release's SHA-256 list, into `~/.local/share/pi-node`
/// (the folder pi's launcher puts on `PATH` for itself). Unlike the
/// installer, a missing checksum tool refuses the download instead of
/// skipping the check. Then it runs pi's installer with stdin closed and
/// confirms the result with the same lookup sessions use.
pub fn install_script() -> String {
    format!(
        r#"set -eu
say() {{ printf '{INSTALL_STAGE_PREFIX}%s\n' "$1"; }}
fail() {{ printf 'orbit: %s\n' "$1" >&2; exit 1; }}
say started
case "$(uname -s)" in
  Linux) plat=linux ;;
  Darwin) plat=darwin ;;
  *) fail "pi can be installed on Linux and macOS only" ;;
esac
command -v curl >/dev/null 2>&1 || fail "curl is required to install pi; install curl on the server first"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
node_home="${{XDG_DATA_HOME:-$HOME/.local/share}}/pi-node"
PATH="$node_home/current/bin:$PATH"; export PATH
node_ok() {{
  command -v node >/dev/null 2>&1 && command -v npm >/dev/null 2>&1 &&
    node -e 'const [a,b]=process.versions.node.split(".").map(Number);process.exit(a>22||(a===22&&b>=19)?0:1)' >/dev/null 2>&1
}}
if ! node_ok; then
  say "downloading Node.js 22"
  case "$(uname -m)" in
    x86_64|amd64) arch=x64 ;;
    arm64|aarch64) arch=arm64 ;;
    *) fail "no Node.js build for CPU $(uname -m)" ;;
  esac
  command -v xz >/dev/null 2>&1 || fail "xz is required to unpack Node.js; install xz-utils on the server first"
  base=https://nodejs.org/dist/latest-v22.x
  curl -fsSL "$base/SHASUMS256.txt" -o "$tmp/SHASUMS256.txt" || fail "could not download the Node.js checksum list"
  name=$(grep -o "node-v[0-9.]*-$plat-$arch\.tar\.xz" "$tmp/SHASUMS256.txt" | head -n 1)
  [ -n "$name" ] || fail "no Node.js 22 build for $plat-$arch"
  curl -fsSL "$base/$name" -o "$tmp/$name" || fail "could not download $name"
  expected=$(grep " $name\$" "$tmp/SHASUMS256.txt" | awk '{{print $1}}')
  if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$name" | awk '{{print $1}}')
  elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$tmp/$name" | awk '{{print $1}}')
  else
    fail "sha256sum or shasum is required to verify Node.js"
  fi
  [ -n "$expected" ] && [ "$actual" = "$expected" ] || fail "the Node.js download did not match its published checksum"
  say "unpacking Node.js"
  mkdir -p "$node_home"
  tar -xJf "$tmp/$name" -C "$node_home"
  ln -sfn "$node_home/${{name%.tar.xz}}" "$node_home/current"
  node_ok || fail "Node.js was unpacked but does not run on this server"
fi
say "installing pi"
curl -fsSL https://pi.dev/install.sh -o "$tmp/pi-install.sh" || fail "could not download pi's installer"
sh "$tmp/pi-install.sh" </dev/null >"$tmp/install.log" 2>&1 || {{
  tail -n 5 "$tmp/install.log" >&2
  fail "pi's installer failed"
}}
{locate}
say "installed"
PI_SKIP_VERSION_CHECK=1 "$PI" --version </dev/null 2>&1 | tail -n 1
"#,
        locate = locate_pi()
    )
}

/// The JavaScript [`set_api_key_script`] runs with the host's Node: read the
/// key from stdin, merge `{type: "api_key", key}` into `auth.json` under the
/// provider id, write a 0600 temp file and rename it into place. A file it
/// cannot parse is left alone (the user's other sign-ins live there).
/// No single quotes: it travels inside a single-quoted shell word.
const SET_API_KEY_JS: &str = r#"const fs = require("fs");
const [file, id] = process.argv.slice(1);
let key = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => { key += chunk; });
process.stdin.on("end", () => {
  key = key.trim();
  if (!key) { console.error("orbit: no API key was sent"); process.exit(65); }
  let root = {};
  if (fs.existsSync(file)) {
    const raw = fs.readFileSync(file, "utf8");
    if (raw.trim()) {
      try { root = JSON.parse(raw); } catch (error) {
        console.error("orbit: auth.json on the server is not valid JSON; fix it by hand first");
        process.exit(65);
      }
      if (root === null || typeof root !== "object" || Array.isArray(root)) {
        console.error("orbit: auth.json on the server is not a JSON object; fix it by hand first");
        process.exit(65);
      }
    }
  }
  root[id] = { type: "api_key", key };
  const temp = file + ".orbit-" + process.pid;
  fs.writeFileSync(temp, JSON.stringify(root, null, 2) + "\n", { mode: 0o600 });
  fs.renameSync(temp, file);
  fs.chmodSync(file, 0o600);
  console.log("orbit: saved");
});
"#;

/// What [`set_api_key_script`] prints before anything else.
pub const KEY_STARTED: &str = "orbit-key: started";

/// Save an API key for `provider` in the host's `~/.pi/agent/auth.json`, the
/// file pi's `/login` writes. The key is read from **stdin**: it never
/// appears in a command line (visible to other users in `ps`) or a file on
/// either machine besides `auth.json` itself, which stays 0600. Runs with the
/// host's Node — pi's own (`~/.local/share/pi-node`) or the system's.
pub fn set_api_key_script(provider: &str) -> Result<String> {
    let plain = !provider.is_empty()
        && provider
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !plain {
        bail!("provider id `{provider}` is not a plain id");
    }
    Ok(format!(
        r#"set -eu
printf '%s\n' '{KEY_STARTED}'
umask 077
node_bin="${{XDG_DATA_HOME:-$HOME/.local/share}}/pi-node/current/bin"
if [ -x "$node_bin/node" ]; then PATH="$node_bin:$PATH"; export PATH; fi
command -v node >/dev/null 2>&1 || {{ echo 'orbit: Node.js is not available on this server; install pi first' >&2; exit 69; }}
agent="${{PI_CODING_AGENT_DIR:-$HOME/.pi/agent}}"
mkdir -p "$agent"
exec node -e {js} "$agent/auth.json" {provider}
"#,
        js = shell_quote(SET_API_KEY_JS),
        provider = shell_quote(provider)
    ))
}

/// The JavaScript [`set_workflow_mode_script`] runs with the host's Node:
/// merge `{<session id>: <mode>}` into `~/.orbit-pi/workflow.json`, the map
/// the workflow extension reads on every hook, through a temp file and a
/// rename. A file it cannot parse is replaced: Orbit owns it, and every
/// session's mode is also recorded in its own session file.
/// No single quotes: it travels inside a single-quoted shell word.
const SET_WORKFLOW_JS: &str = r#"const fs = require("fs");
const [file, id, mode] = process.argv.slice(1);
let root = {};
try {
  const parsed = JSON.parse(fs.readFileSync(file, "utf8"));
  if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) root = parsed;
} catch (error) {}
root[id] = mode;
const temp = file + ".orbit-" + process.pid;
fs.writeFileSync(temp, JSON.stringify(root) + "\n");
fs.renameSync(temp, file);
console.log("orbit: saved");
"#;

/// What [`set_workflow_mode_script`] prints before anything else.
pub const WORKFLOW_STARTED: &str = "orbit-workflow: started";

/// Record `mode` (a workflow wire id: `plan`, `build`, `ask`) for the pi
/// session `session_id` in the host's `~/.orbit-pi/workflow.json`, so the
/// workflow extension a remote session loads applies it from its next hook.
/// Runs with the Node that runs the host's pi.
pub fn set_workflow_mode_script(session_id: &str, mode: &str) -> Result<String> {
    let plain = |value: &str| {
        !value.is_empty()
            && value.len() <= 128
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !plain(session_id) {
        bail!("session id `{session_id}` is not a plain id");
    }
    if !plain(mode) {
        bail!("workflow mode `{mode}` is not a plain id");
    }
    Ok(format!(
        r#"set -eu
printf '%s\n' '{WORKFLOW_STARTED}'
{node}mkdir -p "$HOME/.orbit-pi"
exec node -e {js} "$HOME/.orbit-pi/workflow.json" {id} {mode}
"#,
        node = node_on_path(),
        js = shell_quote(SET_WORKFLOW_JS),
        id = shell_quote(session_id),
        mode = shell_quote(mode),
    ))
}

/// Put the Node that runs the host's pi on `PATH`: pi's own directory (an
/// npm or nvm install keeps `node` beside it), then the Node.js Orbit's
/// installer unpacks. Exits 69 when there is none.
pub fn node_on_path() -> String {
    format!(
        r#"{locate}node_bin="${{XDG_DATA_HOME:-$HOME/.local/share}}/pi-node/current/bin"
if [ -x "$node_bin/node" ]; then PATH="$node_bin:$PATH"; export PATH; fi
command -v node >/dev/null 2>&1 || {{ echo 'orbit: Node.js is not available on this server' >&2; exit 69; }}
"#,
        locate = locate_pi()
    )
}

/// What [`clone_script`] prints first; every later line starts with
/// [`CLONE_PREFIX`].
pub const CLONE_STARTED: &str = "orbit-clone: started";
/// The prefix of every [`clone_script`] result line: `done <path>`,
/// `existing <path>`, `failed <kind>` (`git-missing`, `not-empty`, `parent`,
/// `hostkey`, `publickey`, `login`, `not-found`, `other`) and `detail <line>`.
pub const CLONE_PREFIX: &str = "orbit-clone: ";

/// Whether `dest` names a folder the clone may create: `~/…` or absolute,
/// one line, and no `..` segment.
pub fn is_clone_destination(dest: &str) -> bool {
    let rest = match dest.strip_prefix("~/") {
        Some(rest) => rest,
        None if dest.starts_with('/') => dest,
        None => return false,
    };
    !rest.trim_matches('/').is_empty()
        && !dest.chars().any(|c| c == '\n' || c == '\r' || c == '\0')
        && !dest.split('/').any(|segment| segment == "..")
}

/// Clone `url` into `dest` on the host with the host's own `git` and its own
/// credentials. Git's errors stay on **stdout** as `detail` lines and the
/// script exits 0 for them: the ssh runner reads stderr for the *server's*
/// login problems, and a clone's "Permission denied (publickey)" is about the
/// git host, not this one. A checkout of the same `url` already at `dest` is
/// reused, so a retry after a failed file copy does not clone twice.
pub fn clone_script(url: &str, dest: &str) -> Result<String> {
    let url = url.trim();
    if url.is_empty()
        || url.starts_with('-')
        || url.len() > 2048
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        bail!("`{url}` is not a repository URL");
    }
    if !is_clone_destination(dest) {
        bail!("`{dest}` is not a folder under ~ or an absolute path");
    }
    let dest = match dest.strip_prefix("~/") {
        Some(rest) => format!("\"$HOME\"/{}", shell_quote(rest.trim_end_matches('/'))),
        None => shell_quote(dest.trim_end_matches('/')),
    };
    Ok(format!(
        r#"set -u
printf '%s\n' '{CLONE_STARTED}'
url={url}
dest={dest}
say() {{ printf '{CLONE_PREFIX}%s\n' "$1"; }}
fail() {{ say "failed $1"; exit 0; }}
command -v git >/dev/null 2>&1 || fail git-missing
if [ -d "$dest/.git" ] && [ "$(git -C "$dest" remote get-url origin 2>/dev/null)" = "$url" ]; then
  cd "$dest" && say "existing $(pwd -P)"
  exit 0
fi
if [ -e "$dest" ] && [ -n "$(ls -A "$dest" 2>/dev/null)" ]; then fail not-empty; fi
mkdir -p "$(dirname "$dest")" 2>/dev/null || fail parent
if err=$(GIT_TERMINAL_PROMPT=0 git clone --quiet -- "$url" "$dest" 2>&1 </dev/null); then
  cd "$dest" && say "done $(pwd -P)"
  exit 0
fi
case "$err" in
  *"Host key verification failed"*) kind=hostkey ;;
  *"Permission denied (publickey"*) kind=publickey ;;
  *"could not read Username"*|*"could not read Password"*|*"terminal prompts disabled"*|*"Authentication failed"*) kind=login ;;
  *"not found"*|*"does not exist"*) kind=not-found ;;
  *) kind=other ;;
esac
printf '%s\n' "$err" | tail -n 3 | while IFS= read -r line; do say "detail $line"; done
fail "$kind"
"#,
        url = shell_quote(url),
    ))
}

/// What [`transfer_inspect_script`] prints first; `key: value` lines follow.
pub const TRANSFER_INSPECT_STARTED: &str = "orbit-transfer-inspect: started";
/// Result lines from [`transfer_apply_script`]: `ok <head>` or
/// `failed <kind>\t<detail>`.
pub const TRANSFER_PREFIX: &str = "orbit-transfer: ";

/// Read whether `dest` is a clean checkout, missing, empty, or not a
/// repository. Read-only; `git` errors are reported as a `state:` line.
pub fn transfer_inspect_script(dest: &str) -> Result<String> {
    if !is_clone_destination(dest) {
        bail!("`{dest}` is not a folder under ~ or an absolute path");
    }
    let dest = match dest.strip_prefix("~/") {
        Some(rest) => format!("\"$HOME\"/{}", shell_quote(rest.trim_end_matches('/'))),
        None => shell_quote(dest.trim_end_matches('/')),
    };
    Ok(format!(
        r#"set -u
printf '%s\n' '{TRANSFER_INSPECT_STARTED}'
dest={dest}
if [ ! -e "$dest" ]; then echo 'state: missing'; exit 0; fi
if [ ! -d "$dest" ]; then echo 'state: not-dir'; exit 0; fi
if [ ! -d "$dest/.git" ]; then
  if [ -n "$(ls -A "$dest" 2>/dev/null)" ]; then echo 'state: not-empty'; else echo 'state: empty'; fi
  exit 0
fi
command -v git >/dev/null 2>&1 || {{ echo 'state: git-missing'; exit 0; }}
cd "$dest" 2>/dev/null || {{ echo 'state: unreadable'; exit 0; }}
echo 'state: repo'
printf 'branch: %s\n' "$(git symbolic-ref --quiet --short HEAD 2>/dev/null || true)"
printf 'head: %s\n' "$(git rev-parse HEAD 2>/dev/null || true)"
if [ -n "$(git status --porcelain --untracked-files=all --ignore-submodules=none 2>/dev/null | head -n 1)" ]; then echo 'dirty: yes'; else echo 'dirty: no'; fi
"#,
        dest = dest,
    ))
}

/// Apply a previewed transfer to `dest`, receiving JSON on stdin (see
/// [`crate::remote::transfer_apply_script`]). Fresh checkouts are cloned or
/// initialized in a private temp directory and moved into place only after
/// the bundle, patch and selected files all succeed. Existing checkouts must
/// be clean on the same branch and expected HEAD; a failed patch or file copy
/// rolls the checkout back to its pre-transfer HEAD. Secrets never appear on
/// the command line: the payload travels on stdin.
pub fn transfer_apply_script(dest: &str) -> Result<String> {
    if !is_clone_destination(dest) {
        bail!("`{dest}` is not a folder under ~ or an absolute path");
    }
    let dest = match dest.strip_prefix("~/") {
        Some(rest) => format!("\"$HOME\"/{}", shell_quote(rest.trim_end_matches('/'))),
        None => shell_quote(dest.trim_end_matches('/')),
    };
    Ok(format!(
        "set -eu\n{node}exec node -e {js} {dest}\n",
        node = node_on_path(),
        js = shell_quote(TRANSFER_APPLY_JS),
        dest = dest,
    ))
}

const TRANSFER_APPLY_JS: &str = r#"
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawnSync } = require("child_process");
const dest = process.argv[1];
const payload = JSON.parse(fs.readFileSync(0, "utf8") || "{}");
const tempDir = path.join(os.homedir(), ".orbit-pi", "transfers", String(process.pid) + "-" + Date.now());
const state = { fresh: false, existing: false, repo: dest, preHead: null, preUntracked: new Set(), patchPaths: [], written: [], moved: false, tempCheckout: null, finished: false };

function runGit(args, cwd) {
  const result = spawnSync("git", args, {
    cwd,
    encoding: "utf8",
    env: { ...process.env, GIT_TERMINAL_PROMPT: "0" },
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 16 * 1024 * 1024,
  });
  if (result.error) throw new Error(result.error.message);
  if (result.status !== 0) {
    const detail = String(result.stderr || result.stdout || "git failed").trim().split("\n").slice(-3).join(" | ");
    throw new Error(detail || "git failed");
  }
  return String(result.stdout || "").trim();
}
function gitOk(args, cwd) {
  try { runGit(args, cwd); return true; } catch { return false; }
}
// Untracked paths, listed the same way whatever the user's status config says.
function untrackedPaths(cwd) {
  const out = runGit(["status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignored=no"], cwd);
  const paths = new Set();
  for (const entry of out.split("\0")) {
    if (entry.startsWith("?? ")) paths.add(entry.slice(3));
  }
  return paths;
}
// Every path `patchFile` writes, from `git apply --numstat -z`: a record is
// `added\tdeleted\tpath`, or `added\tdeleted\t` followed by the old and new
// path as their own fields for a rename.
function patchPaths(patchFile, cwd) {
  const fields = runGit(["apply", "--numstat", "-z", patchFile], cwd).split("\0");
  const paths = [];
  for (let i = 0; i < fields.length; i++) {
    const match = /^[-0-9]+\t[-0-9]+\t([\s\S]*)$/.exec(fields[i]);
    if (!match) continue;
    if (match[1]) { paths.push(match[1]); continue; }
    if (fields[i + 1]) paths.push(fields[i + 1]);
    if (fields[i + 2]) paths.push(fields[i + 2]);
    i += 2;
  }
  return paths;
}
function cleanupFiles() {
  for (const rel of state.written) {
    try { fs.rmSync(path.join(state.repo, rel), { force: true }); } catch {}
  }
  state.written = [];
}
function rollback() {
  try {
    if (state.fresh) {
      if (state.moved) {
        try { fs.rmSync(dest, { recursive: true, force: true }); } catch {}
      }
      if (state.tempCheckout) {
        try { fs.rmSync(state.tempCheckout, { recursive: true, force: true }); } catch {}
      }
    } else if (state.existing && state.preHead) {
      cleanupFiles();
      try { runGit(["reset", "--hard", state.preHead], state.repo); } catch {}
      // `reset --hard` leaves the files the patch added. Remove only those:
      // paths the patch writes that are untracked now and were not before.
      if (state.patchPaths.length) {
        try {
          const untracked = untrackedPaths(state.repo);
          for (const rel of state.patchPaths) {
            if (!untracked.has(rel) || state.preUntracked.has(rel)) continue;
            try { fs.rmSync(path.join(state.repo, rel), { force: true }); } catch {}
          }
        } catch {}
      }
    }
  } catch {}
}
function finishFail(kind, detail) {
  if (!state.finished) {
    state.finished = true;
    rollback();
    let text = String(detail || "").replace(/[\r\n\t]+/g, " ").trim();
    if (text.length > 300) text = text.slice(-300);
    process.stdout.write("orbit-transfer: failed " + kind + (text ? "\t" + text : "") + "\n");
  }
}
for (const signal of ["SIGHUP", "SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    if (!state.finished) {
      state.finished = true;
      rollback();
    }
    process.exit(1);
  });
}
function decode(value) {
  if (!value) return Buffer.alloc(0);
  const bytes = Buffer.from(String(value), "base64");
  return bytes;
}
function inside(root, candidate) {
  const realRoot = fs.realpathSync(root);
  let probe = candidate;
  while (!fs.existsSync(probe)) probe = path.dirname(probe);
  const real = fs.realpathSync(probe);
  return real === realRoot || real.startsWith(realRoot + path.sep);
}
function writeSelected(root, file) {
  const rel = String((file && file.path) || "");
  if (!rel || path.isAbsolute(rel) || rel.includes("\0") || rel.split(/[\\/]/).includes("..")) {
    throw new Error("invalid file path " + rel);
  }
  const target = path.join(root, rel);
  if (fs.existsSync(target)) throw new Error("already exists: " + rel);
  const dir = path.dirname(target);
  fs.mkdirSync(dir, { recursive: true });
  if (!inside(root, dir)) throw new Error("folder escapes the checkout: " + rel);
  const bytes = decode(file.data);
  const fd = fs.openSync(target, "wx", file.secret ? 0o600 : 0o644);
  try {
    fs.writeFileSync(fd, bytes);
    fs.fsyncSync(fd);
  } catch (error) {
    try { fs.closeSync(fd); } catch {}
    try { fs.rmSync(target, { force: true }); } catch {}
    throw error;
  }
  fs.closeSync(fd);
  return rel;
}
try {
  if (!payload || typeof payload.branch !== "string" || !payload.branch) throw new Error("bad request");
  fs.mkdirSync(tempDir, { recursive: true, mode: 0o700 });
  fs.chmodSync(tempDir, 0o700);
  const files = Array.isArray(payload.files) ? payload.files : [];
  for (const file of files) {
    const rel = String((file && file.path) || "");
    if (!rel || path.isAbsolute(rel) || rel.includes("\0") || rel.split(/[\\/]/).includes("..")) {
      finishFail("invalid-path", rel); process.exit(0);
    }
    if (fs.existsSync(path.join(dest, rel))) {
      finishFail("exists", rel); process.exit(0);
    }
  }
  const hasRepo = fs.existsSync(path.join(dest, ".git"));
  if (hasRepo) {
    state.existing = true;
    // Explicit flags, so `status.showUntrackedFiles=no` or ignored submodules
    // in the host's Git config cannot hide changes.
    if (runGit(["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=none"], dest) !== "") { finishFail("dirty", "host checkout has changes"); process.exit(0); }
    state.preUntracked = untrackedPaths(dest);
    let branch = "";
    try { branch = runGit(["symbolic-ref", "--quiet", "--short", "HEAD"], dest); } catch {}
    if (branch !== payload.branch) { finishFail("divergent", "host is on " + (branch || "detached HEAD")); process.exit(0); }
    const head = runGit(["rev-parse", "HEAD"], dest);
    if (payload.expectedHead && head !== payload.expectedHead) { finishFail("divergent", "host HEAD changed"); process.exit(0); }
    state.preHead = head;
  } else {
    if (fs.existsSync(dest) && (!fs.statSync(dest).isDirectory() || fs.readdirSync(dest).length)) {
      finishFail("not-empty", "destination is not empty"); process.exit(0);
    }
    state.fresh = true;
    state.tempCheckout = path.join(tempDir, "checkout");
    if (payload.cloneUrl) {
      runGit(["clone", "--quiet", "--", String(payload.cloneUrl), state.tempCheckout], tempDir);
    } else {
      fs.mkdirSync(state.tempCheckout, { recursive: true });
      runGit(["init", "--quiet"], state.tempCheckout);
    }
  }
  const repo = state.fresh ? state.tempCheckout : dest;
  let bundleFile = null;
  if (payload.bundle) {
    bundleFile = path.join(tempDir, "transfer.bundle");
    fs.writeFileSync(bundleFile, decode(payload.bundle), { mode: 0o600 });
    runGit(["bundle", "verify", bundleFile], repo);
  }
  if (state.fresh) {
    if (bundleFile) {
      runGit(["fetch", "--quiet", bundleFile, "refs/heads/" + payload.branch], repo);
      runGit(["checkout", "-B", payload.branch, "FETCH_HEAD"], repo);
    } else if (payload.cloneUrl) {
      if (!gitOk(["rev-parse", "--verify", "refs/heads/" + payload.branch], repo)) {
        if (gitOk(["rev-parse", "--verify", "refs/remotes/origin/" + payload.branch], repo)) {
          runGit(["checkout", "-b", payload.branch, "origin/" + payload.branch], repo);
        } else {
          finishFail("no-branch", payload.branch); process.exit(0);
        }
      } else {
        runGit(["checkout", payload.branch], repo);
      }
    } else {
      runGit(["symbolic-ref", "HEAD", "refs/heads/" + payload.branch], repo);
    }
  } else if (bundleFile) {
    runGit(["fetch", "--quiet", bundleFile, "refs/heads/" + payload.branch], repo);
    try {
      runGit(["merge", "--ff-only", "FETCH_HEAD"], repo);
    } catch (error) {
      finishFail("divergent", error.message); process.exit(0);
    }
  }
  if (payload.patch) {
    const patchFile = path.join(tempDir, "transfer.patch");
    fs.writeFileSync(patchFile, decode(payload.patch), { mode: 0o600 });
    try {
      runGit(["apply", "--check", patchFile], repo);
      state.patchPaths = patchPaths(patchFile, repo);
      runGit(["apply", patchFile], repo);
    } catch (error) {
      finishFail("conflict", error.message); process.exit(0);
    }
  }
  for (const file of files) {
    try { state.written.push(writeSelected(repo, file)); }
    catch (error) { finishFail("file", error.message); process.exit(0); }
  }
  if (state.fresh) {
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    if (fs.existsSync(dest)) fs.rmdirSync(dest);
    fs.renameSync(state.tempCheckout, dest);
    state.moved = true;
    state.tempCheckout = null;
    state.repo = dest;
  }
  state.finished = true;
  let head = "none";
  try { head = runGit(["rev-parse", "HEAD"], dest); } catch {}
  process.stdout.write("orbit-transfer: ok " + head + "\n");
} catch (error) {
  finishFail("failed", error && error.message ? error.message : String(error));
} finally {
  try { fs.rmSync(tempDir, { recursive: true, force: true }); } catch {}
}
"#;

/// The JavaScript [`copy_files_script`] runs with the host's Node: read a
/// JSON list of `{path, data}` (base64) from stdin and write each file under
/// the project, 0600, through a temp file and a rename. A path that is
/// absolute, has a `..` segment, or reaches outside the project through a
/// symlinked folder is refused; the rename replaces a symlink at the file's
/// own name instead of writing through it.
/// No single quotes: it travels inside a single-quoted shell word.
const COPY_FILES_JS: &str = r#"const fs = require("fs");
const path = require("path");
const root = fs.realpathSync(process.argv[1]);
const inside = (dir) => dir === root || dir.startsWith(root + path.sep);
let input = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => { input += chunk; });
process.stdin.on("end", () => {
  let files;
  try { files = JSON.parse(input); } catch (error) {
    console.log("orbit-copy: failed \tthe file list did not arrive intact");
    return;
  }
  for (const file of files) {
    const rel = String((file && file.path) || "");
    try {
      if (!rel || path.isAbsolute(rel) || rel.includes("\0") || rel.split(/[\\/]/).includes("..")) {
        throw new Error("not a path inside the project");
      }
      const dir = path.dirname(path.join(root, rel));
      let existing = dir;
      while (!fs.existsSync(existing)) existing = path.dirname(existing);
      if (!inside(fs.realpathSync(existing))) throw new Error("its folder leads outside the project");
      fs.mkdirSync(dir, { recursive: true });
      const parent = fs.realpathSync(dir);
      if (!inside(parent)) throw new Error("its folder leads outside the project");
      const name = path.basename(rel);
      const temp = path.join(parent, ".orbit-copy-" + process.pid + "-" + name);
      fs.writeFileSync(temp, Buffer.from(String(file.data || ""), "base64"), { mode: 0o600 });
      fs.renameSync(temp, path.join(parent, name));
      console.log("orbit-copy: wrote " + rel);
    } catch (error) {
      console.log("orbit-copy: failed " + rel + "\t" + ((error && error.message) || String(error)));
    }
  }
});
"#;

/// What [`copy_files_script`] prints first.
pub const COPY_STARTED: &str = "orbit-copy: started";

/// Write files sent on **stdin** (see [`COPY_FILES_JS`]) into the project at
/// `dest`, an absolute path on the host (what [`clone_script`] reported).
/// The contents never appear on a command line. Prints `orbit-copy: wrote
/// <path>` or `orbit-copy: failed <path>\t<reason>` per file.
pub fn copy_files_script(dest: &str) -> Result<String> {
    if !dest.starts_with('/') || dest.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
        bail!("`{dest}` is not an absolute path");
    }
    Ok(format!(
        "set -eu\nprintf '%s\\n' '{COPY_STARTED}'\n{node}exec node -e {js} {dest}\n",
        node = node_on_path(),
        js = shell_quote(COPY_FILES_JS),
        dest = shell_quote(dest),
    ))
}

/// The JavaScript [`list_sessions_script`] runs with the host's Node: walk
/// pi's session store (newest files first, at most `limit`), and print one
/// JSON line per session with only what a sidebar row shows — the header's
/// id and cwd, pi's latest `session_info` name, the first user message's
/// text, and the newest user message's timestamp (the file's mtime when
/// none is stamped). Drafts with no user message are skipped, like the local
/// list does. Huge files are read head and tail only.
/// No single quotes: it travels inside a single-quoted shell word.
const LIST_SESSIONS_JS: &str = r#"const fs = require("fs");
const path = require("path");
const root = process.argv[1];
const limit = Number(process.argv[2]) || 300;
const HUGE = 16 * 1024 * 1024;
const files = [];
let groups = [];
try { groups = fs.readdirSync(root, { withFileTypes: true }); }
catch (error) { if (error.code !== "ENOENT") throw error; }
for (const group of groups) {
  if (!group.isDirectory()) continue;
  const dir = path.join(root, group.name);
  let names = [];
  try { names = fs.readdirSync(dir); }
  catch (error) { if (error.code !== "ENOENT") throw error; }
  for (const name of names) {
    if (!name.endsWith(".jsonl")) continue;
    const file = path.join(dir, name);
    try {
      const stat = fs.statSync(file);
      if (stat.isFile()) files.push({ file, mtime: stat.mtimeMs, size: stat.size });
    } catch (error) {}
  }
}
files.sort((a, b) => b.mtime - a.mtime);
const read = (entry) => {
  if (entry.size <= HUGE) return fs.readFileSync(entry.file, "utf8");
  const fd = fs.openSync(entry.file, "r");
  try {
    const head = Buffer.alloc(2 * 1024 * 1024);
    const tail = Buffer.alloc(4 * 1024 * 1024);
    fs.readSync(fd, head, 0, head.length, 0);
    fs.readSync(fd, tail, 0, tail.length, entry.size - tail.length);
    return head.toString("utf8") + "\n" + tail.toString("utf8");
  } finally { fs.closeSync(fd); }
};
const text = (message) => {
  const content = message.content;
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    const block = content.find((b) => b && b.type === "text" && typeof b.text === "string");
    return block ? block.text : "";
  }
  return "";
};
for (const entry of files.slice(0, limit)) {
  try {
    const lines = read(entry).split("\n");
    const header = JSON.parse(lines[0]);
    if (!header || header.type !== "session" || typeof header.id !== "string" || typeof header.cwd !== "string") continue;
    let first = null;
    let name = null;
    let time = null;
    for (let i = 1; i < lines.length; i += 1) {
      const line = lines[i];
      const info = line.includes("session_info");
      if (!info && !(line.includes("message") && line.includes("user"))) continue;
      let value;
      try { value = JSON.parse(line); } catch (error) { continue; }
      if (value.type === "session_info") {
        name = typeof value.name === "string" && value.name.trim() ? value.name.trim() : null;
      } else if (value.type === "message" && value.message && value.message.role === "user") {
        if (first === null) first = text(value.message);
        const stamp = value.timestamp !== undefined ? value.timestamp : value.message.timestamp;
        if (stamp !== undefined) time = stamp;
      }
    }
    if (!first || !first.trim()) continue;
    console.log(JSON.stringify({
      path: entry.file, id: header.id, cwd: header.cwd, name,
      first: first.slice(0, 16000), time: time === null ? Math.round(entry.mtime) : time,
    }));
  } catch (error) {}
}
"#;

/// What [`list_sessions_script`] prints first; one JSON object per line
/// follows (see [`LIST_SESSIONS_JS`]).
pub const LIST_SESSIONS_STARTED: &str = "orbit-sessions: started";

/// List the newest `limit` sessions in the host's pi store
/// (`$PI_CODING_AGENT_DIR/sessions`, default `~/.pi/agent/sessions`).
/// Read-only. Runs with the Node that runs the host's pi.
pub fn list_sessions_script(limit: usize) -> String {
    format!(
        "set -eu\nprintf '%s\\n' '{LIST_SESSIONS_STARTED}'\n{node}exec node -e {js} \"${{PI_CODING_AGENT_DIR:-$HOME/.pi/agent}}/sessions\" {limit}\n",
        node = node_on_path(),
        js = shell_quote(LIST_SESSIONS_JS),
        limit = limit.max(1),
    )
}

/// Delete one session file from the host's pi store. Only an absolute
/// `.jsonl` path under the store's `sessions/` directory is accepted, so a
/// stale or hostile list row can never reach an unrelated file.
pub fn delete_session_script(path: &str) -> Result<String> {
    let plain = !path.is_empty()
        && path.len() <= 4096
        && path.starts_with('/')
        && path.ends_with(".jsonl")
        && !path.chars().any(|c| c.is_control())
        && !path.split('/').any(|part| part == "..");
    if !plain {
        bail!("invalid remote session path");
    }
    let quoted = shell_quote(path);
    Ok(format!(
        "set -eu\nroot=\"${{PI_CODING_AGENT_DIR:-$HOME/.pi/agent}}/sessions\"\ncase {quoted} in \"$root\"/*) ;; *) echo 'orbit: session path is outside the host store' >&2; exit 67 ;; esac\n[ -f {quoted} ] || {{ echo 'orbit: session file not found' >&2; exit 66; }}\nrm -f -- {quoted}\n"
    ))
}

/// Read the host-side state that the Permissions, Skills, Plugins and MCP
/// pages describe. Read-only: one JSON document with the raw access rules,
/// skill folders, package sources and MCP server names. Project files are read
/// from `project`, the host directory the session runs in.
pub fn machine_inventory_script(project: &str) -> Result<String> {
    if !project.starts_with('/') || project.chars().any(char::is_control) {
        bail!("invalid remote project directory");
    }
    Ok(format!(
        "set -eu\n{node}exec node -e {js} \"${{PI_CODING_AGENT_DIR:-$HOME/.pi/agent}}\" {project}\n",
        node = node_on_path(),
        js = shell_quote(MACHINE_INVENTORY_JS),
        project = shell_quote(project),
    ))
}

const MACHINE_INVENTORY_JS: &str = r#"
const fs = require('fs');
const path = require('path');
const [root, project] = process.argv.slice(1);
const read = file => {
  try { return JSON.parse(fs.readFileSync(file, 'utf8')); } catch { return null; }
};
const rulesFile = path.join(process.env.HOME, '.orbit-pi', 'access-rules.json');
let rules = null, rulesInvalid = false, rulesRevision = 'absent';
try {
  const raw = fs.readFileSync(rulesFile);
  rulesRevision = require('crypto').createHash('sha256').update(raw).digest('hex');
  try { rules = JSON.parse(raw.toString('utf8')); } catch { rulesInvalid = true; }
} catch {}
const scopes = raw => raw === 'any' || raw === 'session' || (typeof raw === 'string' && raw.startsWith('agent:') && raw.length > 6);
if (rules !== null) {
  rulesInvalid = !rules || rules.version !== 1 || !Array.isArray(rules.rules) || rules.rules.length > 200
    || !rules.rules.every(rule => rule && scopes(rule.scope)
      && ['read','edit','exec','net','mcp','delegate','other','any'].includes(rule.target)
      && ['allow','ask','deny'].includes(rule.action)
      && typeof rule.pattern === 'string' && [...rule.pattern].length <= 200);
}
const out = { rules, rulesInvalid, rulesRevision, skills: [], packages: [], mcp: [], warnings: [] };
const skillRoots = [
  ['user', path.join(root, 'skills')],
  ['project', path.join(project, '.pi', 'skills')],
  ['project', path.join(project, '.agents', 'skills')],
];
const seen = new Set();
for (const [scope, dir] of skillRoots) {
  let names = [];
  try { names = fs.readdirSync(dir, { withFileTypes: true }); } catch { continue; }
  for (const entry of names) {
    if (!entry.isDirectory()) continue;
    const file = path.join(dir, entry.name);
    try { if (!fs.statSync(path.join(file, 'SKILL.md')).isFile()) continue; } catch { continue; }
    if (seen.has(file)) continue;
    seen.add(file);
    out.skills.push({ name: entry.name, path: file, scope });
  }
}
for (const [scope, file] of [
  ['user', path.join(root, 'settings.json')],
  ['project', path.join(project, '.pi', 'settings.json')],
]) {
  const doc = read(file);
  if (!doc) continue;
  const entries = Array.isArray(doc.packages) ? doc.packages : [];
  for (const entry of entries) {
    const source = typeof entry === 'string' ? entry : entry && typeof entry.source === 'string' ? entry.source : null;
    if (!source) continue;
    out.packages.push({ source, scope, enabled: !(entry && typeof entry === 'object' && entry.autoload === false) });
  }
}
for (const [scope, file] of [
  ['user', path.join(root, 'mcp.json')],
  ['project', path.join(project, '.pi', 'mcp.json')],
]) {
  const doc = read(file);
  const servers = doc && doc.mcpServers && typeof doc.mcpServers === 'object' ? doc.mcpServers : {};
  for (const name of Object.keys(servers)) out.mcp.push({ name, scope });
}
process.stdout.write(JSON.stringify(out));
"#;

/// Replace the host's `~/.orbit-pi/access-rules.json` with the JSON supplied on
/// stdin, after Node validates its shape. Written through a 0600 temp file and
/// a rename, so a failed import cannot leave the guard a partial policy.
///
/// `expected_revision` is the `rulesRevision` the inventory reported when the
/// import was previewed (a SHA-256 of the file, or `absent`). When the file on
/// the host no longer matches it, nothing is written and the script prints
/// [`PERMISSIONS_CHANGED`], so a rule added elsewhere in the meantime is never
/// silently dropped. Success prints [`PERMISSIONS_WRITTEN`].
pub fn write_permissions_script(expected_revision: &str) -> Result<String> {
    let valid = expected_revision == "absent"
        || (expected_revision.len() == 64
            && expected_revision.bytes().all(|b| b.is_ascii_hexdigit()));
    if !valid {
        bail!("invalid permission revision");
    }
    Ok(format!(
        r#"set -eu
mkdir -p "$HOME/.orbit-pi"
path="$HOME/.orbit-pi/access-rules.json"
tmp="$path.$$"
trap 'rm -f "$tmp"' EXIT HUP INT TERM
cat > "$tmp"
chmod 600 "$tmp"
status=0
{node}node -e {js} "$tmp" "$path" {revision} || status=$?
if [ "$status" -eq 66 ]; then echo '{changed}'; exit 0; fi
[ "$status" -eq 0 ] || exit "$status"
mv -f "$tmp" "$path"
trap - EXIT HUP INT TERM
echo '{written}'
"#,
        changed = PERMISSIONS_CHANGED,
        node = node_on_path(),
        js = shell_quote(MACHINE_RULES_VALIDATE_JS),
        revision = shell_quote(expected_revision),
        written = PERMISSIONS_WRITTEN,
    ))
}

/// Printed by [`write_permissions_script`] after the rename.
pub const PERMISSIONS_WRITTEN: &str = "orbit-permissions: ok";
/// Printed by [`write_permissions_script`] when the host file changed since
/// the preview; the script then exits 0 without writing.
pub const PERMISSIONS_CHANGED: &str = "orbit-permissions: changed";

const MACHINE_RULES_VALIDATE_JS: &str = r#"
const fs = require('fs');
const [tmp, store, expected] = process.argv.slice(1);
let current = 'absent';
try {
  current = require('crypto').createHash('sha256').update(fs.readFileSync(store)).digest('hex');
} catch (error) {
  if (!error || error.code !== 'ENOENT') throw error;
}
if (current !== expected) process.exit(66);
const doc = JSON.parse(fs.readFileSync(tmp, 'utf8'));
const scopes = raw => raw === 'any' || raw === 'session' || (typeof raw === 'string' && raw.startsWith('agent:') && raw.length > 6);
if (!doc || doc.version !== 1 || !Array.isArray(doc.rules) || doc.rules.length > 200) process.exit(65);
const ok = doc.rules.every(rule => rule && typeof rule === 'object'
  && scopes(rule.scope)
  && ['read','edit','exec','net','mcp','delegate','other','any'].includes(rule.target)
  && ['allow','ask','deny'].includes(rule.action)
  && typeof rule.pattern === 'string' && [...rule.pattern].length <= 200);
if (!ok) process.exit(65);
"#;

/// Largest file one remote attachment may carry. The host script refuses a
/// larger advertised size; the app also checks before spawning ssh.
pub const REMOTE_ATTACHMENT_MAX_BYTES: u64 = 25 * 1024 * 1024;

fn validate_attachment_token(token: &str) -> Result<()> {
    if token.is_empty()
        || token.len() > 64
        || token == "."
        || token == ".."
        || !token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        bail!("invalid attachment session token");
    }
    Ok(())
}

fn validate_attachment_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.chars().count() > 200
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
    {
        bail!("invalid attachment name");
    }
    Ok(())
}

/// Receive one attachment on the host's private
/// `~/.orbit-pi/attachments/<token>/` directory through ssh stdin. The bytes
/// are read and bounded before any host file is created; the final name gets
/// a `-2`, `-3`, … suffix when needed and is created with `O_EXCL` at 0600.
pub fn upload_attachment_script(token: &str, name: &str, size: u64) -> Result<String> {
    validate_attachment_token(token)?;
    validate_attachment_name(name)?;
    if size == 0 || size > REMOTE_ATTACHMENT_MAX_BYTES {
        bail!("attachment size is outside the allowed range");
    }
    Ok(format!(
        "set -eu\n{node}exec node -e {js} \"${{HOME}}/.orbit-pi/attachments/{token}\" {name} {size}\n",
        node = node_on_path(),
        js = shell_quote(UPLOAD_ATTACHMENT_JS),
        name = shell_quote(name),
        size = size,
    ))
}

const UPLOAD_ATTACHMENT_JS: &str = r#"
const fs = require('fs');
const path = require('path');
const [dir, name, sizeArg] = process.argv.slice(1);
const size = Number(sizeArg);
if (!Number.isSafeInteger(size) || size <= 0 || size > 26214400) process.exit(65);
if (name !== path.basename(name) || name === '.' || name === '..' || /[\/\\\x00-\x1f]/.test(name)) process.exit(65);
const bytes = Buffer.alloc(size);
for (let offset = 0; offset < size;) {
  const count = fs.readSync(0, bytes, offset, size - offset, null);
  if (!count) throw new Error('orbit: truncated attachment upload');
  offset += count;
}
fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
fs.chmodSync(dir, 0o700);
const ext = path.extname(name);
const stem = name.slice(0, name.length - ext.length) || name;
for (let n = 1; n <= 1000; n++) {
  const candidate = n === 1 ? name : `${stem}-${n}${ext}`;
  const file = path.join(dir, candidate);
  let fd = null;
  try {
    fd = fs.openSync(file, 'wx', 0o600);
  } catch (error) {
    if (error.code === 'EEXIST') continue;
    throw error;
  }
  try {
    fs.writeFileSync(fd, bytes);
    fs.fsyncSync(fd);
    fs.closeSync(fd);
    fd = null;
  } catch (error) {
    if (fd !== null) { try { fs.closeSync(fd); } catch {} }
    try { fs.unlinkSync(file); } catch {}
    throw error;
  }
  process.stdout.write(JSON.stringify({ path: file, name: candidate, size }));
  process.exit(0);
}
throw new Error('orbit: too many attachment name collisions');
"#;

/// Remove one previously uploaded attachment by its validated name. Used only
/// when a completed upload was cancelled or its chip was removed before send.
pub fn delete_attachment_script(token: &str, name: &str) -> Result<String> {
    validate_attachment_token(token)?;
    validate_attachment_name(name)?;
    Ok(format!(
        "set -eu\ndir=\"$HOME/.orbit-pi/attachments/{token}\"\nrm -f -- \"$dir\"/{name}\n",
        name = shell_quote(name),
    ))
}

/// What [`git_status_script`] prints first; `key: value` lines follow.
pub const GIT_STATUS_STARTED: &str = "orbit-git: started";

/// Read-only Git facts about the host folder `target.dir`: whether `git` is
/// installed, whether the folder is in a work tree, and if so its top level,
/// branch, upstream, ahead/behind counts, number of changed paths, last
/// commit and `origin` URL. One `key: value` line each (see the parser in
/// `orbit-pi`'s `remote_hosts`). Writes nothing: every command is a read, and
/// `GIT_OPTIONAL_LOCKS=0` keeps `git status` from refreshing the index.
pub fn git_status_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    let dir = shell_quote(&target.dir);
    let mut script = String::from("set -u\n");
    script.push_str(&format!("printf '%s\\n' '{GIT_STATUS_STARTED}'\n"));
    script.push_str(&format!(
        "cd -- {dir} 2>/dev/null || {{ echo 'orbit: directory not found on host' >&2; exit 66; }}\n"
    ));
    script.push_str("export GIT_OPTIONAL_LOCKS=0\n");
    script.push_str("command -v git >/dev/null 2>&1 || { echo 'git: missing'; exit 0; }\n");
    script.push_str(
        "[ \"$(git rev-parse --is-inside-work-tree 2>/dev/null)\" = true ] || { echo 'repo: no'; exit 0; }\n",
    );
    script.push_str("echo 'repo: yes'\n");
    for (key, command) in [
        ("root", "git rev-parse --show-toplevel"),
        ("branch", "git branch --show-current"),
        ("head", "git log -1 --format='%h %s'"),
        ("head_sha", "git rev-parse HEAD"),
        (
            "upstream",
            "git rev-parse --abbrev-ref --symbolic-full-name '@{u}'",
        ),
        (
            "ahead_behind",
            "git rev-list --left-right --count 'HEAD...@{u}'",
        ),
        ("changed", "git status --porcelain | wc -l"),
        ("origin", "git remote get-url origin"),
    ] {
        script.push_str(&format!(
            "printf '%s: %s\\n' {key} \"$({command} 2>/dev/null | head -n 1)\"\n"
        ));
    }
    Ok(script)
}

/// What [`git_changes_script`] prints before its single JSON line.
pub const GIT_CHANGES_STARTED: &str = "orbit-git-changes: started";

/// Whether `path` is a repository-relative path the git scripts may pass to
/// git: not absolute, no `..` segment, no control characters, no leading `-`
/// (which git would read as an option).
pub fn is_repo_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.starts_with(['/', '-'])
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|part| part == ".." || part == ".")
}

fn quote_repo_paths(paths: &[String]) -> Result<Vec<String>> {
    if paths.is_empty() {
        bail!("no paths selected");
    }
    if paths.len() > 500 {
        bail!("too many paths selected");
    }
    paths
        .iter()
        .map(|path| {
            if !is_repo_path(path) {
                bail!("`{path}` is not a repository-relative path");
            }
            Ok(shell_quote(path))
        })
        .collect()
}

/// List every changed path with its index and worktree status letters, so the
/// Git page can offer per-path staging. Read-only (`--porcelain -z`).
pub fn git_changes_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        "set -eu\nprintf '%s\\n' '{GIT_CHANGES_STARTED}'\n{node}cd -- {dir}\nexec node -e {js}\n",
        node = node_on_path(),
        dir = shell_quote(&target.dir),
        js = shell_quote(GIT_CHANGES_JS),
    ))
}

const GIT_CHANGES_JS: &str = r#"
const { spawnSync } = require("child_process");
const run = (args) => spawnSync("git", args, {
  encoding: "utf8",
  env: { ...process.env, GIT_OPTIONAL_LOCKS: "0" },
  maxBuffer: 8 * 1024 * 1024,
});
const status = run(["status", "--porcelain=v1", "-z", "--untracked-files=all"]);
if (status.error || status.status !== 0) {
  console.log(JSON.stringify({ repo: false, changes: [] }));
  process.exit(0);
}
// `--numstat -z`: "adds<TAB>deletes<TAB>path" per entry; a rename adds two NUL
// fields (source then destination), and a binary file reports "-" counts.
const numstat = (args) => {
  const out = run(args);
  const map = new Map();
  if (out.error || out.status !== 0) return map;
  const fields = String(out.stdout || "").split("\0");
  for (let i = 0; i < fields.length; i++) {
    const entry = fields[i];
    if (!entry) continue;
    const parts = entry.split("\t");
    if (parts.length < 3) continue;
    const [adds, dels, head] = parts;
    let path = head;
    if (head === "") {
      const destination = fields[i + 2];
      i += 2;
      if (!destination) continue;
      path = destination;
    }
    const count = (value) => (value === "-" ? 0 : Number(value) || 0);
    map.set(path, [count(adds), count(dels)]);
  }
  return map;
};
const stagedStats = numstat(["diff", "--cached", "--numstat", "-z"]);
const unstagedStats = numstat(["diff", "--numstat", "-z"]);
const parts = String(status.stdout || "").split("\0");
const changes = [];
for (let i = 0; i < parts.length; i++) {
  const entry = parts[i];
  if (!entry || entry.length < 4) continue;
  const index = entry[0];
  const worktree = entry[1];
  let path = entry.slice(3);
  let orig = null;
  // With `-z` a rename or copy lists the destination in the entry itself and
  // the source in the following NUL field.
  if (index === "R" || index === "C" || worktree === "R" || worktree === "C") {
    orig = parts[i + 1] || null;
    i++;
  }
  const staged = stagedStats.get(path) || [0, 0];
  const unstaged = unstagedStats.get(path) || [0, 0];
  changes.push({
    path,
    orig,
    index,
    worktree,
    stagedAdditions: staged[0],
    stagedDeletions: staged[1],
    unstagedAdditions: unstaged[0],
    unstagedDeletions: unstaged[1],
  });
  if (changes.length >= 500) break;
}
console.log(JSON.stringify({ repo: true, changes }));
"#;

/// Result prefix for staging, commit and push scripts: `ok <detail>` or
/// `failed <kind>\t<detail>`.
pub const GIT_WRITE_PREFIX: &str = "orbit-git-write: ";

/// Stage or unstage exactly the selected paths. `staged = true` runs
/// `git add -A --`; unstage restores from the index, falling back to
/// `git rm --cached` in a repository with no commits yet.
pub fn git_stage_script(target: &RemoteTarget, paths: &[String], staged: bool) -> Result<String> {
    target.validate()?;
    let quoted = quote_repo_paths(paths)?.join(" ");
    let action = if staged {
        format!("git add -A -- {quoted}")
    } else {
        format!(
            "git restore --staged -- {quoted} 2>/dev/null || git rm -r --cached --quiet -- {quoted} >/dev/null 2>&1"
        )
    };
    Ok(format!(
        r#"set -u
cd -- {dir} 2>/dev/null || {{ echo '{GIT_WRITE_PREFIX}failed dir-missing'; exit 0; }}
say() {{ printf '%s%s\n' '{GIT_WRITE_PREFIX}' "$1"; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
out=$({action} 2>&1) || {{
  printf '%s\n' "$out" | tail -n 3 | while IFS= read -r line; do say "detail $line"; done
  say 'failed stage'
  exit 0
}}
say 'ok staged'
"#,
        dir = shell_quote(&target.dir),
    ))
}

/// Commit the staged index with `message` supplied on **stdin** (never argv),
/// refusing when the host branch or HEAD moved since the page was read.
pub fn git_commit_script(
    target: &RemoteTarget,
    branch: &str,
    expected_head: Option<&str>,
    include_unstaged: bool,
) -> Result<String> {
    target.validate()?;
    if !is_branch_name(branch) {
        bail!("`{branch}` is not a valid branch name");
    }
    // `None` is an unborn branch: the first commit. The fence then requires
    // that HEAD still resolves to nothing.
    let head_check = match expected_head {
        Some(head) => {
            if head.len() < 7 || !head.chars().all(|c| c.is_ascii_hexdigit()) {
                bail!("`{head}` is not a commit hash");
            }
            format!(
                "head=$(git rev-parse --verify -q HEAD 2>/dev/null)\ncase \"$head\" in {head}*) ;; *) say 'failed head-changed'; exit 0 ;; esac"
            )
        }
        None => "! git rev-parse --verify -q HEAD >/dev/null 2>&1 || { say 'failed head-changed'; exit 0; }".to_string(),
    };
    Ok(format!(
        r#"set -u
say() {{ printf '%s%s\n' '{GIT_WRITE_PREFIX}' "$1"; }}
cd -- {dir} 2>/dev/null || {{ say 'failed dir-missing'; exit 0; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
tmp=$(mktemp "${{TMPDIR:-/tmp}}/orbit-commit.XXXXXX") || {{ say 'failed temp'; exit 0; }}
trap 'rm -f "$tmp"' EXIT HUP INT TERM
cat > "$tmp"
branch=$(git branch --show-current 2>/dev/null)
[ "$branch" = {branch} ] || {{ say "failed branch-changed $branch"; exit 0; }}
{head_check}
if [ "{all}" = "" ]; then
  git diff --cached --quiet 2>/dev/null && {{ say 'failed nothing-staged'; exit 0; }}
else
  [ -n "$(git status --porcelain 2>/dev/null | head -n 1)" ] || {{ say 'failed nothing-staged'; exit 0; }}
fi
if out=$(git commit {all}-F "$tmp" 2>&1); then
  sha=$(git rev-parse HEAD 2>/dev/null)
  say "ok $sha"
  exit 0
fi
printf '%s\n' "$out" | tail -n 6 | while IFS= read -r line; do say "detail $line"; done
say 'failed commit'
"#,
        dir = shell_quote(&target.dir),
        branch = shell_quote(branch),
        head_check = head_check,
        all = if include_unstaged { "-a " } else { "" },
    ))
}

/// Stage every change on the host (`git add -A`).
pub fn git_stage_all_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        r#"set -u
say() {{ printf '%s%s
' '{GIT_WRITE_PREFIX}' "$1"; }}
cd -- {dir} 2>/dev/null || {{ say 'failed dir-missing'; exit 0; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
if out=$(git add -A 2>&1); then say 'ok staged'; exit 0; fi
printf '%s
' "$out" | tail -n 3 | while IFS= read -r line; do say "detail $line"; done
say 'failed stage'
"#,
        dir = shell_quote(&target.dir),
    ))
}

/// Unstage everything on the host, keeping the working tree.
pub fn git_unstage_all_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        r#"set -u
say() {{ printf '%s%s
' '{GIT_WRITE_PREFIX}' "$1"; }}
cd -- {dir} 2>/dev/null || {{ say 'failed dir-missing'; exit 0; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
if out=$(git reset --mixed -q HEAD 2>&1 || git rm -r --cached --quiet . 2>&1); then say 'ok unstaged'; exit 0; fi
printf '%s
' "$out" | tail -n 3 | while IFS= read -r line; do say "detail $line"; done
say 'failed unstage'
"#,
        dir = shell_quote(&target.dir),
    ))
}

/// Discard worktree changes for exactly `paths`, or every unstaged change when
/// `paths` is empty. A tracked path is restored from the index; an untracked
/// path has no committed version, so it is removed.
pub fn git_discard_script(target: &RemoteTarget, paths: &[String]) -> Result<String> {
    target.validate()?;
    // Matches the local panel: restore tracked files from the index, then
    // remove the untracked files the working tree added. Tracked paths are
    // collected in the positional parameters and every expansion is quoted,
    // so a name with spaces or glob characters stays one path; literal
    // pathspecs keep `*` or `:` in a name from matching other files.
    let action = match paths.is_empty() {
        true => "git restore --worktree -- . 2>/dev/null || true\ngit clean -fdq".to_string(),
        false => {
            let quoted = quote_repo_paths(paths)?.join(" ");
            format!(
                "set --\nfor p in {quoted}; do\n  if git --literal-pathspecs ls-files --error-unmatch -- \"$p\" >/dev/null 2>&1; then set -- \"$@\" \"$p\"; fi\ndone\n[ \"$#\" -eq 0 ] || git --literal-pathspecs restore --worktree -- \"$@\" || exit 1\nfor p in {quoted}; do\n  git --literal-pathspecs ls-files --error-unmatch -- \"$p\" >/dev/null 2>&1 || rm -f -- \"$p\"\ndone"
            )
        }
    };
    Ok(format!(
        r#"set -u
say() {{ printf '%s%s\n' '{GIT_WRITE_PREFIX}' "$1"; }}
cd -- {dir} 2>/dev/null || {{ say 'failed dir-missing'; exit 0; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
if out=$({{
{action}
}} 2>&1); then say 'ok discarded'; exit 0; fi
printf '%s\n' "$out" | tail -n 3 | while IFS= read -r line; do say "detail $line"; done
say 'failed discard'
"#,
        dir = shell_quote(&target.dir),
    ))
}

/// Push the host's current HEAD to `branch` on `remote`, refusing a moved
/// branch or HEAD. Never forces; `GIT_TERMINAL_PROMPT=0` keeps a missing
/// host credential from hanging the SSH channel.
pub fn git_push_script(
    target: &RemoteTarget,
    branch: &str,
    remote: &str,
    expected_head: &str,
    set_upstream: bool,
) -> Result<String> {
    target.validate()?;
    if !is_branch_name(branch) {
        bail!("`{branch}` is not a valid branch name");
    }
    if remote.is_empty()
        || remote.starts_with('-')
        || remote.len() > 64
        || !remote
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        bail!("`{remote}` is not a remote name");
    }
    if expected_head.len() < 7 || !expected_head.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("`{expected_head}` is not a commit hash");
    }
    let upstream = if set_upstream { "--set-upstream " } else { "" };
    Ok(format!(
        r#"set -u
say() {{ printf '%s%s\n' '{GIT_WRITE_PREFIX}' "$1"; }}
cd -- {dir} 2>/dev/null || {{ say 'failed dir-missing'; exit 0; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
branch=$(git branch --show-current 2>/dev/null)
[ "$branch" = {branch} ] || {{ say "failed branch-changed $branch"; exit 0; }}
head=$(git rev-parse HEAD 2>/dev/null)
case "$head" in {expected_head}*) ;; *) say 'failed head-changed'; exit 0 ;; esac
remote_name={remote}
git remote get-url "$remote_name" >/dev/null 2>&1 || {{ say 'failed remote-missing'; exit 0; }}
export GIT_TERMINAL_PROMPT=0
if out=$(git push {upstream}"$remote_name" "HEAD:refs/heads/$branch" 2>&1); then
  say "ok $remote_name/$branch"
  exit 0
fi
printf '%s\n' "$out" | tail -n 6 | while IFS= read -r line; do say "detail $line"; done
case "$out" in
  *"pre-receive hook declined"*|*"hook declined"*) say 'failed hook' ;;
  *rejected*|*"non-fast-forward"*|*"fetch first"*|*"Updates were rejected"*) say 'failed rejected' ;;
  *"Authentication failed"*|*"could not read Username"*|*"Permission denied"*|*"terminal prompts disabled"*) say 'failed auth' ;;
  *) say 'failed push' ;;
esac
"#,
        dir = shell_quote(&target.dir),
        branch = shell_quote(branch),
        remote = shell_quote(remote),
        expected_head = expected_head,
    ))
}

/// What [`git_stash_list_script`] prints before the stash lines.
pub const GIT_STASH_STARTED: &str = "orbit-git-stash: started";

fn validate_stash_index(index: usize) -> Result<()> {
    if index >= 1000 {
        bail!("invalid stash index");
    }
    Ok(())
}

/// The host checkout's stash stack, one `stash@{n}\x1f<message>` line each.
pub fn git_stash_list_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        "set -u\nprintf '%s\\n' '{GIT_STASH_STARTED}'\ncd -- {dir} 2>/dev/null || exit 0\ncommand -v git >/dev/null 2>&1 || exit 0\n[ \"$(git rev-parse --is-inside-work-tree 2>/dev/null)\" = true ] || exit 0\nexport GIT_OPTIONAL_LOCKS=0\ngit stash list --format='%gd%x1f%gs%x1f%cr%x1f%H' 2>/dev/null\n",
        dir = shell_quote(&target.dir),
    ))
}

/// Push every change (untracked files included) onto the host stash stack.
pub fn git_stash_push_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        r#"set -u
say() {{ printf '%s%s\n' '{GIT_WRITE_PREFIX}' "$1"; }}
cd -- {dir} 2>/dev/null || {{ say 'failed dir-missing'; exit 0; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
if out=$(git stash push --include-untracked 2>&1); then say 'ok stashed'; exit 0; fi
printf '%s\n' "$out" | tail -n 4 | while IFS= read -r line; do say "detail $line"; done
say 'failed stash'
"#,
        dir = shell_quote(&target.dir),
    ))
}

/// Pop, apply or drop one host stash entry by index.
pub fn git_stash_script(
    target: &RemoteTarget,
    action: &str,
    index: usize,
) -> Result<String> {
    target.validate()?;
    if !matches!(action, "pop" | "apply" | "drop") {
        bail!("`{action}` is not a stash action");
    }
    validate_stash_index(index)?;
    let rev = shell_quote(&format!("stash@{{{index}}}"));
    Ok(format!(
        r#"set -u
say() {{ printf '%s%s\n' '{GIT_WRITE_PREFIX}' "$1"; }}
cd -- {dir} 2>/dev/null || {{ say 'failed dir-missing'; exit 0; }}
command -v git >/dev/null 2>&1 || {{ say 'failed git-missing'; exit 0; }}
if out=$(git stash {action} {rev} 2>&1); then say 'ok {action}'; exit 0; fi
printf '%s\n' "$out" | tail -n 4 | while IFS= read -r line; do say "detail $line"; done
say 'failed stash'
"#,
        dir = shell_quote(&target.dir),
        action = action,
        rev = rev,
    ))
}

/// What [`git_history_script`] prints before the commit lines.
pub const GIT_LOG_STARTED: &str = "orbit-git-log: started";

fn validate_log_text(value: &str, what: &str) -> Result<()> {
    if value.len() > 200 || value.chars().any(char::is_control) || value.starts_with('-') {
        bail!("`{value}` is not a valid {what}");
    }
    Ok(())
}

/// The host checkout's History list, with the same `git log` format and
/// filters as the local panel. Read-only.
#[allow(clippy::too_many_arguments)]
pub fn git_history_script(
    target: &RemoteTarget,
    all_branches: bool,
    author: Option<&str>,
    path: Option<&str>,
    follow: bool,
    grep: Option<&str>,
    limit: usize,
    skip: usize,
) -> Result<String> {
    target.validate()?;
    let mut args = String::from(
        "-c core.quotePath=false log --date-order",
    );
    if all_branches {
        args.push_str(" --all");
    }
    if let Some(author) = author.filter(|value| !value.trim().is_empty()) {
        validate_log_text(author, "author filter")?;
        args.push_str(&format!(" --author={}", shell_quote(author)));
    }
    if let Some(grep) = grep.filter(|value| !value.trim().is_empty()) {
        validate_log_text(grep, "message filter")?;
        args.push_str(&format!(" -i --grep={}", shell_quote(grep)));
    }
    args.push_str(&format!(" --max-count={limit} --skip={skip}"));
    args.push_str(" --format='%H%x1f%h%x1f%an%x1f%ae%x1f%ar%x1f%s%x1f%D%x1f%at'");
    if let Some(path) = path.filter(|value| !value.trim().is_empty()) {
        if !is_repo_path(path) {
            bail!("`{path}` is not a repository-relative path");
        }
        if follow {
            args.push_str(" --follow");
        }
        args.push_str(&format!(" -- {}", shell_quote(path)));
    }
    Ok(format!(
        "set -u\nprintf '%s\\n' '{GIT_LOG_STARTED}'\ncd -- {dir} 2>/dev/null || exit 0\ncommand -v git >/dev/null 2>&1 || exit 0\n[ \"$(git rev-parse --is-inside-work-tree 2>/dev/null)\" = true ] || exit 0\nexport GIT_OPTIONAL_LOCKS=0\ngit {args} 2>/dev/null\n",
        dir = shell_quote(&target.dir),
    ))
}

/// What [`git_graph_script`] prints before the commit lines.
pub const GIT_GRAPH_STARTED: &str = "orbit-git-graph: started";

/// All local branches' commits with parents and refs, for the Graph tab.
pub fn git_graph_script(target: &RemoteTarget, limit: usize, all_refs: bool) -> Result<String> {
    target.validate()?;
    let refs = if all_refs { " --remotes --tags" } else { "" };
    Ok(format!(
        "set -u\nprintf '%s\\n' '{GIT_GRAPH_STARTED}'\ncd -- {dir} 2>/dev/null || exit 0\ncommand -v git >/dev/null 2>&1 || exit 0\n[ \"$(git rev-parse --is-inside-work-tree 2>/dev/null)\" = true ] || exit 0\nexport GIT_OPTIONAL_LOCKS=0\ngit -c core.quotePath=false log --branches HEAD{refs} --date-order --max-count={limit} --format='%H%x1f%h%x1f%an%x1f%ae%x1f%ar%x1f%s%x1f%P%x1f%D' 2>/dev/null\n",
        dir = shell_quote(&target.dir),
        refs = refs,
    ))
}

/// Section markers for [`git_commit_detail_script`].
pub const GIT_DETAIL_STARTED: &str = "orbit-git-detail: started";
pub const GIT_DETAIL_META: &str = "orbit-git-detail: meta";
pub const GIT_DETAIL_FILES: &str = "orbit-git-detail: files";
pub const GIT_DETAIL_NUMSTAT: &str = "orbit-git-detail: numstat";
pub const GIT_DETAIL_BODY: &str = "orbit-git-detail: body";

/// One commit's metadata, changed files, stats and body, in the same shapes
/// the local History detail panel reads.
pub fn git_commit_detail_script(target: &RemoteTarget, rev: &str) -> Result<String> {
    target.validate()?;
    if rev.is_empty()
        || rev.len() > 64
        || !rev.chars().all(|c| c.is_ascii_hexdigit())
    {
        bail!("`{rev}` is not a commit hash");
    }
    let dir = shell_quote(&target.dir);
    let rev = shell_quote(rev);
    Ok(format!(
        r#"set -u
printf '%s\n' '{GIT_DETAIL_STARTED}'
cd -- {dir} 2>/dev/null || exit 0
command -v git >/dev/null 2>&1 || exit 0
[ "$(git rev-parse --is-inside-work-tree 2>/dev/null)" = true ] || exit 0
export GIT_OPTIONAL_LOCKS=0
printf '%s\n' '{GIT_DETAIL_META}'
git -c core.quotePath=false show -s --format='%H%x1f%h%x1f%s%x1f%an%x1f%ae%x1f%aI%x1f%cn%x1f%cI%x1f%P%x1f%D' {rev} 2>/dev/null
printf '%s\n' '{GIT_DETAIL_FILES}'
git -c core.quotePath=false show --name-status --format= --no-renames {rev} 2>/dev/null
printf '%s\n' '{GIT_DETAIL_NUMSTAT}'
git -c core.quotePath=false show --numstat --format= --no-renames {rev} 2>/dev/null
printf '%s\n' '{GIT_DETAIL_BODY}'
git -c core.quotePath=false show -s --format='%b' {rev} 2>/dev/null
"#,
        dir = dir,
        rev = rev,
    ))
}

/// What [`list_files_script`] prints before its single JSON result line.
pub const FILES_STARTED: &str = "orbit-files: started";

/// List existing regular files relative to the session directory, including
/// dotfiles. The result is `{files, truncated}`; Git supplies the ignore rules
/// in a worktree, otherwise a bounded walk skips metadata and dependencies.
pub fn list_files_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        "set -eu\nprintf '%s\\n' '{FILES_STARTED}'\n{node}cd -- {dir}\nexec node -e {js}\n",
        node = node_on_path(),
        dir = shell_quote(&target.dir),
        js = shell_quote(LIST_FILES_JS),
    ))
}

const LIST_FILES_JS: &str = r#"
const fs = require('node:fs');
const { spawnSync } = require('node:child_process');
const maxBytes = 2 * 1024 * 1024, maxDepth = 24;
const files = new Set();
let entries = 50000, truncated = false;
let remaining = maxBytes - Buffer.byteLength(JSON.stringify({ files: [], truncated }));

function add(file) {
  if (files.has(file)) return true;
  remaining -= Buffer.byteLength(JSON.stringify(file)) + (files.size ? 1 : 0);
  if (remaining < 0) return false;
  files.add(file);
  return true;
}

// A cached path can have been deleted or replaced by a symlink, including
// any of its parent directories. Never stat through such a parent.
function fromGit(output) {
  let start = 0;
  while (start < output.length) {
    const end = output.indexOf(0, start);
    if (end < 0 || --entries < 0) return false;
    const raw = output.subarray(start, end);
    start = end + 1;
    const file = raw.toString();
    if (!Buffer.from(file).equals(raw) || file.includes('\\')) continue;
    const parts = file.split('/');
    if (parts.length > maxDepth) { truncated = true; continue; }
    if (parts.some(p => !p || p === '.' || p === '..')) continue;
    let path = '';
    for (const part of parts) {
      path = path ? path + '/' + part : part;
      const stat = fs.lstatSync(path, { throwIfNoEntry: false });
      if (path === file && stat?.isFile() && !add(file)) return false;
      if (!stat?.isDirectory()) break;
    }
  }
  return true;
}

const skip = new Set(['.git', '.hg', '.svn', '.jj', '.ds_store', 'thumbs.db',
  'node_modules', 'target', 'vendor', '.venv', '__pycache__']);
function walk(prefix, depth) {
  // Read incrementally: even a single directory may exceed the entire budget.
  const dir = fs.opendirSync(prefix || '.', { encoding: 'buffer' });
  try {
    for (let entry; (entry = dir.readSync());) {
      if (--entries < 0) return false;
      const name = entry.name.toString();
      if (!Buffer.from(name).equals(entry.name) || name.includes('\\') || skip.has(name.toLowerCase())) continue;
      const file = prefix + name;
      if (entry.isFile() && !add(file)) return false;
      if (entry.isDirectory()) {
        if (depth === maxDepth) truncated = true;
        else if (!walk(file + '/', depth + 1)) return false;
      }
    }
    return true;
  } finally { dir.closeSync(); }
}

const git = spawnSync('git', ['-c', 'core.fsmonitor=false', 'ls-files', '-z',
  '--cached', '--others', '--exclude-standard', '--', '.'], {
  env: { ...process.env, GIT_OPTIONAL_LOCKS: '0', LC_ALL: 'C' },
  maxBuffer: maxBytes, timeout: 15000, stdio: ['ignore', 'pipe', 'pipe']
});
if (git.error?.code === 'ENOENT' || (git.status === 128 && git.stderr.toString().startsWith('fatal: not a git repository'))) {
  if (!walk('', 1)) truncated = true;
} else {
  // On overflow keep only complete NUL records, never retry without ignores.
  if (git.error?.code === 'ENOBUFS') truncated = true;
  else if (git.error) throw git.error;
  else if (git.status !== 0) throw new Error(git.stderr.toString().slice(0, 512));
  if (!fromGit(git.stdout)) truncated = true;
}
console.log(JSON.stringify({ files: [...files].sort(), truncated }));
"#;

/// What [`read_file_script`] prints before its single JSON result line.
pub const FILE_STARTED: &str = "orbit-file: started";

/// Read a session-relative regular file as `{size, base64}`. Files larger
/// than 2 MiB return only their size and an empty base64 string.
pub fn read_file_script(target: &RemoteTarget, relative: &str) -> Result<String> {
    target.validate()?;
    if relative.len() > 4096
        || relative.contains(['\0', '\\'])
        || relative.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        bail!("expected a file path relative to the remote session");
    }
    Ok(format!(
        "set -eu\nprintf '%s\\n' '{FILE_STARTED}'\n{node}cd -- {dir}\nexec node -e {js} -- {file}\n",
        node = node_on_path(),
        dir = shell_quote(&target.dir),
        js = shell_quote(READ_FILE_JS),
        file = shell_quote(relative),
    ))
}

const READ_FILE_JS: &str = r#"
const fs = require('node:fs');
const { O_RDONLY, O_DIRECTORY, O_NOFOLLOW, O_NONBLOCK } = fs.constants;
const parts = process.argv[1].split('/');
const file = parts.pop();
// Pin each parent before advancing the cwd. A rename or symlink swap must
// not redirect the next component between checking it and opening it.
for (const part of parts) {
  const fd = fs.openSync(part, O_RDONLY | O_DIRECTORY | O_NOFOLLOW);
  try {
    const parent = fs.fstatSync(fd, { bigint: true });
    process.chdir(part);
    const cwd = fs.statSync('.', { bigint: true });
    if (cwd.dev !== parent.dev || cwd.ino !== parent.ino) throw new Error('Directory changed');
  } finally { fs.closeSync(fd); }
}
if (!fs.lstatSync(file).isFile()) throw new Error('Not a regular file');
const fd = fs.openSync(file, O_RDONLY | O_NOFOLLOW | O_NONBLOCK);
try {
  const stat = fs.fstatSync(fd);
  if (!stat.isFile()) throw new Error('Not a regular file');
  const size = stat.size;
  const data = Buffer.alloc(size <= 2 * 1024 * 1024 ? size : 0);
  for (let offset = 0; offset < data.length;) {
    const n = fs.readSync(fd, data, offset, data.length - offset, offset);
    if (!n) throw new Error('File changed while reading');
    offset += n;
  }
  console.log(JSON.stringify({ size, base64: data.toString('base64') }));
} finally { fs.closeSync(fd); }
"#;

/// What [`review_script`] prints before its single JSON result line.
pub const REVIEW_STARTED: &str = "orbit-review: started";

/// Collect root-relative staged and unstaged review sections without refreshing
/// the host index. Untracked files belong to the unstaged section.
pub fn review_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    Ok(format!(
        "set -eu\nprintf '%s\\n' '{REVIEW_STARTED}'\ncd -- {dir}\nexport GIT_OPTIONAL_LOCKS=0\n{node}exec node -e {js}\n",
        dir = shell_quote(&target.dir),
        node = node_on_path(),
        js = shell_quote(REVIEW_JS),
    ))
}

const REVIEW_JS: &str = r#"
const { spawnSync } = require('node:child_process');
const { lstatSync } = require('node:fs');
const limit = 2 * 1024 * 1024;
const section = () => ({ numstat: '', patch: '' });
const result = { staged: section(), unstaged: section(), truncated: false };
let remaining = limit - Buffer.byteLength(JSON.stringify(result));

function git(args, noIndex = false) {
  const run = spawnSync('git', ['-c', 'core.quotePath=false', ...args], {
    maxBuffer: limit, stdio: ['ignore', 'pipe', 'inherit']
  });
  if (run.error?.code === 'ENOBUFS') result.truncated = true;
  else if (run.error) throw run.error;
  else if (run.status !== 0 && !(noIndex && run.status === 1)) {
    throw new Error(`git ${args[0]} failed (${run.signal || run.status})`);
  }
  return run.stdout.toString('utf8');
}

// Budget escaped bytes on the wire, keeping only complete lines.
function append(out, key, text) {
  while (text) {
    const bytes = Buffer.byteLength(JSON.stringify(text)) - 2;
    if (bytes <= remaining) {
      remaining -= bytes;
      out[key] += text;
      return;
    }
    result.truncated = true;
    const end = Math.floor(text.length * remaining / bytes);
    if (!end) return;
    text = text.slice(0, text.lastIndexOf('\n', end - 1) + 1);
  }
}

function diff(out, args, file) {
  const raw = git(['diff', ...args, '--no-ext-diff', '--no-textconv', '--no-color',
    '--src-prefix=a/', '--dst-prefix=b//', '--numstat', '-z', '-p', '--',
    ...(file ? ['/dev/null', file === '-' ? './-' : file] : [])], !!file);
  if (!raw) return;
  // -z -p separates numstat from the patch with an extra NUL. Renames
  // (also /dev/null comparisons) have an empty path then two NUL fields.
  const split = raw.indexOf('\0\0');
  if (split < 0) {
    if (result.truncated) return;
    throw new Error('Missing git diff section separator');
  }
  const fields = raw.slice(0, split).split('\0');
  let stats = '';
  for (let i = 0; i < fields.length; i++) {
    const row = fields[i];
    const start = row.indexOf('\t', row.indexOf('\t') + 1) + 1;
    let path = row.slice(start);
    if (!path) {
      i += 2;
      path = file || fields[i];
    }
    // The review parser takes a literal, single-line path in column three.
    stats += row.slice(0, start) + path.replaceAll('\n', '\\n').replace(/\r$/, '\\r') + '\n';
  }
  append(out, 'numstat', stats);
  let patch = raw.slice(split + 2);
  if (result.truncated) patch = patch.slice(0, patch.lastIndexOf('\n') + 1);
  // Double slash cannot occur inside a repo path. Restore the real separator
  // after escaping lookalikes for the review parser's rightmost ` b/` split.
  patch = patch.replace(/^diff --git .*$/gm, line => line
    .replace(/ b\/(?!\/)/g, ' \\b/').replace('b//', 'b/').replaceAll('/./-', '/-')
    .replace(/\\\\|\\n|\\r(?="$)/g, s => s === '\\\\' ? s : '\\' + s));
  append(out, 'patch', patch);
}

process.chdir(git(['rev-parse', '--show-toplevel']).replace(/\n$/, ''));
diff(result.staged, ['--cached', '--find-renames']);
diff(result.unstaged, ['--find-renames']);
if (!result.truncated) {
  const paths = git(['ls-files', '--others', '--exclude-standard', '-z']);
  let count = 0;
  for (const path of paths.split('\0').slice(0, -1)) {
    if (!path) continue;
    const stat = lstatSync(path);
    if (!stat.isFile()) continue;
    if (++count > 100) { result.truncated = true; break; }
    if (stat.size > limit) { result.truncated = true; continue; }
    diff(result.unstaged, ['--no-index'], path);
    if (!remaining || result.truncated) { result.truncated = true; break; }
  }
}
console.log(JSON.stringify(result));
"#;

/// What [`list_branches_script`] prints first.
pub const BRANCHES_STARTED: &str = "orbit-branches: started";

/// The host folder's local branches, newest commit first: one
/// `name<TAB>committer-date` line each, the same `for-each-ref` this Mac's
/// branch picker reads. Prints nothing more when git is missing or the folder
/// is not a repository. Read-only.
pub fn list_branches_script(target: &RemoteTarget) -> Result<String> {
    target.validate()?;
    let dir = shell_quote(&target.dir);
    Ok(format!(
        r#"set -u
printf '%s\n' '{BRANCHES_STARTED}'
cd -- {dir} 2>/dev/null || {{ echo 'orbit: directory not found on host' >&2; exit 66; }}
export GIT_OPTIONAL_LOCKS=0
command -v git >/dev/null 2>&1 || exit 0
git for-each-ref --sort=-committerdate refs/heads/ --format='%(refname:short)%09%(committerdate:iso-strict)' 2>/dev/null
exit 0
"#
    ))
}

/// What [`switch_branch_script`] prints first; it ends with
/// `orbit-branch: ok` or `orbit-branch: failed`, after git's last lines as
/// `orbit-branch: detail …`.
pub const SWITCH_BRANCH_STARTED: &str = "orbit-branch: started";

/// Whether `name` is a branch name the scripts may pass to git: git's own
/// ref rules (no whitespace or control characters, none of `~^:?*[\`, no
/// `..`, `@{`, `//`, leading `-` or `/`, trailing `/`, `.` or `.lock`, no
/// component starting with `.`). The host's git checks again.
pub fn is_branch_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "@"
        && !name.starts_with(['-', '/'])
        && !name.ends_with(['/', '.'])
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
        && !name.split('/').any(|part| part.starts_with('.'))
        && !name.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
}

/// Switch the host folder to branch `name`, or with `create` make it from
/// HEAD and switch to it (uncommitted changes come along, as `git switch`
/// carries them). `git switch` first; the fallback is `git checkout NAME --`,
/// whose `--` makes git read `NAME` as a branch only — never as a file to
/// restore over the user's changes. Git's errors stay on stdout and the
/// script exits 0 for them, like [`clone_script`], so the ssh runner never
/// reads them as the server's own login problems.
pub fn switch_branch_script(target: &RemoteTarget, name: &str, create: bool) -> Result<String> {
    target.validate()?;
    if !is_branch_name(name) {
        bail!("`{name}` is not a valid branch name");
    }
    let dir = shell_quote(&target.dir);
    let name = shell_quote(name);
    let (switch, checkout) = if create {
        (
            format!("git switch -c {name}"),
            format!("git checkout -b {name}"),
        )
    } else {
        (
            format!("git switch {name}"),
            format!("git checkout {name} --"),
        )
    };
    Ok(format!(
        r#"set -u
printf '%s\n' '{SWITCH_BRANCH_STARTED}'
cd -- {dir} 2>/dev/null || {{ echo 'orbit: directory not found on host' >&2; exit 66; }}
export GIT_TERMINAL_PROMPT=0
command -v git >/dev/null 2>&1 || {{ echo 'orbit-branch: detail git is not installed on this server'; echo 'orbit-branch: failed'; exit 0; }}
if out=$({switch} 2>&1 </dev/null); then echo 'orbit-branch: ok'; exit 0; fi
if out2=$({checkout} 2>&1 </dev/null); then echo 'orbit-branch: ok'; exit 0; fi
printf '%s\n%s\n' "$out" "$out2" | grep -v '^$' | tail -n 3 | while IFS= read -r line; do printf 'orbit-branch: detail %s\n' "$line"; done
echo 'orbit-branch: failed'
"#
    ))
}

fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
        && !name.starts_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(dir: &str) -> RemoteTarget {
        RemoteTarget {
            host: "vps".into(),
            port: None,
            dir: dir.into(),
        }
    }

    #[test]
    fn git_status_script_reads_only_in_the_host_folder() {
        let script = git_status_script(&target("/srv/it's")).expect("script");
        assert!(script.contains(GIT_STATUS_STARTED));
        assert!(script.contains("cd -- '/srv/it'\\''s'"), "{script}");
        assert!(script.contains("GIT_OPTIONAL_LOCKS=0"));
        for key in [
            "root",
            "branch",
            "head",
            "upstream",
            "ahead_behind",
            "changed",
            "origin",
        ] {
            assert!(script.contains(&format!("'%s: %s\\n' {key} ")), "{key}");
        }
        for write in [
            "git init",
            "git add",
            "git commit",
            "git fetch",
            "git checkout",
        ] {
            assert!(!script.contains(write), "read-only: {write}");
        }
        assert!(git_status_script(&target("relative")).is_err());
    }

    #[test]
    fn quotes_embedded_single_quotes() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("$(rm -rf x)"), "'$(rm -rf x)'");
    }

    #[test]
    fn validate_rejects_option_like_and_relative_targets() {
        assert!(target("/srv/app").validate().is_ok());
        assert!(RemoteTarget {
            host: "-oProxyCommand=x".into(),
            ..target("/a")
        }
        .validate()
        .is_err());
        assert!(RemoteTarget {
            host: "a b".into(),
            ..target("/a")
        }
        .validate()
        .is_err());
        assert!(RemoteTarget {
            host: "".into(),
            ..target("/a")
        }
        .validate()
        .is_err());
        assert!(target("srv/app").validate().is_err());
        assert!(target("/srv/a\nb").validate().is_err());
        assert!(RemoteTarget {
            port: Some(0),
            ..target("/a")
        }
        .validate()
        .is_err());
    }

    #[test]
    fn deleting_a_session_stays_inside_the_host_store_and_quotes_a_path() {
        let path = "/home/u/.pi/agent/sessions/-srv-app/a b's.jsonl";
        let script = delete_session_script(path).expect("a store path");
        assert!(script.contains("rm -f -- "));
        assert!(script.contains("case "));
        for invalid in [
            "a.jsonl",
            "/etc/passwd",
            "/home/u/sessions/../secrets.jsonl",
            "/home/u/sessions/a.jsonl\nrm -rf /",
            "/home/u/sessions/a.jsonl\0",
        ] {
            assert!(delete_session_script(invalid).is_err(), "{invalid:?}");
        }
    }


    #[test]
    fn a_forward_is_loopback_only_strict_and_dedicated() {
        let target = RemoteTarget {
            host: "vps".into(),
            port: Some(2222),
            dir: "/srv/app".into(),
        };
        for (password, batch) in [(false, "BatchMode=yes"), (true, "BatchMode=no")] {
            let args = forward_args(&target, 3000, 5173, password).unwrap();
            assert!(args.contains(&"-N".to_string()));
            assert!(args.contains(&"ExitOnForwardFailure=yes".to_string()));
            assert!(!args.contains(&"ClearAllForwardings=yes".to_string()));
            assert!(args.contains(&"-oStrictHostKeyChecking=yes".to_string()));
            assert!(args.contains(&"-oControlPath=none".to_string()));
            assert!(args.contains(&batch.to_string()));
            assert!(!args.contains(&"ControlMaster=auto".to_string()));
            let forward_ix = args.iter().position(|arg| arg == "-L").unwrap();
            assert_eq!(args[forward_ix + 1], "127.0.0.1:3000:127.0.0.1:5173");
            let dash = args.iter().position(|arg| arg == "--").unwrap();
            assert_eq!(args[dash + 1], "vps");
            assert!(args[dash..].iter().all(|arg| arg == "--" || arg == "vps"));
        }
        assert!(forward_args(&target, 0, 3000, false).is_err());
        assert!(forward_args(&target, 3000, 0, false).is_err());
    }

    #[test]
    fn native_askpass_answers_only_passwords_and_keeps_host_trust_separate() {
        let prompt = "deploy@vps's password: ";
        assert_eq!(
            askpass_reply(prompt, Some("s3cret")),
            AskpassReply::Answer("s3cret".into())
        );
        assert_eq!(
            askpass_reply(
                "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
                Some("s3cret")
            ),
            AskpassReply::RefuseHostKey,
            "host trust never receives the account password"
        );
        assert_eq!(
            askpass_reply(
                "Enter passphrase for key '/home/u/.ssh/id_ed25519': ",
                Some("s3cret")
            ),
            AskpassReply::DeclinePassphrase,
            "the account password is never offered as a key passphrase"
        );
        assert_eq!(askpass_reply(prompt, None), AskpassReply::MissingSecret);

        // The secret travels in the ssh child's environment, never its argv.
        let mut command = std::process::Command::new("ssh");
        apply_password(
            &mut command,
            SshPassword {
                askpass: std::path::Path::new("/tmp/askpass"),
                secret: "s3cret",
            },
        );
        let envs: std::collections::HashMap<_, _> = command.get_envs().collect();
        assert_eq!(
            envs.get(std::ffi::OsStr::new(ASKPASS_SECRET_ENV)),
            Some(&Some(std::ffi::OsStr::new("s3cret")))
        );
        assert_eq!(
            envs.get(std::ffi::OsStr::new(ASKPASS_HELPER_ENV)),
            Some(&Some(std::ffi::OsStr::new("1")))
        );
        assert_eq!(command.get_args().count(), 0);

        let mut out = Vec::new();
        let mut err = Vec::new();
        assert_eq!(
            emit_askpass_reply(&AskpassReply::Answer("s3cret".into()), &mut out, &mut err),
            0
        );
        assert_eq!(out, b"s3cret\n");
        assert!(err.is_empty(), "the secret never goes to stderr");

        out.clear();
        assert_eq!(
            emit_askpass_reply(&AskpassReply::RefuseHostKey, &mut out, &mut err),
            0
        );
        assert_eq!(out, b"no\n");

        out.clear();
        err.clear();
        assert_eq!(
            emit_askpass_reply(&AskpassReply::MissingSecret, &mut out, &mut err),
            1
        );
        assert!(out.is_empty());
        let message = String::from_utf8(err).unwrap();
        assert!(message.contains("without a password"));
    }

    #[cfg(unix)]
    #[test]
    fn attachment_upload_is_bounded_private_and_collision_safe() {
        let Some((home, path)) = script_sandbox("attachment-upload") else {
            return;
        };
        let run = |script: &str, bytes: &[u8]| {
            use std::io::Write;
            let mut child = std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .env("HOME", &home)
                .env("PATH", &path)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(bytes).unwrap();
            child.wait_with_output().unwrap()
        };
        let script = upload_attachment_script("session-a", "notes's.txt", 5).unwrap();
        let first = run(&script, b"hello");
        assert!(
            first.status.success(),
            "{}",
            String::from_utf8_lossy(&first.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
        let first_path = value["path"].as_str().unwrap();
        assert!(first_path.ends_with("/.orbit-pi/attachments/session-a/notes's.txt"));
        assert_eq!(std::fs::read(first_path).unwrap(), b"hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(first_path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(
                std::fs::metadata(home.join(".orbit-pi/attachments/session-a"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
        let second = run(&script, b"world");
        assert!(second.status.success());
        let value: serde_json::Value = serde_json::from_slice(&second.stdout).unwrap();
        assert_eq!(value["name"], "notes's-2.txt");
        assert_eq!(std::fs::read(first_path).unwrap(), b"hello", "the first file survives");

        let before = std::fs::read_dir(home.join(".orbit-pi/attachments/session-a"))
            .unwrap()
            .count();
        let truncated = run(&script, b"hi");
        assert!(!truncated.status.success(), "a short stdin is refused");
        assert_eq!(
            std::fs::read_dir(home.join(".orbit-pi/attachments/session-a"))
                .unwrap()
                .count(),
            before,
            "a truncated upload creates no host file"
        );
        for (token, name, size) in [
            ("../escape", "a.txt", 3),
            ("session-a", "../a.txt", 3),
            ("session-a", "a.txt", 0),
            ("session-a", "a.txt", REMOTE_ATTACHMENT_MAX_BYTES + 1),
        ] {
            assert!(upload_attachment_script(token, name, size).is_err());
        }
        let clean = run(
            &delete_attachment_script("session-a", "notes's.txt").unwrap(),
            b"",
        );
        assert!(clean.status.success());
        assert!(!std::path::Path::new(first_path).exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn host_git_writes_stage_selected_paths_commit_and_push_without_forcing() {
        let Some((home, path)) = script_sandbox("git-writes") else {
            return;
        };
        let repo = home.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", &home)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.name", "t"]);
        git(&repo, &["config", "user.email", "t@t"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("b.txt"), "one\n").unwrap();
        git(&repo, &["add", "."]);
        git(
            &repo,
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base"],
        );
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        std::fs::write(repo.join("b.txt"), "two\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();

        let target = RemoteTarget {
            host: "vps".into(),
            port: None,
            dir: repo.display().to_string(),
        };
        let run = |script: &str, input: Option<&str>| {
            use std::io::Write;
            let mut child = std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .current_dir(&repo)
                .env("HOME", &home)
                .env("PATH", &path)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            if let Some(input) = input {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(input.as_bytes())
                    .unwrap();
            }
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).into_owned()
        };

        // Partial selection: only a.txt is staged.
        let changes = run(&git_changes_script(&target).unwrap(), None);
        assert!(changes.contains("\"path\":\"a.txt\""));
        assert!(changes.contains("\"path\":\"new.txt\""));
        let staged = run(
            &git_stage_script(&target, &["a.txt".into()], true).unwrap(),
            None,
        );
        assert!(staged.contains("orbit-git-write: ok staged"), "{staged}");
        let porcelain = String::from_utf8(
            std::process::Command::new("git")
                .args(["diff", "--cached", "--name-only"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert_eq!(porcelain.trim(), "a.txt");

        // Unstage brings it back out of the index.
        let unstaged = run(
            &git_stage_script(&target, &["a.txt".into()], false).unwrap(),
            None,
        );
        assert!(unstaged.contains("ok staged"), "{unstaged}");
        let empty = String::from_utf8(
            std::process::Command::new("git")
                .args(["diff", "--cached", "--name-only"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert!(empty.trim().is_empty());

        // A failing pre-commit hook is reported with its own output.
        let hooks = repo.join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\necho 'hook says no' >&2\nexit 1\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        run(&git_stage_script(&target, &["a.txt".into()], true).unwrap(), None);
        let head = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let failed = run(
            &git_commit_script(&target, "main", Some(head.trim()), false).unwrap(),
            Some("try commit\n"),
        );
        assert!(failed.contains("failed commit"), "{failed}");
        assert!(failed.contains("hook says no"), "{failed}");
        std::fs::remove_file(&hook).unwrap();
        // A message on stdin commits; the script's ok carries the short hash.
        let committed = run(
            &git_commit_script(&target, "main", Some(head.trim()), false).unwrap(),
            Some("remote commit\n"),
        );
        assert!(committed.contains("orbit-git-write: ok "), "{committed}");
        // The ok carries the new full HEAD, the fence a following push needs.
        let committed_head = committed
            .lines()
            .find_map(|line| line.strip_prefix("orbit-git-write: ok "))
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(committed_head.len(), 40, "{committed}");
        let subject = String::from_utf8(
            std::process::Command::new("git")
                .args(["log", "-1", "--format=%s"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert_eq!(subject.trim(), "remote commit");

        // A moved host HEAD refuses before writing.
        let stale = run(
            &git_commit_script(&target, "main", Some(head.trim()), false).unwrap(),
            Some("again\n"),
        );
        assert!(stale.contains("failed head-changed"), "{stale}");
        // A first-commit fence refuses a branch that already has commits.
        let not_unborn = run(
            &git_commit_script(&target, "main", None, false).unwrap(),
            Some("again\n"),
        );
        assert!(not_unborn.contains("failed head-changed"), "{not_unborn}");

        // The first commit on an unborn branch, with no remote configured.
        let fresh = home.join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        git(&fresh, &["init", "-q", "-b", "main"]);
        git(&fresh, &["config", "user.name", "t"]);
        git(&fresh, &["config", "user.email", "t@t"]);
        std::fs::write(fresh.join("first.txt"), "first\n").unwrap();
        git(&fresh, &["add", "first.txt"]);
        let fresh_target = RemoteTarget {
            dir: fresh.display().to_string(),
            ..target.clone()
        };
        let first = run(
            &git_commit_script(&fresh_target, "main", None, false).unwrap(),
            Some("first commit\n"),
        );
        assert!(first.contains("orbit-git-write: ok "), "{first}");

        // Push to an empty bare remote, then a diverged remote refuses.
        let bare = home.join("origin.git");
        git(&home, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        git(
            &repo,
            &["remote", "add", "origin", bare.to_str().unwrap()],
        );
        let head = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert_eq!(head.trim(), committed_head);
        let pushed = run(
            &git_push_script(&target, "main", "origin", &committed_head, true).unwrap(),
            None,
        );
        assert!(pushed.contains("orbit-git-write: ok origin/main"), "{pushed}");

        // Another clone moves main, so the next push is rejected, not forced.
        let other = home.join("other");
        git(
            &home,
            &["clone", "-q", "-b", "main", bare.to_str().unwrap(), other.to_str().unwrap()],
        );
        std::fs::write(other.join("c.txt"), "c\n").unwrap();
        git(&other, &["add", "."]);
        git(
            &other,
            &["-c", "user.name=o", "-c", "user.email=o@o", "commit", "-qm", "other"],
        );
        git(&other, &["push", "-q", "origin", "main"]);
        std::fs::write(repo.join("a.txt"), "three\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(
            &repo,
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "local"],
        );
        let head = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let rejected = run(
            &git_push_script(&target, "main", "origin", head.trim(), false).unwrap(),
            None,
        );
        assert!(rejected.contains("failed rejected"), "{rejected}");

        // Commit with include_unstaged takes the worktree without staging.
        std::fs::write(repo.join("b.txt"), "unstaged edit\n").unwrap();
        std::fs::write(repo.join("newer.txt"), "new\n").unwrap();
        let head = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let committed = run(
            &git_commit_script(&target, "main", Some(head.trim()), true).unwrap(),
            Some("with everything\n"),
        );
        assert!(committed.contains("orbit-git-write: ok "), "{committed}");
        // The ok carries the new full HEAD, the fence a following push needs.
        let committed_head = committed
            .lines()
            .find_map(|line| line.strip_prefix("orbit-git-write: ok "))
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(committed_head.len(), 40, "{committed}");
        let status = String::from_utf8(
            std::process::Command::new("git")
                .args(["status", "--porcelain"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert!(
            status.lines().all(|line| line.starts_with("??")),
            "tracked edits were committed; untracked files stay: {status}"
        );

        // Stage all, unstage all, then discard one path and the rest.
        std::fs::remove_file(repo.join("new.txt")).ok();
        std::fs::remove_file(repo.join("newer.txt")).ok();
        std::fs::write(repo.join("a.txt"), "edit one\n").unwrap();
        std::fs::write(repo.join("b.txt"), "edit two\n").unwrap();
        std::fs::write(repo.join("brand-new.txt"), "untracked\n").unwrap();
        let staged = run(&git_stage_all_script(&target).unwrap(), None);
        assert!(staged.contains("ok staged"), "{staged}");
        let unstaged = run(&git_unstage_all_script(&target).unwrap(), None);
        assert!(unstaged.contains("ok unstaged"), "{unstaged}");
        let discarded = run(
            &git_discard_script(&target, &["a.txt".into()]).unwrap(),
            None,
        );
        assert!(discarded.contains("ok discarded"), "{discarded}");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "three\n");
        assert_eq!(
            std::fs::read_to_string(repo.join("b.txt")).unwrap(),
            "edit two\n",
            "an unselected path keeps its edit"
        );
        let discarded = run(&git_discard_script(&target, &[]).unwrap(), None);
        assert!(discarded.contains("ok discarded"), "{discarded}");
        assert_eq!(
            std::fs::read_to_string(repo.join("b.txt")).unwrap(),
            "unstaged edit\n",
            "discarding restores the last commit"
        );
        assert!(
            !repo.join("brand-new.txt").exists(),
            "an untracked path is removed, not restored"
        );

        // A selected name with a space or glob is one path, not several words.
        for name in ["foo", "bar.txt", "foo bar.txt", "*"] {
            std::fs::write(repo.join(name), "untracked\n").unwrap();
        }
        let discarded = run(
            &git_discard_script(&target, &["foo bar.txt".into(), "*".into()]).unwrap(),
            None,
        );
        assert!(discarded.contains("ok discarded"), "{discarded}");
        assert!(!repo.join("foo bar.txt").exists() && !repo.join("*").exists());
        assert!(
            repo.join("foo").exists() && repo.join("bar.txt").exists(),
            "unselected neighbours of a spaced name survive"
        );
        assert!(repo.join("a.txt").exists() && repo.join("b.txt").exists());
        std::fs::remove_file(repo.join("foo")).unwrap();
        std::fs::remove_file(repo.join("bar.txt")).unwrap();

        // A staged rename reports the destination as its path and the source
        // as `orig` (`-z` lists the destination first).
        git(&repo, &["mv", "a.txt", "moved.txt"]);
        let changes = run(&git_changes_script(&target).unwrap(), None);
        let changes: serde_json::Value = serde_json::from_str(
            changes
                .split_once(GIT_CHANGES_STARTED)
                .map_or(changes.as_str(), |(_, json)| json)
                .trim(),
        )
        .unwrap();
        let renamed = changes["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|change| change["index"] == "R")
            .unwrap_or_else(|| panic!("no rename row: {changes}"));
        assert_eq!(renamed["path"], "moved.txt", "{changes}");
        assert_eq!(renamed["orig"], "a.txt", "{changes}");
        git(&repo, &["mv", "moved.txt", "a.txt"]);

        // Stashes: push, list, apply, pop and drop on the host.
        std::fs::write(repo.join("a.txt"), "stash me\n").unwrap();
        std::fs::write(repo.join("untracked.txt"), "also me\n").unwrap();
        let pushed = run(&git_stash_push_script(&target).unwrap(), None);
        assert!(pushed.contains("orbit-git-write: ok stashed"), "{pushed}");
        let stashes = run(&git_stash_list_script(&target).unwrap(), None);
        assert!(stashes.contains(GIT_STASH_STARTED));
        assert!(stashes.contains("stash@{0}\u{1f}"), "{stashes}");
        let entry = stashes.lines().find(|line| line.starts_with("stash@")).unwrap();
        let hash = entry.rsplit('\u{1f}').next().unwrap();
        let rev = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "stash@{0}"])
            .output()
            .unwrap();
        assert_eq!(hash, String::from_utf8_lossy(&rev.stdout).trim(), "{stashes}");
        assert!(!repo.join("untracked.txt").exists(), "untracked files are stashed too");
        let applied = run(&git_stash_script(&target, "apply", 0).unwrap(), None);
        assert!(applied.contains("ok apply"), "{applied}");
        assert!(repo.join("untracked.txt").exists());
        let dropped = run(&git_stash_script(&target, "drop", 0).unwrap(), None);
        assert!(dropped.contains("ok drop"), "{dropped}");
        let stashes = run(&git_stash_list_script(&target).unwrap(), None);
        assert_eq!(stashes.lines().filter(|line| line.starts_with("stash@")).count(), 0);
        assert!(git_stash_script(&target, "pop", 0).is_ok());
        assert!(git_stash_script(&target, "explode", 0).is_err());
        assert!(git_stash_script(&target, "pop", 9999).is_err());

        // Path and remote validation refuses option-like values.
        assert!(git_stage_script(&target, &["-A".into()], true).is_err());
        assert!(git_stage_script(&target, &["../escape".into()], true).is_err());
        assert!(git_stage_script(&target, &[], true).is_err());
        assert!(git_push_script(&target, "main", "--force", head.trim(), false).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn host_history_graph_and_commit_detail_match_the_local_shapes() {
        let Some((home, path)) = script_sandbox("git-history") else {
            return;
        };
        let repo = home.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", &home)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@t"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "first commit\n\nbody line"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        git(&["commit", "-qam", "second commit"]);
        git(&["checkout", "-q", "-b", "feature"]);
        std::fs::write(repo.join("b.txt"), "b\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "feature work"]);
        git(&["checkout", "-q", "main"]);
        let hash = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-list", "--max-parents=0", "HEAD"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let hash = hash.trim();
        let target = RemoteTarget {
            host: "vps".into(),
            port: None,
            dir: repo.display().to_string(),
        };
        let run = |script: &str| {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .env("HOME", &home)
                .env("PATH", &path)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let history = run(
            &git_history_script(&target, false, None, None, false, None, 10, 0).unwrap(),
        );
        assert!(history.contains(GIT_LOG_STARTED));
        assert!(history.contains("first commit"));
        assert!(history.contains("second commit"));
        assert!(!history.contains("feature work"), "current branch only");
        let all = run(
            &git_history_script(&target, true, Some("t"), None, false, Some("feature"), 10, 0)
                .unwrap(),
        );
        assert!(all.contains("feature work"));
        assert!(!all.contains("second commit"));

        let graph = run(&git_graph_script(&target, 10, false).unwrap());
        assert!(graph.contains(GIT_GRAPH_STARTED));
        assert!(graph.contains("feature work"), "all local branches");
        let graph_all = run(&git_graph_script(&target, 10, true).unwrap());
        assert_eq!(graph.lines().count(), graph_all.lines().count());

        let detail = run(&git_commit_detail_script(&target, hash).unwrap());
        assert!(detail.contains(GIT_DETAIL_META));
        assert!(detail.contains("a.txt"));
        assert!(detail.contains("body line"));

        assert!(git_history_script(&target, true, Some("-evil"), None, false, None, 10, 0).is_err());
        assert!(git_history_script(&target, true, None, Some("../x"), false, None, 10, 0).is_err());
        assert!(git_commit_detail_script(&target, "../main").is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn ssh_args_end_options_before_host_and_quote_script() {
        let args = ssh_args(
            &RemoteTarget {
                port: Some(2222),
                ..target("/srv")
            },
            "echo 'hi'",
            false,
        );
        let dash = args.iter().position(|a| a == "--").expect("-- present");
        assert_eq!(args[dash + 1], "vps");
        assert_eq!(
            args[dash + 2],
            format!(
                "sh -c {} orbit 'echo '\\''hi'\\'''",
                shell_quote(LOGIN_DISPATCH)
            )
        );
        assert!(args.windows(2).any(|w| w == ["-p", "2222"]));
        assert!(args.contains(&"BatchMode=yes".to_string()));
        assert!(!args
            .iter()
            .any(|a| a.starts_with("NumberOfPasswordPrompts")));
        assert_eq!(args[0], "-T");

        let with_password = ssh_args(&target("/srv"), "true", true);
        assert!(with_password.contains(&"BatchMode=no".to_string()));
        assert!(with_password.contains(&"NumberOfPasswordPrompts=1".to_string()));
    }

    #[test]
    fn stderr_is_read_for_auth_and_host_key_refusals() {
        let denied = "user@vps: Permission denied (publickey,password).";
        assert!(is_auth_failure(denied));
        assert!(offers_password(denied));
        let keys_only = "user@vps: Permission denied (publickey).";
        assert!(is_auth_failure(keys_only));
        assert!(!offers_password(keys_only));
        assert!(!is_auth_failure(
            "ssh: connect to host vps port 22: Connection refused"
        ));
        assert!(is_auth_failure(
            "Received disconnect: Too many authentication failures"
        ));

        assert_eq!(
            host_key_problem("Host key verification failed."),
            Some(HostKeyProblem::Unknown)
        );
        assert_eq!(
            host_key_problem(
                "@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@\nHost key verification failed."
            ),
            Some(HostKeyProblem::Changed)
        );
        assert_eq!(host_key_problem("Connection timed out"), None);
    }

    #[test]
    fn launch_script_refuses_to_start_without_guard_and_pins_mode() {
        let script = launch_script(
            &target("/srv/app"),
            &RemoteLaunch {
                guard: &[RemoteFile {
                    name: "index.js",
                    contents: "export default 1;",
                }],
                ..RemoteLaunch::default()
            },
        )
        .expect("script");
        let guard_check = script.find("access guard missing").expect("guard check");
        let exec = script.find("exec env").expect("exec");
        assert!(guard_check < exec, "guard check must precede exec");
        assert!(script.contains("'{\"mode\":\"supervised\"}' > \"$HOME/.orbit-pi/access.json\""));
        assert!(script.contains("cd -- '/srv/app' || exit 66"));
        assert!(script.contains("--mode rpc --no-approve --extension"));
        assert!(script.contains("<<'ORBIT_GUARD_EOF'\nexport default 1;\nORBIT_GUARD_EOF"));
    }

    #[test]
    fn probe_script_is_read_only_and_reports_pi() {
        let script = probe_script(&target("/srv/it's")).expect("script");
        assert!(script.contains("cd -- '/srv/it'\\''s'"));
        assert!(script.contains("command -v pi"));
        let started = script.find(PROBE_STARTED).expect("start marker");
        assert!(
            started < script.find("cd --").expect("cd"),
            "the marker comes first"
        );
        assert!(script.contains("PI_SKIP_VERSION_CHECK=1 \"$PI\" --version </dev/null"));
        assert!(
            script.contains("$HOME/.pi/agent/bin/pi"),
            "looks where the installer puts pi"
        );
        assert!(script.contains(&format!("exit {PI_FAILED_EXIT}")));
        for write in ["mkdir", "cat >", "> \"$HOME", "exec "] {
            assert!(!script.contains(write), "probe must not write: {write}");
        }
        assert!(probe_script(&target("relative")).is_err());
    }

    #[test]
    fn signal_exits_are_named() {
        assert_eq!(signal_name(142), Some("SIGALRM"));
        assert_eq!(signal_name(143), Some("SIGTERM"));
        assert_eq!(signal_name(137), Some("SIGKILL"));
        assert_eq!(signal_name(127), None);
        assert_eq!(signal_name(255), None);
        assert_eq!(signal_name(0), None);
    }

    /// Run the probe script with a fake `pi` and check each outcome.
    #[cfg(unix)]
    #[test]
    fn the_probe_script_reports_each_step() {
        let root = std::env::temp_dir().join(format!("orbit-probe-{}", std::process::id()));
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let run = |pi_body: Option<&str>| {
            let pi = bin.join("pi");
            let _ = std::fs::remove_file(&pi);
            if let Some(body) = pi_body {
                std::fs::write(&pi, format!("#!/bin/sh\n{body}\n")).unwrap();
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&pi, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let script = probe_script(&target(root.to_str().unwrap())).unwrap();
            std::process::Command::new("sh")
                .arg("-c")
                .arg(&script)
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                // The fallback locations are under $HOME: keep them in the
                // sandbox, away from this machine's own pi.
                .env("HOME", &root)
                .output()
                .unwrap()
        };

        let ok = run(Some("echo 'pi 1.5.2'"));
        assert!(ok.status.success());
        let stdout = String::from_utf8_lossy(&ok.stdout);
        assert!(stdout.starts_with(PROBE_STARTED));
        assert_eq!(stdout.lines().last(), Some("pi 1.5.2"));

        // A pi killed by SIGALRM: reported with its status, not a bare exit.
        let alarm = run(Some("echo 'about to stop' >&2; kill -ALRM $$"));
        assert_eq!(alarm.status.code(), Some(PI_FAILED_EXIT));
        let stderr = String::from_utf8_lossy(&alarm.stderr);
        assert!(
            stderr.contains("failed with status 142")
                && stderr.contains(&format!("({}/pi)", bin.display())),
            "{stderr}"
        );

        // The fallbacks include system-wide places a sandboxed $HOME cannot
        // hide; only assert "missing" on a machine without a pi there.
        let system_pi = ["/usr/local/bin/pi", "/opt/homebrew/bin/pi"]
            .iter()
            .any(|path| std::path::Path::new(path).exists());
        if !system_pi {
            let missing = run(None);
            assert_eq!(missing.status.code(), Some(PI_MISSING_EXIT));
            assert!(String::from_utf8_lossy(&missing.stderr).contains(PI_MISSING_MESSAGE));
        }

        // Installed by pi's installer but not on the login PATH (Ubuntu's
        // ~/.bashrc stops early outside a terminal): still found.
        let managed = root.join(".pi/agent/bin");
        std::fs::create_dir_all(&managed).unwrap();
        std::fs::write(managed.join("pi"), "#!/bin/sh\necho 'pi 1.5.2'\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(managed.join("pi"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let found = run(None);
        assert!(
            found.status.success(),
            "{}",
            String::from_utf8_lossy(&found.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&found.stdout).lines().last(),
            Some("pi 1.5.2")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// The dispatcher hands the script to `sh` under the user's own login
    /// shell, and falls back to `sh -l` for any other shell.
    #[cfg(unix)]
    #[test]
    fn the_login_dispatch_runs_the_script_under_each_shell() {
        let home = std::env::temp_dir().join(format!("orbit-dispatch-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        for shell in ["/bin/sh", "/bin/bash", "/bin/zsh", "/usr/bin/fish"] {
            if !std::path::Path::new(shell).exists() {
                continue;
            }
            let output = std::process::Command::new("sh")
                .arg("-c")
                .arg(LOGIN_DISPATCH)
                .arg("orbit")
                .arg("printf 'ran:%s\\n' \"$0\"")
                .env("SHELL", shell)
                .env("HOME", &home)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.lines().any(|l| l.starts_with("ran:")),
                "{shell}: {stdout} {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_install_script_verifies_node_and_never_asks() {
        let script = install_script();
        // pi's official installer, from a file, with no stdin: its unattended route.
        assert!(script.contains("https://pi.dev/install.sh"));
        assert!(script.contains("sh \"$tmp/pi-install.sh\" </dev/null"));
        // Node is checked against the published list, and refused unverified.
        assert!(script.contains("SHASUMS256.txt"));
        assert!(script.contains("did not match its published checksum"));
        assert!(script.contains("sha256sum or shasum is required"));
        // The folder pi's launcher puts on PATH for itself.
        assert!(script.contains("pi-node"));
        for forbidden in ["sudo", "/dev/tty", ">> \"$HOME/.bashrc", ".profile"] {
            assert!(
                !script.contains(forbidden),
                "install must not use {forbidden}"
            );
        }
        assert!(
            script.contains("$HOME/.pi/agent/bin/pi"),
            "confirms with the session lookup"
        );
    }

    /// The generated script is valid POSIX sh.
    #[cfg(unix)]
    #[test]
    fn the_install_script_parses() {
        let output = std::process::Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(install_script())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn remote_shell_preserves_argv_and_refuses_invalid_targets() {
        let mut host = target("/srv/Orbit's project; echo wrong");
        host.port = Some(2222);
        let args = remote_shell_args(&host).unwrap();
        assert_eq!(args[0], "-t");
        let last = args.len() - 1;
        assert_eq!(&args[last - 4..last], ["-p", "2222", "--", "vps"]);
        assert_eq!(args[last], remote_command(
            "cd -- '/srv/Orbit'\\''s project; echo wrong' || exit 66\nexec \"${SHELL:-/bin/sh}\" -i"
        ));
        host.host = "-V".into();
        assert!(remote_shell_args(&host).is_err());
        assert!(remote_shell_args(&target("relative")).is_err());
    }

    #[test]
    fn the_login_runs_on_the_host_in_a_terminal() {
        let script = login_script(Some("anthropic")).expect("plain id");
        assert!(
            script.contains("$HOME/.pi/agent/bin/pi"),
            "finds pi like a session"
        );
        assert!(script.trim_end().ends_with("exec \"$PI\" /login anthropic"));
        assert!(login_script(Some("x; rm -rf ~")).is_err());
        assert!(login_script(Some("")).is_err());
        assert!(login_script(None)
            .unwrap()
            .trim_end()
            .ends_with("exec \"$PI\" /login"));
        let listing = list_models_script();
        assert!(listing.contains("--list-models </dev/null"));
        assert!(listing.find(LIST_MODELS_STARTED) < listing.find("command -v pi"));

        let command = interactive_ssh_command(
            &RemoteTarget {
                host: "ubuntu@vps".into(),
                port: Some(2222),
                dir: "/srv".into(),
            },
            &script,
        )
        .expect("command");
        assert!(
            command.starts_with("'ssh' '-t' '-oStrictHostKeyChecking=yes' ")
                && command.contains("'-p' '2222' '--' 'ubuntu@vps' "),
            "{command}"
        );
        assert!(
            !command.contains("BatchMode"),
            "a person is at the terminal"
        );
    }

    /// The local shell's view of the command parses back to the remote word
    /// ssh sends, and that word runs the login script under the dispatcher.
    #[cfg(unix)]
    #[test]
    fn the_terminal_command_round_trips_through_two_shells() {
        let script = "printf 'login-ran:%s\\n' \"$0\"";
        let command = interactive_ssh_command(
            &RemoteTarget {
                host: "vps".into(),
                port: None,
                dir: "/srv".into(),
            },
            script,
        )
        .unwrap();
        // Replace `ssh` with a stand-in that runs the remote word locally, the
        // way sshd hands it to the login shell.
        let local = format!("sh -c {}", command.split_once("'--' 'vps' ").unwrap().1);
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(&local)
            .env("SHELL", "/bin/sh")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("login-ran:"),
            "{stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn the_key_script_takes_the_key_on_stdin_only() {
        let script = set_api_key_script("openrouter").expect("plain id");
        assert!(script.contains("exec node -e "));
        assert!(script.contains("umask 077"));
        assert!(
            !SET_API_KEY_JS.contains('\''),
            "the JS travels in single quotes"
        );
        assert!(set_api_key_script("x; rm -rf ~").is_err());
        assert!(set_api_key_script("").is_err());
    }

    /// Run the key script against a sandboxed home with this machine's Node:
    /// it merges, keeps other sign-ins, writes 0600, and refuses a file it
    /// cannot parse.
    #[cfg(unix)]
    #[test]
    fn the_key_script_merges_into_auth_json() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return; // no Node on this machine: covered by the shape test above
        }
        let home = std::env::temp_dir().join(format!("orbit-key-{}", std::process::id()));
        let agent = home.join(".pi/agent");
        std::fs::create_dir_all(&agent).unwrap();
        let auth = agent.join("auth.json");
        std::fs::write(&auth, r#"{"anthropic":{"type":"oauth","refresh":"r"}}"#).unwrap();
        let run = |key: &str| {
            let mut child = std::process::Command::new("sh")
                .arg("-c")
                .arg(set_api_key_script("openrouter").unwrap())
                .env("HOME", &home)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(key.as_bytes())
                .unwrap();
            child.wait_with_output().unwrap()
        };
        let saved = run("sk-or-test\n");
        assert!(
            saved.status.success(),
            "{}",
            String::from_utf8_lossy(&saved.stderr)
        );
        let text = std::fs::read_to_string(&auth).unwrap();
        let root: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(root["openrouter"]["key"], "sk-or-test");
        assert_eq!(root["openrouter"]["type"], "api_key");
        assert_eq!(root["anthropic"]["type"], "oauth", "other sign-ins survive");
        let mode = std::fs::metadata(&auth).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        std::fs::write(&auth, "{not json").unwrap();
        let refused = run("sk-or-test\n");
        assert!(!refused.status.success());
        assert_eq!(
            std::fs::read_to_string(&auth).unwrap(),
            "{not json",
            "never overwritten"
        );
        assert!(!run("\n").status.success(), "an empty key is refused");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn launch_script_rejects_unsafe_guard_files() {
        let guard = |file: RemoteFile<'static>| {
            launch_script(
                &target("/a"),
                &RemoteLaunch {
                    guard: &[file],
                    ..RemoteLaunch::default()
                },
            )
        };
        assert!(guard(RemoteFile {
            name: "../x.js",
            contents: ""
        })
        .is_err());
        assert!(guard(RemoteFile {
            name: "x.js",
            contents: "a\nORBIT_GUARD_EOF\nb"
        })
        .is_err());
    }

    const ENTRY: [RemoteFile<'static>; 1] = [RemoteFile {
        name: "index.js",
        contents: "export default 1;",
    }];

    #[test]
    fn launch_script_grants_project_trust_only_when_explicit() {
        for (approve_project, selected, rejected) in [
            (false, "--no-approve", "--approve"),
            (true, "--approve", "--no-approve"),
        ] {
            let script = launch_script(
                &target("/srv/app"),
                &RemoteLaunch {
                    guard: &ENTRY,
                    approve_project,
                    ..RemoteLaunch::default()
                },
            )
            .expect("script");
            let exec = script.lines().last().expect("exec line");
            assert!(
                exec.contains(&format!("--mode rpc {selected} --extension")),
                "{exec}"
            );
            assert!(!exec.contains(rejected), "{exec}");
        }
    }

    /// A bridge opened beside its launch waits on the host, and gives up as
    /// soon as the launch marks failure rather than at the timeout.
    #[cfg(unix)]
    #[test]
    fn a_failed_supervisor_launch_ends_the_waiting_bridge() {
        let home = std::env::temp_dir().join(format!(
            "orbit-sv-start-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&home).unwrap();
        let sh = |script: &str| {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .env("HOME", &home)
                .output()
                .unwrap()
        };
        // No supervisor is installed in this HOME, so the launch fails.
        let launch = supervisor_launch_script(
            &target("/srv/app"),
            &RemoteLaunch {
                guard: &ENTRY,
                extensions: &[],
                env: &[],
                approve_project: false,
            },
            "run-start",
        )
        .unwrap();
        assert!(!sh(&launch).status.success());
        assert!(home
            .join(".orbit-pi/runs/run-start")
            .join(SUPERVISOR_LAUNCH_FAILED)
            .exists());
        let started = std::time::Instant::now();
        let bridge = sh(&supervisor_bridge_script("run-start", true).unwrap());
        assert_eq!(bridge.status.code(), Some(69));
        assert!(String::from_utf8_lossy(&bridge.stderr).contains("could not start"));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        // A reattach never waits.
        assert!(!supervisor_bridge_script("run-start", false)
            .unwrap()
            .contains("while"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn launch_script_installs_and_loads_extra_extensions_with_env() {
        let script = launch_script(
            &target("/srv/app"),
            &RemoteLaunch {
                guard: &ENTRY,
                extensions: &[RemoteExtension {
                    dir: "remote-workflow",
                    files: &ENTRY,
                }],
                env: &[("ORBIT_WORKFLOW_MODE", "plan's")],
                approve_project: false,
            },
        )
        .expect("script");
        assert!(script.contains("mkdir -p \"$HOME/.orbit-pi/remote-workflow\""));
        assert!(script
            .contains("cat > \"$HOME/.orbit-pi/remote-workflow/index.js\" <<'ORBIT_GUARD_EOF'"));
        let exec = script.lines().last().expect("exec line");
        assert!(exec.starts_with(
            "exec env PI_SKIP_VERSION_CHECK=1 ORBIT_WORKFLOW_MODE='plan'\\''s' \"$PI\""
        ));
        assert!(exec.ends_with(
            "--extension \"$G/index.js\" --extension \"$HOME/.orbit-pi/remote-workflow/index.js\""
        ));
    }

    #[test]
    fn launch_script_rejects_unsafe_extensions_and_env() {
        let launch = |extensions: &[RemoteExtension<'_>], env: &[(&str, &str)]| {
            launch_script(
                &target("/a"),
                &RemoteLaunch {
                    guard: &ENTRY,
                    extensions,
                    env,
                    approve_project: false,
                },
            )
        };
        let ext = |dir| RemoteExtension { dir, files: &ENTRY };
        assert!(launch(&[ext("../x")], &[]).is_err());
        assert!(
            launch(&[ext("remote-guard")], &[]).is_err(),
            "never over the guard"
        );
        assert!(
            launch(
                &[RemoteExtension {
                    dir: "remote-x",
                    files: &[RemoteFile {
                        name: "other.js",
                        contents: ""
                    }]
                }],
                &[]
            )
            .is_err(),
            "an entry point is required"
        );
        assert!(launch(&[], &[("PATH=x; rm", "v")]).is_err());
        assert!(launch(&[], &[("lower", "v")]).is_err());
        assert!(launch(&[ext("remote-x")], &[("ORBIT_X", "$(rm -rf ~)")]).is_ok());
    }

    #[test]
    fn the_workflow_script_takes_plain_ids_only() {
        let script = set_workflow_mode_script("0198-abc_d.e", "plan").expect("plain");
        assert!(script.contains("'0198-abc_d.e' 'plan'"));
        assert!(script.contains("exec node -e "));
        assert!(
            !SET_WORKFLOW_JS.contains('\''),
            "the JS travels in single quotes"
        );
        assert!(set_workflow_mode_script("a b", "plan").is_err());
        assert!(set_workflow_mode_script("id", "plan; rm").is_err());
        assert!(set_workflow_mode_script("", "plan").is_err());
    }

    /// Run the workflow script against a sandboxed home with this machine's
    /// Node and a fake `pi`: it merges into the map and replaces a broken one.
    #[cfg(unix)]
    #[test]
    fn the_workflow_script_merges_into_workflow_json() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return; // no Node on this machine: covered by the shape test above
        }
        let home = std::env::temp_dir().join(format!("orbit-workflow-{}", std::process::id()));
        let bin = home.join(".pi/agent/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("pi"), "#!/bin/sh\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(bin.join("pi"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let store = home.join(".orbit-pi/workflow.json");
        let run = |id: &str, mode: &str| {
            // Keep this machine's node reachable, but not a system pi.
            let node = std::process::Command::new("sh")
                .args(["-c", "command -v node"])
                .output()
                .unwrap();
            let node_dir = std::path::Path::new(String::from_utf8_lossy(&node.stdout).trim())
                .parent()
                .unwrap()
                .to_path_buf();
            std::process::Command::new("sh")
                .arg("-c")
                .arg(set_workflow_mode_script(id, mode).unwrap())
                .env("HOME", &home)
                .env("PATH", format!("{}:/usr/bin:/bin", node_dir.display()))
                .output()
                .unwrap()
        };
        let read = || -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(&store).unwrap()).unwrap()
        };
        let first = run("s1", "plan");
        assert!(
            first.status.success(),
            "{}",
            String::from_utf8_lossy(&first.stderr)
        );
        assert!(String::from_utf8_lossy(&first.stdout).starts_with(WORKFLOW_STARTED));
        assert!(run("s2", "ask").status.success());
        assert_eq!(read(), serde_json::json!({"s1": "plan", "s2": "ask"}));
        std::fs::write(&store, "not json").unwrap();
        assert!(run("s3", "build").status.success());
        assert_eq!(read(), serde_json::json!({"s3": "build"}));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A sandbox home with a stub `pi` where the installer puts it, and a
    /// `PATH` that reaches this machine's `node` and `git` but not a system
    /// `pi`. `None` when this machine has no Node.
    #[cfg(unix)]
    fn script_sandbox(tag: &str) -> Option<(std::path::PathBuf, String)> {
        use std::os::unix::fs::PermissionsExt;
        let node = std::process::Command::new("sh")
            .args(["-c", "command -v node"])
            .output()
            .ok()?;
        let node = String::from_utf8_lossy(&node.stdout).trim().to_string();
        if node.is_empty() {
            return None;
        }
        let home = std::env::temp_dir().join(format!(
            "orbit-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let bin = home.join(".pi/agent/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("pi"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(bin.join("pi"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let node_dir = std::path::Path::new(&node)
            .parent()
            .unwrap()
            .display()
            .to_string();
        Some((home, format!("{node_dir}:/usr/bin:/bin")))
    }

    #[cfg(unix)]
    fn run_in(
        home: &std::path::Path,
        path: &str,
        script: &str,
        input: Option<&str>,
    ) -> std::process::Output {
        use std::io::Write;
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .env("HOME", home)
            .env("PATH", path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        if let Some(input) = input {
            stdin.write_all(input.as_bytes()).unwrap();
        }
        drop(stdin);
        child.wait_with_output().unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn diagnostics_probe_checks_tools_and_storage_without_writing() {
        let Some((home, path)) = script_sandbox("diagnostics") else {
            return;
        };
        let pi = home.join(".pi/agent/bin/pi");
        let dir = home.join("Orbit's folder");
        std::fs::create_dir(&dir).unwrap();
        let check = || {
            let script = diagnostics_script(&target(dir.to_str().unwrap())).unwrap();
            let out = run_in(&home, &path, &script, None);
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        std::fs::write(&pi, "#!/bin/sh\necho secret >&2\necho 0.1.0\n").unwrap();
        let report = check();
        assert!(report.contains("orbit-check:unsupported|"));
        assert!(!report.contains("secret"));
        std::fs::write(&pi, "#!/bin/sh\ncase $1 in --version) echo 1.5.2;; *) echo '--mode rpc --extension --approve --no-approve';; esac\n").unwrap();
        let report = check();
        assert!(report.contains("orbit-check:1.5.2|"));
        assert!(report
            .trim()
            .rsplit('|')
            .next()
            .unwrap()
            .parse::<u64>()
            .is_ok());
        std::fs::remove_dir(&dir).unwrap();
        assert!(check().trim().ends_with("|directory"));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn explorer_scripts_reject_bad_targets_and_non_relative_paths() {
        assert!(list_files_script(&target("relative")).is_err());
        assert!(read_file_script(&target("relative"), "file").is_err());
        for file in [
            "",
            "/etc/passwd",
            "..",
            "a/../b",
            "./a",
            "a/",
            "a//b",
            "..\\x",
            "a\0b",
        ] {
            assert!(
                read_file_script(&target("/repo"), file).is_err(),
                "{file:?}"
            );
        }
    }

    #[cfg(unix)]
    fn explorer_result(
        home: &std::path::Path,
        path: &str,
        script: &str,
        marker: &str,
    ) -> serde_json::Value {
        let out = run_in(home, path, script, None);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).unwrap();
        let mut lines = stdout.lines();
        assert_eq!(lines.next(), Some(marker));
        let json = lines.next().unwrap();
        assert!(lines.next().is_none());
        if marker == FILES_STARTED {
            assert!(json.len() <= 2 * 1024 * 1024);
        }
        serde_json::from_str(json).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn explorer_lists_git_files_under_the_session_not_the_repo_root() {
        let Some((home, path)) = script_sandbox("explorer-git") else {
            return;
        };
        let setup = run_in(
            &home,
            &path,
            r#"set -eu
cd "$HOME"
git init -q
mkdir -p "it's nested/dir"
cd "it's nested"
touch tracked deleted dir/file ../outside
git add tracked deleted dir/file ../outside
rm deleted dir/file
rmdir dir
mkdir ../other
touch ../other/file
ln -s ../other dir
ln -s tracked link
printf 'tracked\nignored\n' > ../.gitignore
touch ignored .hidden 'new file'"#,
            None,
        );
        assert!(setup.status.success(), "{:?}", setup.stderr);
        let session = target(home.join("it's nested").to_str().unwrap());
        let script = list_files_script(&session).unwrap();
        assert_eq!(
            explorer_result(&home, &path, &script, FILES_STARTED),
            serde_json::json!({"files": [".hidden", "new file", "tracked"], "truncated": false})
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn explorer_walk_skips_dependencies_links_and_special_files_and_caps_depth() {
        let Some((home, path)) = script_sandbox("explorer-walk") else {
            return;
        };
        let setup = run_in(
            &home,
            &path,
            r#"set -eu
cd "$HOME"
mkdir -p work/.config work/node_modules/pkg work/.hg
cd work
touch .config/file node_modules/pkg/file .hg/index .env
ln -s .config alias
ln -s .env link
ln -s .. outside
mkfifo pipe"#,
            None,
        );
        assert!(setup.status.success(), "{:?}", setup.stderr);
        let dir = home.join("work");
        let session = target(dir.to_str().unwrap());
        let script = list_files_script(&session).unwrap();
        let mut expected =
            serde_json::json!({"files": [".config/file", ".env"], "truncated": false});
        assert_eq!(
            explorer_result(&home, &path, &script, FILES_STARTED),
            expected
        );
        let deep = dir.join("d/".repeat(24));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("too-deep"), "").unwrap();
        expected["truncated"] = true.into();
        assert_eq!(
            explorer_result(&home, &path, &script, FILES_STARTED),
            expected
        );
        for file in [
            ".config",
            "link",
            "alias/file",
            "outside/.pi/agent/bin/pi",
            "pipe",
        ] {
            let script = read_file_script(&session, file).unwrap();
            let out = run_in(&home, &path, &script, None);
            assert!(!out.status.success(), "{file}");
            assert_eq!(out.stdout, format!("{FILE_STARTED}\n").as_bytes());
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn explorer_git_overflow_keeps_complete_records_without_walking_ignored_files() {
        use std::os::unix::fs::PermissionsExt;
        let Some((home, path)) = script_sandbox("explorer-overflow") else {
            return;
        };
        let bin = home.join(".pi/agent/bin");
        let git = bin.join("git");
        std::fs::write(
            &git,
            r#"#!/bin/sh
exec node -e 'process.stdout.write("file\0" + "x".repeat(3 * 1024 * 1024))'
"#,
        )
        .unwrap();
        std::fs::set_permissions(git, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(home.join("file"), "").unwrap();
        std::fs::write(home.join("ignored"), "").unwrap();
        let path = format!("{}:{path}", bin.display());
        let script = list_files_script(&target(home.to_str().unwrap())).unwrap();
        assert_eq!(
            explorer_result(&home, &path, &script, FILES_STARTED),
            serde_json::json!({"files": ["file"], "truncated": true})
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn explorer_reads_literal_binary_paths_and_caps_file_bytes() {
        let Some((home, path)) = script_sandbox("explorer-read") else {
            return;
        };
        let session = target(home.to_str().unwrap());
        let read = |file| {
            let script = read_file_script(&session, file).unwrap();
            explorer_result(&home, &path, &script, FILE_STARTED)
        };
        let file = "-it's $(touch injected)/binary";
        std::fs::create_dir(home.join("-it's $(touch injected)")).unwrap();
        std::fs::write(home.join(file), [0, 255, 1]).unwrap();
        assert_eq!(read(file), serde_json::json!({"size": 3, "base64": "AP8B"}));
        assert!(!home.join("injected").exists());
        let limit = 2 * 1024 * 1024;
        let big = std::fs::File::create(home.join("big")).unwrap();
        big.set_len(limit).unwrap();
        let exact = read("big");
        assert_eq!(exact["size"], limit);
        assert_eq!(exact["base64"].as_str().unwrap().len(), 2_796_204);
        big.set_len(limit + 1).unwrap();
        assert_eq!(
            read("big"),
            serde_json::json!({"size": limit + 1, "base64": ""})
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn review_script_collects_both_sections_without_touching_the_index() {
        let Some((home, path)) = script_sandbox("review") else {
            return;
        };
        let repo = home.join("it's a repo");
        let nested = repo.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let setup = run_in(
            &home,
            &path,
            r#"set -eu
cd "$HOME/it's a repo"
git init -q
printf 'base\n' > tracked
printf 'same\n' > old
git add tracked old
git -c user.name=test -c user.email=test@example.org commit -qm base
git mv old 'new "name"'
printf 'staged\n' > tracked
git add tracked
printf 'working\n' > tracked
printf 'untracked\n' > '-new file'
printf '\000binary' > image
ln -s tracked link
git config diff.external false
git config diff.test.textconv false
printf 'tracked diff=test\n' > .git/info/attributes"#,
            None,
        );
        assert!(setup.status.success(), "{:?}", setup.stderr);
        let index = repo.join(".git/index");
        let before = std::fs::read(&index).unwrap();
        let script = review_script(&target(nested.to_str().unwrap())).unwrap();
        let out = run_in(&home, &path, &script, None);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(std::fs::read(index).unwrap(), before);
        let stdout = String::from_utf8(out.stdout).unwrap();
        let mut lines = stdout.lines();
        assert_eq!(lines.next(), Some(REVIEW_STARTED));
        let data: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        assert!(lines.next().is_none());
        assert_eq!(data["truncated"], false);
        let staged = &data["staged"];
        assert_eq!(staged["numstat"], "0\t0\tnew \"name\"\n1\t1\ttracked\n");
        let patch = staged["patch"].as_str().unwrap();
        assert!(patch.contains(r#"diff --git a/old "b/new \"name\"""#));
        assert!(patch.contains("-base\n+staged\n"));
        let unstaged = &data["unstaged"];
        assert_eq!(
            unstaged["numstat"],
            "1\t1\ttracked\n1\t0\t-new file\n-\t-\timage\n"
        );
        let patch = unstaged["patch"].as_str().unwrap();
        assert!(patch.contains("-staged\n+working\n"));
        assert!(patch.contains("+untracked\n"));
        assert!(patch.contains("Binary files "));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn review_script_reports_non_repos_and_bounds_output() {
        let Some((home, path)) = script_sandbox("review-limits") else {
            return;
        };
        let repo = home.join("repo");
        std::fs::create_dir(&repo).unwrap();
        let script = review_script(&target(repo.to_str().unwrap())).unwrap();
        let failed = run_in(&home, &path, &script, None);
        assert!(!failed.status.success());
        assert!(!failed.stderr.is_empty());
        assert!(run_in(&home, &path, "git init -q \"$HOME/repo\"", None)
            .status
            .success());
        for i in 0..101 {
            std::fs::write(repo.join(i.to_string()), "line\n").unwrap();
        }
        let collect = || {
            let out = run_in(&home, &path, &script, None);
            assert!(out.status.success());
            let stdout = String::from_utf8(out.stdout).unwrap();
            let json = stdout.lines().nth(1).unwrap();
            assert!(json.len() <= 2 * 1024 * 1024);
            let data: serde_json::Value = serde_json::from_str(json).unwrap();
            assert_eq!(data["truncated"], true);
            data
        };
        let data = collect();
        assert_eq!(
            data["unstaged"]["numstat"]
                .as_str()
                .unwrap()
                .lines()
                .count(),
            100
        );
        std::fs::write(repo.join("0"), "\"\n".repeat(800_000)).unwrap();
        assert!(run_in(&home, &path, "git -C \"$HOME/repo\" add 0", None)
            .status
            .success());
        assert!(!collect()["staged"]["patch"].as_str().unwrap().is_empty());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn clone_destinations_are_home_relative_or_absolute() {
        assert!(is_clone_destination("~/code/app"));
        assert!(is_clone_destination("/srv/app"));
        assert!(!is_clone_destination("~/"));
        assert!(!is_clone_destination("/"));
        assert!(!is_clone_destination("code/app"));
        assert!(!is_clone_destination("~/a/../../etc"));
        assert!(!is_clone_destination("~/a\nb"));
        assert!(clone_script("--upload-pack=x", "~/a").is_err());
        assert!(clone_script("https://h/r.git x", "~/a").is_err());
        assert!(clone_script("https://h/r.git", "a").is_err());
        let script = clone_script("git@github.com:o/r.git", "~/code/it's").unwrap();
        assert!(
            script.contains("dest=\"$HOME\"/'code/it'\\''s'"),
            "{script}"
        );
        assert!(script.contains("git clone --quiet -- \"$url\" \"$dest\""));
        assert!(
            !COPY_FILES_JS.contains('\''),
            "the JS travels in single quotes"
        );
        assert!(copy_files_script("relative").is_err());
    }

    /// Clone a real local repository into a sandbox home: done, then reused,
    /// then refused over a different folder's contents; a bad URL reports
    /// git's own words as `detail` lines and still exits 0.
    #[cfg(unix)]
    #[test]
    fn the_clone_script_clones_reuses_and_explains() {
        let Some((home, path)) = script_sandbox("clone") else {
            return;
        };
        let git = |args: &[&str], dir: &std::path::Path| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", &home)
                .output()
                .map(|out| out.status.success())
                .unwrap_or(false);
            assert!(ok, "git {args:?}");
        };
        let origin = home.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        git(&["init", "-q"], &origin);
        std::fs::write(origin.join("README"), "hi\n").unwrap();
        git(&["add", "README"], &origin);
        git(
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "init",
            ],
            &origin,
        );
        let url = origin.display().to_string();

        let lines = |out: &std::process::Output| String::from_utf8_lossy(&out.stdout).into_owned();
        let first = run_in(
            &home,
            &path,
            &clone_script(&url, "~/code/app").unwrap(),
            None,
        );
        assert!(first.status.success());
        let real = std::fs::canonicalize(home.join("code/app")).unwrap();
        assert!(
            lines(&first).contains(&format!("{CLONE_PREFIX}done {}", real.display())),
            "{}{}",
            lines(&first),
            String::from_utf8_lossy(&first.stderr)
        );
        assert!(home.join("code/app/README").exists());

        let again = run_in(
            &home,
            &path,
            &clone_script(&url, "~/code/app").unwrap(),
            None,
        );
        assert!(lines(&again).contains(&format!("{CLONE_PREFIX}existing {}", real.display())));

        std::fs::create_dir_all(home.join("busy")).unwrap();
        std::fs::write(home.join("busy/file"), "x").unwrap();
        let busy = run_in(&home, &path, &clone_script(&url, "~/busy").unwrap(), None);
        assert!(lines(&busy).contains(&format!("{CLONE_PREFIX}failed not-empty")));

        let missing = home.join("no-such-repo").display().to_string();
        let bad = run_in(
            &home,
            &path,
            &clone_script(&missing, "~/other").unwrap(),
            None,
        );
        assert!(
            bad.status.success(),
            "git's failure is reported, not exited with"
        );
        assert!(lines(&bad).contains(&format!("{CLONE_PREFIX}failed ")));
        assert!(lines(&bad).contains(&format!("{CLONE_PREFIX}detail ")));
        assert!(
            bad.stderr.is_empty(),
            "nothing for the ssh runner to misread"
        );
        assert!(
            !home.join("other").exists(),
            "a failed clone leaves no folder"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Copy files into a project with this machine's Node: nested folders are
    /// created, files are 0600, and paths that escape — `..`, absolute, or a
    /// folder symlinked outside — are refused one by one.
    #[cfg(unix)]
    #[test]
    fn the_copy_script_writes_inside_the_project_only() {
        use std::os::unix::fs::PermissionsExt;
        let Some((home, path)) = script_sandbox("copy") else {
            return;
        };
        let project = home.join("project");
        let outside = home.join("outside");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, project.join("linked")).unwrap();
        std::os::unix::fs::symlink(outside.join("target"), project.join(".envrc")).unwrap();
        let b64 = |text: &str| {
            use std::fmt::Write;
            // Tiny base64 encoder: the crate has no base64 dependency.
            const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let bytes = text.as_bytes();
            let mut out = String::new();
            for chunk in bytes.chunks(3) {
                let n = (chunk[0] as u32) << 16
                    | (*chunk.get(1).unwrap_or(&0) as u32) << 8
                    | *chunk.get(2).unwrap_or(&0) as u32;
                for i in 0..4 {
                    if i <= chunk.len() {
                        let _ = out.write_char(T[(n >> (18 - 6 * i) & 63) as usize] as char);
                    } else {
                        out.push('=');
                    }
                }
            }
            out
        };
        let input = serde_json::json!([
            {"path": ".env", "data": b64("KEY=1\n")},
            {"path": "apps/web/.env.local", "data": b64("WEB=2\n")},
            {"path": ".envrc", "data": b64("use nix\n")},
            {"path": "../escape", "data": b64("x")},
            {"path": "/etc/passwd", "data": b64("x")},
            {"path": "linked/.env", "data": b64("x")},
        ])
        .to_string();
        let real = std::fs::canonicalize(&project).unwrap();
        let out = run_in(
            &home,
            &path,
            &copy_files_script(&real.display().to_string()).unwrap(),
            Some(&input),
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(stdout.starts_with(COPY_STARTED));
        for wrote in [".env", "apps/web/.env.local", ".envrc"] {
            assert!(
                stdout.contains(&format!("orbit-copy: wrote {wrote}\n")),
                "{stdout}"
            );
        }
        for refused in ["../escape", "/etc/passwd", "linked/.env"] {
            assert!(
                stdout.contains(&format!("orbit-copy: failed {refused}\t")),
                "{stdout}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(project.join(".env")).unwrap(),
            "KEY=1\n"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("apps/web/.env.local")).unwrap(),
            "WEB=2\n"
        );
        let mode = std::fs::metadata(project.join(".env"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(
            !std::fs::symlink_metadata(project.join(".envrc"))
                .unwrap()
                .file_type()
                .is_symlink(),
            "a symlink at the file's name is replaced, not written through"
        );
        assert!(!outside.join("target").exists());
        assert!(!outside.join(".env").exists());
        assert!(!home.join("escape").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn the_delete_script_removes_only_a_file_inside_the_store() {
        let Some((home, path)) = script_sandbox("delete-session") else {
            return;
        };
        let store = home.join(".pi/agent/sessions/--srv-app--");
        std::fs::create_dir_all(&store).unwrap();
        let session = store.join("a.jsonl");
        std::fs::write(&session, "{}\n").unwrap();
        let out = run_in(
            &home,
            &path,
            &delete_session_script(&session.display().to_string()).unwrap(),
            None,
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!session.exists());

        let outside = home.join("keep.jsonl");
        std::fs::write(&outside, "{}\n").unwrap();
        let out = run_in(
            &home,
            &path,
            &delete_session_script(&outside.display().to_string()).unwrap(),
            None,
        );
        assert!(!out.status.success(), "a path outside the store is refused");
        assert!(outside.exists());

        let missing = store.join("missing.jsonl");
        let out = run_in(
            &home,
            &path,
            &delete_session_script(&missing.display().to_string()).unwrap(),
            None,
        );
        assert!(!out.status.success(), "a missing file is not a success");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn machine_inventory_reads_only_names_and_user_files() {
        let Some((home, path)) = script_sandbox("machine-inventory") else {
            return;
        };
        let root = home.join(".pi/agent");
        std::fs::create_dir_all(root.join("skills/notes")).unwrap();
        std::fs::write(root.join("skills/notes/SKILL.md"), "# Notes\n").unwrap();
        std::fs::write(root.join("settings.json"), r#"{"packages":["npm:on",{"source":"npm:off","autoload":false}]}"#).unwrap();
        std::fs::write(root.join("mcp.json"), r#"{"mcpServers":{"docs":{},"search":{}}}"#).unwrap();
        std::fs::create_dir_all(home.join(".orbit-pi")).unwrap();
        std::fs::write(home.join(".orbit-pi/access-rules.json"), r#"{"version":1,"rules":[]}"#).unwrap();
        let project = home.join("project");
        std::fs::create_dir_all(project.join(".pi/skills/local")).unwrap();
        std::fs::write(project.join(".pi/skills/local/SKILL.md"), "# Local\n").unwrap();
        std::fs::write(project.join(".pi/mcp.json"), r#"{"mcpServers":{"project":{}}}"#).unwrap();
        let out = run_in(
            &home,
            &path,
            &machine_inventory_script(&project.display().to_string()).unwrap(),
            None,
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["rules"]["version"], 1);
        assert!(value["skills"].as_array().unwrap().iter().any(|s| s["name"] == "notes"));
        assert!(value["skills"].as_array().unwrap().iter().any(|s| s["name"] == "local"));
        assert!(value["packages"].as_array().unwrap().iter().any(|p| p["source"] == "npm:off" && p["enabled"] == false));
        assert!(value["mcp"].as_array().unwrap().iter().any(|m| m["name"] == "docs"));
        assert!(value["mcp"].as_array().unwrap().iter().any(|m| m["name"] == "project"));
        assert_eq!(value["rulesInvalid"], false);
        assert_eq!(value["rulesRevision"].as_str().unwrap().len(), 64);
        std::fs::write(
            home.join(".orbit-pi/access-rules.json"),
            r#"{"version":1,"rules":[{"scope":"nowhere","target":"exec","pattern":"","action":"deny"}]}"#,
        )
        .unwrap();
        let out = run_in(
            &home,
            &path,
            &machine_inventory_script(&project.display().to_string()).unwrap(),
            None,
        );
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["rulesInvalid"], true, "the guard would block this file");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn writing_permissions_validates_and_replaces_atomically() {
        let Some((home, path)) = script_sandbox("machine-rules") else {
            return;
        };
        let store = home.join(".orbit-pi/access-rules.json");
        std::fs::create_dir_all(store.parent().unwrap()).unwrap();
        std::fs::write(&store, r#"{"version":1,"rules":[]}"#).unwrap();
        // The revision the inventory reports, as a preview would carry it.
        let revision = || {
            let out = run_in(
                &home,
                &path,
                &machine_inventory_script(&home.display().to_string()).unwrap(),
                None,
            );
            let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            value["rulesRevision"].as_str().unwrap().to_string()
        };
        let good = r#"{"version":1,"rules":[{"scope":"any","target":"exec","pattern":"","action":"deny"}]}"#;
        let previewed = revision();
        let out = run_in(&home, &path, &write_permissions_script(&previewed).unwrap(), Some(good));
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).contains(PERMISSIONS_WRITTEN));
        assert!(std::fs::read_to_string(&store).unwrap().contains(r#""action":"deny""#));
        let current = revision();
        let bad = r#"{"version":1,"rules":[{"scope":"nowhere","target":"exec","pattern":"","action":"deny"}]}"#;
        let out = run_in(&home, &path, &write_permissions_script(&current).unwrap(), Some(bad));
        assert!(!out.status.success(), "an invalid policy is refused");
        assert!(std::fs::read_to_string(&store).unwrap().contains(r#""action":"deny""#), "the previous policy survives");

        // A rule added on the host after the preview is never overwritten.
        let newer = r#"{"version":1,"rules":[{"scope":"any","target":"net","pattern":"","action":"deny"}]}"#;
        std::fs::write(&store, newer).unwrap();
        let out = run_in(&home, &path, &write_permissions_script(&current).unwrap(), Some(good));
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).contains(PERMISSIONS_CHANGED));
        assert_eq!(std::fs::read_to_string(&store).unwrap(), newer);
        assert!(
            std::fs::read_dir(store.parent().unwrap()).unwrap().count() == 1,
            "the temp file is removed"
        );
        // A file that appeared since an `absent` preview is not replaced either.
        let out = run_in(&home, &path, &write_permissions_script("absent").unwrap(), Some(good));
        assert!(String::from_utf8_lossy(&out.stdout).contains(PERMISSIONS_CHANGED));
        assert_eq!(std::fs::read_to_string(&store).unwrap(), newer);
        assert!(write_permissions_script("not-a-revision").is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// List a sandboxed session store with this machine's Node: named and
    /// unnamed sessions come back newest-first with the newest user message's
    /// time, a draft and a non-session file are skipped, and `limit` holds.
    #[cfg(unix)]
    #[test]
    fn the_session_list_reads_only_what_a_row_shows() {
        let Some((home, path)) = script_sandbox("sessions") else {
            return;
        };
        assert!(
            !LIST_SESSIONS_JS.contains('\''),
            "the JS travels in single quotes"
        );
        let store = home.join(".pi/agent/sessions/--srv-app--");
        std::fs::create_dir_all(&store).unwrap();
        let write = |name: &str, lines: &[serde_json::Value]| {
            let text: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
            std::fs::write(store.join(name), text.join("\n") + "\n").unwrap();
            // Space the mtimes so the newest-first order is deterministic.
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let header = |id: &str| serde_json::json!({"type": "session", "id": id, "cwd": "/srv/app"});
        let user = |text: &str, at: &str| {
            serde_json::json!({
                "type": "message", "timestamp": at,
                "message": {"role": "user", "content": [{"type": "text", "text": text}]}
            })
        };
        write(
            "a.jsonl",
            &[
                header("a"),
                user("fix the build", "2026-01-01T10:00:00Z"),
                serde_json::json!({"type": "session_info", "name": "Build fix"}),
                user("and the tests", "2026-01-02T10:00:00Z"),
                serde_json::json!({"type": "message", "message": {"role": "assistant", "content": "ok"}}),
            ],
        );
        write("draft.jsonl", &[header("draft")]);
        write("notes.txt", &[header("nope")]);
        write(
            "b.jsonl",
            &[header("b"), user("hello there", "2026-01-03T10:00:00Z")],
        );

        let out = run_in(&home, &path, &list_sessions_script(300), None);
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let mut lines = stdout.lines();
        assert_eq!(lines.next(), Some(LIST_SESSIONS_STARTED));
        let rows: Vec<serde_json::Value> =
            lines.map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(rows.len(), 2, "{stdout}");
        assert_eq!(rows[0]["id"], "b", "newest file first");
        assert_eq!(rows[0]["name"], serde_json::Value::Null);
        assert_eq!(rows[1]["id"], "a");
        assert_eq!(rows[1]["name"], "Build fix");
        assert_eq!(rows[1]["first"], "fix the build");
        assert_eq!(
            rows[1]["time"], "2026-01-02T10:00:00Z",
            "the newest user message"
        );
        assert_eq!(rows[1]["cwd"], "/srv/app");
        assert!(rows[1]["path"]
            .as_str()
            .unwrap()
            .ends_with("/--srv-app--/a.jsonl"));

        let one = run_in(&home, &path, &list_sessions_script(1), None);
        assert_eq!(
            String::from_utf8_lossy(&one.stdout).lines().count(),
            2,
            "limit holds"
        );
        // Only an absent store means no history. Other failures must not
        // replace the last good sidebar snapshot with an empty list.
        let root = store.parent().unwrap();
        std::fs::remove_dir_all(root).unwrap();
        let empty = run_in(&home, &path, &list_sessions_script(300), None);
        assert!(empty.status.success());
        std::fs::write(root, "not a directory").unwrap();
        let invalid = run_in(&home, &path, &list_sessions_script(300), None);
        assert!(!invalid.status.success());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn branch_names_follow_gits_rules() {
        for ok in ["main", "feat/remote-ssh", "fix_1.2", "release/v2"] {
            assert!(is_branch_name(ok), "{ok}");
        }
        for bad in [
            "", "-f", "/a", "a/", "a.", "a.lock", "a..b", "a@{1}", "a//b", "a/.b", "a b", "a~1",
            "a^", "a:b", "a?", "a*", "a[", "a\\b", "@",
        ] {
            assert!(!is_branch_name(bad), "{bad:?}");
        }
        assert!(switch_branch_script(&target("/a"), "x; rm -rf ~", false).is_err());
        let script = switch_branch_script(&target("/srv/app"), "feat/x", false).unwrap();
        assert!(script.contains("git switch 'feat/x'"));
        assert!(
            script.contains("git checkout 'feat/x' --"),
            "the fallback never reads the name as a file"
        );
        let create = switch_branch_script(&target("/srv/app"), "feat/x", true).unwrap();
        assert!(create.contains("git switch -c 'feat/x'"));
        assert!(create.contains("git checkout -b 'feat/x'"));
    }

    /// Against a real repository: list newest first, switch, create, and a
    /// failed switch reported on stdout with exit 0 while the file of the same
    /// name keeps its edits.
    #[cfg(unix)]
    #[test]
    fn the_branch_scripts_list_switch_and_create() {
        let Some((home, path)) = script_sandbox("branches") else {
            return;
        };
        let repo = home.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", &home)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("notes"), "v1\n").unwrap();
        git(&["add", "notes"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "one",
        ]);
        git(&["branch", "older"]);
        let target = RemoteTarget {
            host: "vps".into(),
            port: None,
            dir: repo.display().to_string(),
        };
        let stdout = |script: String| {
            let out = run_in(&home, &path, &script, None);
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).into_owned()
        };

        let listed = stdout(list_branches_script(&target).unwrap());
        let names: Vec<&str> = listed
            .lines()
            .skip(1)
            .map(|line| line.split('\t').next().unwrap())
            .collect();
        assert_eq!(listed.lines().next(), Some(BRANCHES_STARTED));
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"main") && names.contains(&"older"));
        assert!(listed.lines().nth(1).unwrap().contains('\t'), "dated");

        assert!(
            stdout(switch_branch_script(&target, "older", false).unwrap())
                .ends_with("orbit-branch: ok\n")
        );
        let created = stdout(switch_branch_script(&target, "feat/new", true).unwrap());
        assert!(created.ends_with("orbit-branch: ok\n"), "{created}");
        let head = std::fs::read_to_string(repo.join(".git/HEAD")).unwrap();
        assert!(head.contains("refs/heads/feat/new"));

        // A file named like a missing branch keeps its edits.
        std::fs::write(repo.join("notes"), "edited\n").unwrap();
        let failed = stdout(switch_branch_script(&target, "notes", false).unwrap());
        assert!(failed.ends_with("orbit-branch: failed\n"), "{failed}");
        assert!(failed.contains("orbit-branch: detail "));
        assert_eq!(
            std::fs::read_to_string(repo.join("notes")).unwrap(),
            "edited\n"
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
