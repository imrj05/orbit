//! Preview and payload building for transferring local commits and working
//! changes to a server. The host script (see
//! `orbit_rpc::remote::transfer_apply_script`) owns the safe apply/rollback.

use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;
use serde_json::json;

use crate::server_clone::{strip_credentials, MAX_FILE_BYTES};

pub const MAX_LISTED_FILES: usize = 300;
pub const MAX_TRANSFER_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferFileKind {
    Tracked,
    Untracked,
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferFile {
    pub path: String,
    pub size: u64,
    pub kind: TransferFileKind,
    pub secret: bool,
    pub selected: bool,
    pub too_large: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferCommit {
    pub hash: String,
    pub short: String,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTransfer {
    pub root: PathBuf,
    pub workspace: PathBuf,
    pub branch: String,
    pub head: Option<String>,
    pub origin: Option<String>,
    pub subdir: String,
    pub files: Vec<TransferFile>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteCheckout {
    Missing,
    Empty,
    NotEmpty,
    NotDir,
    GitMissing,
    Unreadable,
    Repo {
        branch: Option<String>,
        head: Option<String>,
        dirty: bool,
    },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferPlan {
    pub local: LocalTransfer,
    pub fresh: bool,
    pub expected_head: Option<String>,
    pub clone_url: Option<String>,
    pub bundle_needed: bool,
    pub commits: Vec<TransferCommit>,
    /// The reason transfer is blocked, if any. `None` is safe to preview and
    /// confirm.
    pub blocked: Option<String>,
}

fn git_output(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if message.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            message
        });
    }
    Ok(output.stdout)
}

fn git_text(root: &Path, args: &[&str]) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&git_output(root, args)?)
        .trim()
        .to_string())
}

fn z_paths(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .filter(|path| !path.ends_with('/'))
        .collect()
}

/// Secret-looking paths are never selected by default. They can still be
/// explicitly ticked in the preview, with a warning, because they are the
/// user's files.
pub fn is_secret_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let segments: Vec<&str> = lower.split('/').collect();
    name == ".env"
        || name.starts_with(".env.")
        || name == ".envrc"
        || name == ".dev.vars"
        || name == ".npmrc"
        || name == ".pypirc"
        || name == ".netrc"
        || name == "credentials"
        || name.starts_with("credentials.")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("id_ecdsa")
        || name.starts_with("id_dsa")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.ends_with(".p12")
        || name.ends_with(".pfx")
        || segments
            .iter()
            .any(|part| matches!(*part, ".ssh" | ".aws" | ".gnupg"))
}

/// Inspect the local repository/workspace for a transfer preview. Blocking.
pub fn inspect_local(workspace: &Path) -> Result<LocalTransfer, String> {
    let root = PathBuf::from(git_text(workspace, &["rev-parse", "--show-toplevel"])?);
    let branch = git_text(&root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map_err(|_| "Detached HEAD: check out a branch before transferring.".to_string())?;
    if !orbit_rpc::remote::is_branch_name(&branch) {
        return Err("The current branch name cannot be transferred.".into());
    }
    let head = git_text(&root, &["rev-parse", "--verify", "HEAD"])
        .ok()
        .filter(|head| !head.is_empty());
    let origin = git_text(&root, &["remote", "get-url", "origin"])
        .ok()
        .filter(|url| !url.is_empty())
        .map(|url| strip_credentials(&url))
        .filter(|url| !url.is_empty());
    let workspace_canonical = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let root_canonical = root.canonicalize().unwrap_or_else(|_| root.clone());
    let subdir = workspace_canonical
        .strip_prefix(&root_canonical)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |path: String, kind: TransferFileKind| {
        if !seen.insert(path.clone()) {
            return;
        }
        let meta = std::fs::symlink_metadata(root.join(&path)).ok();
        let size = meta.as_ref().map(|meta| meta.len()).unwrap_or(0);
        let secret = is_secret_path(&path);
        let too_large = kind != TransferFileKind::Tracked && size > MAX_FILE_BYTES;
        let selected = match kind {
            TransferFileKind::Tracked => !secret && !too_large,
            TransferFileKind::Untracked => !secret && !too_large,
            TransferFileKind::Ignored => false,
        };
        files.push(TransferFile {
            path,
            size,
            kind,
            secret,
            selected,
            too_large,
        });
    };
    if head.is_some() {
        let changed = git_output(&root, &["diff", "--name-only", "-z", "HEAD"])?;
        for path in z_paths(&changed) {
            add(path, TransferFileKind::Tracked);
        }
    }
    let untracked = git_output(&root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    for path in z_paths(&untracked) {
        add(path, TransferFileKind::Untracked);
    }
    let ignored = git_output(
        &root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    )?;
    for path in z_paths(&ignored) {
        add(path, TransferFileKind::Ignored);
    }
    files.sort_by(|a, b| {
        (a.kind as u8)
            .cmp(&(b.kind as u8))
            .then_with(|| a.path.cmp(&b.path))
    });
    let truncated = files.len() > MAX_LISTED_FILES;
    files.truncate(MAX_LISTED_FILES);
    Ok(LocalTransfer {
        root,
        workspace: workspace.to_path_buf(),
        branch,
        head,
        origin,
        subdir,
        files,
        truncated,
    })
}

/// Parse [`orbit_rpc::remote::transfer_inspect_script`] output.
pub fn parse_remote_checkout(stdout: &str) -> RemoteCheckout {
    let started = orbit_rpc::remote::TRANSFER_INSPECT_STARTED;
    if !stdout.lines().any(|line| line == started) {
        return RemoteCheckout::Failed("the host did not answer the checkout check".into());
    }
    let value = |key: &str| {
        stdout
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{key}: ")))
            .unwrap_or("")
            .to_string()
    };
    match value("state").as_str() {
        "missing" => RemoteCheckout::Missing,
        "empty" => RemoteCheckout::Empty,
        "not-empty" => RemoteCheckout::NotEmpty,
        "not-dir" => RemoteCheckout::NotDir,
        "git-missing" => RemoteCheckout::GitMissing,
        "unreadable" => RemoteCheckout::Unreadable,
        "repo" => {
            let branch = value("branch");
            let head = value("head");
            RemoteCheckout::Repo {
                branch: (!branch.is_empty()).then_some(branch),
                head: (!head.is_empty()).then_some(head),
                dirty: value("dirty") == "yes",
            }
        }
        other => RemoteCheckout::Failed(format!("unknown checkout state `{other}`")),
    }
}

fn commits_between(root: &Path, range: &str) -> Result<Vec<TransferCommit>, String> {
    let output = git_output(
        root,
        &["log", "--format=%H%x00%h%x00%s", range, "-n", "100"],
    )?;
    let text = String::from_utf8_lossy(&output);
    let mut commits = Vec::new();
    for line in text.lines() {
        let mut fields = line.splitn(3, '\0');
        if let (Some(hash), Some(short), Some(subject)) =
            (fields.next(), fields.next(), fields.next())
        {
            commits.push(TransferCommit {
                hash: hash.into(),
                short: short.into(),
                subject: subject.into(),
            });
        }
    }
    Ok(commits)
}

fn is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> bool {
    Command::new("git")
        .current_dir(root)
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Combine local facts with what the host currently has.
pub fn plan_transfer(local: LocalTransfer, remote: RemoteCheckout) -> TransferPlan {
    let mut blocked = None;
    let mut fresh = false;
    let mut expected_head = None;
    let mut clone_url = None;
    let mut bundle_needed = false;
    let mut commits = Vec::new();
    match &remote {
        RemoteCheckout::Missing | RemoteCheckout::Empty => {
            fresh = true;
            clone_url = local.origin.clone();
            bundle_needed = local.head.is_some();
            if let (Some(origin), Some(head)) = (&local.origin, &local.head) {
                let range = format!("refs/remotes/origin/{}..HEAD", local.branch);
                if git_text(
                    &local.root,
                    &[
                        "rev-parse",
                        "--verify",
                        &format!("refs/remotes/origin/{}", local.branch),
                    ],
                )
                .is_ok()
                {
                    commits = commits_between(&local.root, &range).unwrap_or_default();
                    // A fresh clone gets origin; only local commits need a bundle.
                    bundle_needed = !commits.is_empty();
                } else {
                    commits = commits_between(&local.root, head).unwrap_or_default();
                    bundle_needed = true;
                }
                let _ = origin;
            } else if local.origin.is_none() && local.head.is_some() {
                commits = commits_between(&local.root, "HEAD").unwrap_or_default();
                bundle_needed = true;
            }
        }
        RemoteCheckout::Repo {
            branch,
            head,
            dirty,
        } => {
            if *dirty {
                blocked = Some("The host checkout has uncommitted changes. Commit, stash or discard them before transferring.".into());
            }
            match (branch.as_deref(), head.as_deref()) {
                (Some(remote_branch), Some(remote_head)) => {
                    expected_head = Some(remote_head.to_string());
                    if remote_branch != local.branch {
                        blocked = Some(format!(
                            "The host is on branch `{remote_branch}`, not `{}`.",
                            local.branch
                        ));
                    } else if let Some(local_head) = &local.head {
                        if !is_ancestor(&local.root, remote_head, local_head) {
                            blocked = Some(
                                "The host branch contains commits that are not in this checkout. Diverged history will not be overwritten.".into(),
                            );
                        } else {
                            let range = format!("{remote_head}..HEAD");
                            commits = commits_between(&local.root, &range).unwrap_or_default();
                            bundle_needed = !commits.is_empty();
                        }
                    } else {
                        blocked = Some(
                            "This local repository has no commits to match the host checkout."
                                .into(),
                        );
                    }
                }
                _ => {
                    blocked = Some("The host checkout is detached or has no branch. Check out the same branch there first.".into());
                }
            }
        }
        RemoteCheckout::NotEmpty => {
            blocked =
                Some("The host destination exists and is not empty or a git checkout.".into());
        }
        RemoteCheckout::NotDir => blocked = Some("The host destination is not a folder.".into()),
        RemoteCheckout::GitMissing => blocked = Some("Git is not installed on the host.".into()),
        RemoteCheckout::Unreadable => {
            blocked = Some("Orbit cannot read the host destination folder.".into())
        }
        RemoteCheckout::Failed(error) => blocked = Some(error.clone()),
    }
    TransferPlan {
        local,
        fresh,
        expected_head,
        clone_url,
        bundle_needed,
        commits,
        blocked,
    }
}

/// Build the JSON stdin payload for [`orbit_rpc::remote::transfer_apply_script`].
/// Only selected working files contribute to the patch or file copy; ignored
/// and secret files are absent unless explicitly ticked in the preview.
pub fn build_payload(plan: &TransferPlan) -> Result<String, String> {
    if let Some(blocked) = &plan.blocked {
        return Err(blocked.clone());
    }
    // The preview compared the host with one local branch and HEAD. A commit
    // or checkout since then would change what `git diff` and the bundle
    // send (a committed edit drops out of the diff), so the payload is only
    // built for the inspected state, and checked again once it is built.
    if local_moved(plan) {
        return Err(tr!("transfer.local_moved"));
    }
    let payload = build_payload_inner(plan)?;
    if local_moved(plan) {
        return Err(tr!("transfer.local_moved"));
    }
    Ok(payload)
}

/// Whether the local checkout is no longer on the branch and HEAD the
/// preview inspected. Blocking.
pub fn local_moved(plan: &TransferPlan) -> bool {
    let root = &plan.local.root;
    let branch = git_text(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok();
    let head = git_text(root, &["rev-parse", "--verify", "HEAD"])
        .ok()
        .filter(|head| !head.is_empty());
    branch.as_deref() != Some(plan.local.branch.as_str()) || head != plan.local.head
}

fn build_payload_inner(plan: &TransferPlan) -> Result<String, String> {
    let root = &plan.local.root;
    let selected: Vec<&TransferFile> = plan
        .local
        .files
        .iter()
        .filter(|file| file.selected)
        .collect();
    let tracked: Vec<&str> = selected
        .iter()
        .filter(|file| file.kind == TransferFileKind::Tracked)
        .map(|file| file.path.as_str())
        .collect();
    let patch = if tracked.is_empty() {
        Vec::new()
    } else {
        // Against the inspected commit, not whatever HEAD is by now.
        let base = plan.local.head.as_deref().unwrap_or("HEAD");
        let mut args = vec!["diff", "--binary", base, "--"];
        args.extend(tracked.iter().copied());
        git_output(root, &args)?
    };
    let bundle = if plan.bundle_needed {
        if plan.local.head.is_none() {
            Vec::new()
        } else {
            let path = std::env::temp_dir().join(format!(
                "orbit-transfer-{}-{}.bundle",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            let create = Command::new("git")
                .current_dir(root)
                .args([
                    "bundle",
                    "create",
                    &path.to_string_lossy(),
                    &format!("refs/heads/{}", plan.local.branch),
                ])
                .output()
                .map_err(|error| error.to_string())?;
            if !create.status.success() {
                let _ = std::fs::remove_file(&path);
                return Err(String::from_utf8_lossy(&create.stderr).trim().to_string());
            }
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            let _ = std::fs::remove_file(&path);
            bytes
        }
    } else {
        Vec::new()
    };
    let mut files = Vec::new();
    let mut file_bytes = 0usize;
    for file in selected
        .iter()
        .filter(|file| file.kind != TransferFileKind::Tracked)
    {
        if file.too_large || file.size > MAX_FILE_BYTES {
            return Err(format!("{} is too large to copy.", file.path));
        }
        let bytes = std::fs::read(root.join(&file.path))
            .map_err(|error| format!("{}: {error}", file.path))?;
        file_bytes = file_bytes
            .checked_add(bytes.len())
            .ok_or_else(|| "Transfer payload is too large.".to_string())?;
        files.push(json!({
            "path": file.path,
            "secret": file.secret,
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
        }));
    }
    if bundle.len() + patch.len() + file_bytes > MAX_TRANSFER_BYTES {
        return Err(
            "The transfer payload exceeds 32 MiB. Transfer fewer files or push the commits first."
                .into(),
        );
    }
    Ok(json!({
        "branch": plan.local.branch,
        "expectedHead": plan.expected_head,
        "cloneUrl": if plan.fresh { plan.clone_url.clone() } else { None },
        "bundle": (!bundle.is_empty()).then(|| base64::engine::general_purpose::STANDARD.encode(&bundle)),
        "patch": (!patch.is_empty()).then(|| base64::engine::general_purpose::STANDARD.encode(&patch)),
        "files": files,
    })
    .to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferApplyResult {
    Ok(String),
    Failed { kind: String, detail: String },
}

/// Parse [`orbit_rpc::remote::TRANSFER_PREFIX`] result lines.
pub fn parse_apply(stdout: &str) -> TransferApplyResult {
    let prefix = orbit_rpc::remote::TRANSFER_PREFIX;
    for line in stdout.lines().rev() {
        let Some(rest) = line.strip_prefix(prefix) else {
            continue;
        };
        if let Some(head) = rest.strip_prefix("ok ") {
            return TransferApplyResult::Ok(head.trim().to_string());
        }
        if let Some(rest) = rest.strip_prefix("failed ") {
            let (kind, detail) = rest.split_once('\t').unwrap_or((rest, ""));
            return TransferApplyResult::Failed {
                kind: kind.to_string(),
                detail: detail.to_string(),
            };
        }
    }
    TransferApplyResult::Failed {
        kind: "transport".into(),
        detail: "the host did not report a transfer result".into(),
    }
}

pub fn apply_failure_text(result: &TransferApplyResult) -> String {
    match result {
        TransferApplyResult::Ok(_) => String::new(),
        TransferApplyResult::Failed { kind, detail } => match kind.as_str() {
            "dirty" => "The host checkout has uncommitted changes; nothing was overwritten.".into(),
            "divergent" => format!("The host checkout diverged; nothing was overwritten. {detail}"),
            "conflict" => format!("The working-changes patch conflicts with the host checkout; the transfer was rolled back. {detail}"),
            "exists" => format!("The host already has {detail}; nothing was overwritten."),
            "not-empty" => "The host destination is not empty; nothing was overwritten.".into(),
            "no-branch" => format!("The host checkout does not have branch {detail}."),
            "invalid-path" => format!("Refused an unsafe file path: {detail}"),
            "clone" => format!("The host could not clone the repository: {detail}"),
            _ if !detail.is_empty() => detail.clone(),
            _ => "The transfer failed on the host.".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_and_ignored_defaults_never_select_themselves() {
        assert!(is_secret_path(".env"));
        assert!(is_secret_path("config/.env.production"));
        assert!(is_secret_path("certs/server.key"));
        assert!(!is_secret_path("src/main.rs"));
    }

    /// A selected edit previewed against a host on the same HEAD, then
    /// committed locally before confirming, must not "succeed" with an empty
    /// diff: the payload refuses and the preview is rebuilt.
    #[cfg(unix)]
    #[test]
    fn a_local_commit_after_the_preview_refuses_the_stale_payload() {
        use std::fs;
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let local = std::env::temp_dir().join(format!(
            "orbit-transfer-moved-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&local).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&local)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        fs::write(local.join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        let base = git_text(&local, &["rev-parse", "HEAD"]).unwrap();
        fs::write(local.join("a.txt"), "two\n").unwrap();
        let plan = plan_transfer(
            inspect_local(&local).unwrap(),
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some(base),
                dirty: false,
            },
        );
        assert!(!plan.bundle_needed && plan.blocked.is_none());
        assert!(!local_moved(&plan));
        let payload: serde_json::Value = serde_json::from_str(&build_payload(&plan).unwrap()).unwrap();
        assert!(payload["patch"].is_string(), "the edit is in the patch");

        git(&["commit", "-q", "-am", "commit the previewed edit"]);
        assert!(local_moved(&plan), "HEAD moved since the preview");
        assert_eq!(build_payload(&plan), Err(tr!("transfer.local_moved")));
        // A fresh preview sees the commit and sends it as a bundle.
        let fresh = plan_transfer(
            inspect_local(&local).unwrap(),
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: plan.local.head.clone(),
                dirty: false,
            },
        );
        assert!(fresh.bundle_needed);
        let _ = fs::remove_dir_all(&local);
    }

    #[cfg(unix)]
    #[test]
    fn preview_payload_transfers_commits_and_selected_changes_without_secrets() {
        use std::fs;
        use std::io::Write;
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "orbit-transfer-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let local = root.join("local");
        let home = root.join("home");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&home).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let out = Command::new("git")
                .current_dir(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&local, &["init", "-q", "-b", "main"]);
        git(&local, &["config", "user.email", "test@example.com"]);
        git(&local, &["config", "user.name", "Test"]);
        fs::write(local.join(".gitignore"), ".env\nignored.txt\n").unwrap();
        fs::write(local.join("a.txt"), "one\n").unwrap();
        git(&local, &["add", "."]);
        git(&local, &["commit", "-q", "-m", "base"]);
        let base = git_text(&local, &["rev-parse", "HEAD"]).unwrap();
        fs::write(local.join("a.txt"), "two\n").unwrap();
        git(&local, &["commit", "-q", "-am", "local commit"]);
        let local_head = git_text(&local, &["rev-parse", "HEAD"]).unwrap();
        fs::write(local.join("a.txt"), "three working\n").unwrap();
        fs::write(local.join("new.txt"), "new file\n").unwrap();
        fs::write(local.join(".env"), "SECRET=1\n").unwrap();
        fs::write(local.join("ignored.txt"), "ignored\n").unwrap();

        let local_seen = inspect_local(&local).unwrap();
        assert!(local_seen
            .files
            .iter()
            .any(|f| f.path == "a.txt" && f.selected));
        assert!(local_seen
            .files
            .iter()
            .any(|f| f.path == "new.txt" && f.selected));
        let secret = local_seen.files.iter().find(|f| f.path == ".env").unwrap();
        assert!(secret.secret && !secret.selected && secret.kind == TransferFileKind::Ignored);
        let ignored = local_seen
            .files
            .iter()
            .find(|f| f.path == "ignored.txt")
            .unwrap();
        assert!(!ignored.selected && ignored.kind == TransferFileKind::Ignored);

        let plan = plan_transfer(local_seen.clone(), RemoteCheckout::Missing);
        assert!(plan.blocked.is_none() && plan.fresh && plan.bundle_needed);
        assert!(plan
            .commits
            .iter()
            .any(|commit| commit.subject == "local commit"));
        let payload = build_payload(&plan).unwrap();
        assert!(!payload.contains(".env") && !payload.contains("SECRET"));
        assert!(!payload.contains("ignored.txt"));

        let dest = home.join("dest/project");
        let run = |script: &str, input: &str| {
            let mut child = Command::new("sh")
                .arg("-c")
                .arg(script)
                .env("HOME", &home)
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            child.wait_with_output().unwrap()
        };
        let script = orbit_rpc::remote::transfer_apply_script(&dest.display().to_string()).unwrap();
        let out = run(&script, &payload);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            parse_apply(&String::from_utf8_lossy(&out.stdout)),
            TransferApplyResult::Ok(local_head.clone())
        );
        assert_eq!(
            fs::read_to_string(dest.join("a.txt")).unwrap(),
            "three working\n"
        );
        assert_eq!(
            fs::read_to_string(dest.join("new.txt")).unwrap(),
            "new file\n"
        );
        assert!(!dest.join(".env").exists());
        assert!(!dest.join("ignored.txt").exists());
        assert_eq!(
            git_text(&dest, &["log", "-1", "--format=%s"]).unwrap(),
            "local commit"
        );

        // Fresh checkout with an origin clones it, then applies the unpushed
        // branch bundle, patch and selected files.
        let bare = root.join("origin.git");
        git(
            &root,
            &["init", "-q", "--bare", &bare.display().to_string()],
        );
        git(
            &local,
            &["remote", "add", "origin", &bare.display().to_string()],
        );
        git(
            &local,
            &["push", "-q", "origin", &format!("{base}:refs/heads/main")],
        );
        git(&local, &["fetch", "-q", "origin"]);
        let with_origin = inspect_local(&local).unwrap();
        assert!(with_origin.origin.is_some());
        let plan = plan_transfer(with_origin, RemoteCheckout::Missing);
        assert!(plan.blocked.is_none() && plan.fresh && plan.bundle_needed);
        assert_eq!(plan.commits.len(), 1);
        let payload = build_payload(&plan).unwrap();
        let cloned = home.join("fresh-clone");
        let script =
            orbit_rpc::remote::transfer_apply_script(&cloned.display().to_string()).unwrap();
        let out = run(&script, &payload);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            parse_apply(&String::from_utf8_lossy(&out.stdout)),
            TransferApplyResult::Ok(local_head.clone())
        );
        assert_eq!(
            fs::read_to_string(cloned.join("a.txt")).unwrap(),
            "three working\n"
        );
        assert_eq!(
            git_text(&cloned, &["log", "-1", "--format=%s"]).unwrap(),
            "local commit"
        );

        // Existing checkout at the base commit receives the same bundle/patch.
        let existing = home.join("existing");
        git(
            &root,
            &[
                "clone",
                "-q",
                "-b",
                "main",
                &local.display().to_string(),
                &existing.display().to_string(),
            ],
        );
        git(&existing, &["reset", "-q", "--hard", &base]);
        let plan = plan_transfer(
            local_seen,
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some(base.clone()),
                dirty: false,
            },
        );
        assert!(plan.blocked.is_none() && !plan.fresh);
        let payload = build_payload(&plan).unwrap();
        let script =
            orbit_rpc::remote::transfer_apply_script(&existing.display().to_string()).unwrap();
        let out = run(&script, &payload);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            parse_apply(&String::from_utf8_lossy(&out.stdout)),
            TransferApplyResult::Ok(local_head.clone())
        );
        assert_eq!(
            fs::read_to_string(existing.join("a.txt")).unwrap(),
            "three working\n"
        );
        assert_eq!(
            git_text(&existing, &["log", "-1", "--format=%s"]).unwrap(),
            "local commit"
        );

        // An explicitly selected secret-like file is sent, and lands 0600.
        let mut secret_plan_local = inspect_local(&local).unwrap();
        for file in &mut secret_plan_local.files {
            file.selected = file.path == ".env";
        }
        let secret_plan = plan_transfer(
            secret_plan_local,
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some(base.clone()),
                dirty: false,
            },
        );
        let payload = build_payload(&secret_plan).unwrap();
        let secret_dest = home.join("secret-dest");
        git(
            &root,
            &[
                "clone",
                "-q",
                "-b",
                "main",
                &local.display().to_string(),
                &secret_dest.display().to_string(),
            ],
        );
        git(&secret_dest, &["reset", "-q", "--hard", &base]);
        let script =
            orbit_rpc::remote::transfer_apply_script(&secret_dest.display().to_string()).unwrap();
        let out = run(&script, &payload);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            fs::read_to_string(secret_dest.join(".env")).unwrap(),
            "SECRET=1\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(secret_dest.join(".env"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600,
                "an explicitly selected secret is owner-only on the host"
            );
        }

        // A failed selected-file write after the patch rolls both back, with no
        // untracked leftovers from the patch.
        fs::create_dir_all(local.join("blocked")).unwrap();
        fs::write(local.join("blocked/x.txt"), "x\n").unwrap();
        let mut rollback_local = inspect_local(&local).unwrap();
        for file in &mut rollback_local.files {
            file.selected = matches!(file.path.as_str(), "a.txt" | "blocked/x.txt");
        }
        let rollback_plan = plan_transfer(
            rollback_local,
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some(base.clone()),
                dirty: false,
            },
        );
        let payload = build_payload(&rollback_plan).unwrap();
        let rollback_dest = home.join("rollback-dest");
        git(
            &root,
            &[
                "clone",
                "-q",
                "-b",
                "main",
                &local.display().to_string(),
                &rollback_dest.display().to_string(),
            ],
        );
        git(&rollback_dest, &["reset", "-q", "--hard", &base]);
        // The blocker is ignored, so the clean check passes and the failure
        // comes from the selected-file write, after the patch applied.
        fs::write(rollback_dest.join(".git/info/exclude"), "blocked\nkeep-ignored.txt\n").unwrap();
        fs::write(rollback_dest.join("blocked"), "not a folder\n").unwrap();
        fs::write(rollback_dest.join("keep-ignored.txt"), "mine\n").unwrap();
        let script =
            orbit_rpc::remote::transfer_apply_script(&rollback_dest.display().to_string()).unwrap();
        let out = run(&script, &payload);
        assert!(out.status.success());
        let result = parse_apply(&String::from_utf8_lossy(&out.stdout));
        assert!(
            matches!(result, TransferApplyResult::Failed { .. }),
            "{result:?}"
        );
        assert!(
            !matches!(&result, TransferApplyResult::Failed { kind, .. } if kind == "dirty"),
            "the rollback path ran: {result:?}"
        );
        let leftovers: Vec<String> =
            git_text(&rollback_dest, &["status", "--porcelain", "-z", "-uall"])
                .unwrap()
                .split('\0')
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect();
        assert!(
            leftovers.is_empty(),
            "the host checkout is clean after rollback: {leftovers:?}"
        );
        assert_eq!(
            fs::read_to_string(rollback_dest.join("a.txt")).unwrap(),
            "one\n",
            "the patch was rolled back"
        );
        assert_eq!(
            fs::read_to_string(rollback_dest.join("keep-ignored.txt")).unwrap(),
            "mine\n",
            "rollback leaves files the transfer did not create"
        );
        fs::remove_dir_all(local.join("blocked")).unwrap();
        fs::remove_file(rollback_dest.join("blocked")).unwrap();

        // A host that hides untracked files from `git status` still refuses a
        // checkout with untracked files, and never touches them.
        let hidden_dest = home.join("hidden-untracked");
        git(
            &root,
            &[
                "clone",
                "-q",
                "-b",
                "main",
                &local.display().to_string(),
                &hidden_dest.display().to_string(),
            ],
        );
        git(&hidden_dest, &["reset", "-q", "--hard", &base]);
        git(&hidden_dest, &["config", "status.showUntrackedFiles", "no"]);
        fs::write(hidden_dest.join("precious.txt"), "keep me\n").unwrap();
        let hidden_plan = plan_transfer(
            inspect_local(&local).unwrap(),
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some(base.clone()),
                dirty: false,
            },
        );
        let payload = build_payload(&hidden_plan).unwrap();
        let script =
            orbit_rpc::remote::transfer_apply_script(&hidden_dest.display().to_string()).unwrap();
        let out = run(&script, &payload);
        let result = parse_apply(&String::from_utf8_lossy(&out.stdout));
        assert!(
            matches!(&result, TransferApplyResult::Failed { kind, .. } if kind == "dirty"),
            "{result:?}"
        );
        assert_eq!(
            fs::read_to_string(hidden_dest.join("precious.txt")).unwrap(),
            "keep me\n"
        );

        // A host commit that is not in the local checkout blocks without writes.
        let divergent = plan_transfer(
            inspect_local(&local).unwrap(),
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some("0000000000000000000000000000000000000000".into()),
                dirty: false,
            },
        );
        assert!(divergent.blocked.is_some());
        let dirty_plan = plan_transfer(
            inspect_local(&local).unwrap(),
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some(local_head),
                dirty: true,
            },
        );
        assert!(dirty_plan.blocked.is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_inspect_parser_covers_clean_dirty_and_missing() {
        let started = orbit_rpc::remote::TRANSFER_INSPECT_STARTED;
        assert_eq!(
            parse_remote_checkout(&format!("{started}\nstate: missing\n")),
            RemoteCheckout::Missing
        );
        assert_eq!(
            parse_remote_checkout(&format!(
                "{started}\nstate: repo\nbranch: main\nhead: abc\ndirty: yes\n"
            )),
            RemoteCheckout::Repo {
                branch: Some("main".into()),
                head: Some("abc".into()),
                dirty: true
            }
        );
    }
}
