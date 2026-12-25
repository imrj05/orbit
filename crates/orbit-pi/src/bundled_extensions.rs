//! Orbit's bundled pi extensions.
//!
//! Orbit ships small pi extensions under `contrib/` and loads them with
//! `pi --extension <path>` on every session process it spawns:
//!
//! - **quota bridge** (`contrib/orbit-quota-extension/`) — fetches each
//!   configured provider's account quota through pi's own credential
//!   resolution and appends normalized snapshots as custom session entries.
//! - **guard** (`contrib/orbit-guard-extension/`) — intercepts `tool_call` and
//!   confirms the mutating calls the active access mode does not
//!   auto-approve (see [`crate::access`]).
//! - **auto-title** (`contrib/orbit-title-extension/`) — after the first turn
//!   settles, asks a model for a short session title and sets it through
//!   `pi.setSessionName` (see [`crate::auto_title`]).
//! - **workflow** (`contrib/orbit-workflow-extension/`) — scopes the session
//!   to Plan/Build/Ask: disables write tools in read-only modes, gates bash to
//!   a read-only allowlist, and injects mode guidance (see [`crate::workflow`]).
//! - **subagents** (`contrib/orbit-subagents-extension/`) — registers the
//!   `subagent` tool: delegates a scoped task to a child `pi` process and
//!   returns only its report and cost. Every session spawn also exports the
//!   installed entry points as `ORBIT_BUNDLED_EXTENSIONS`, which the subagent
//!   tool forwards with `--extension` so a child inherits the guardrails.
//! - **accounts** (`contrib/orbit-accounts-extension/`) — registers every
//!   extra provider account as its own provider (`<provider>~<slug>`), so all
//!   accounts are signed in separately and live in one session at once (see
//!   [`crate::provider_accounts`]). Forwarded to subagents with the
//!   guardrails, so a child can run an account's model too.
//! - **review** (`contrib/orbit-review-extension/`) — the tools the agent reads
//!   and answers review comment threads with. Its entry point is exported as
//!   `ORBIT_REVIEW_EXTENSION`, which the guard and workflow extensions trust
//!   those tools by. Never forwarded to subagents.
//! - **ask** (`contrib/orbit-ask-extension/`) — the `ask_user_question` tool
//!   behind the question panel (see [`crate::ask`]), left out when the user has
//!   a question tool of their own. Trusted through `ORBIT_ASK_EXTENSION` like
//!   the review tools. Never forwarded: a child has no one to ask.
//! - **fast mode** (`contrib/orbit-fast-mode-extension/`) — asks OpenAI for its
//!   Fast service tier in the sessions the user turned it on for (see
//!   [`crate::fast_mode`]). Never forwarded: it costs more, and a child was not
//!   what the user turned it on for.
//!
//! Nothing is installed and no settings file is touched: each extension is
//! materialized under `~/.orbit-pi/` and rewritten only when its contents
//! change, so app updates can never leave a stale registration behind. The
//! quota payload contract is `crates/orbit-rpc/docs/quota-rpc.md`.

use std::fs;
use std::path::{Path, PathBuf};

use orbit_rpc::remote::{RemoteExtension, RemoteFile, RemoteLaunch, RemoteTarget};
use orbit_rpc::PiClient;

use crate::session_defaults::SessionDefault;

const QUOTA_INDEX_JS: &str = include_str!("../../../contrib/orbit-quota-extension/index.js");
const QUOTA_ADAPTERS_JS: &str = include_str!("../../../contrib/orbit-quota-extension/adapters.js");
const GUARD_INDEX_JS: &str = include_str!("../../../contrib/orbit-guard-extension/index.js");
const GUARD_POLICY_JS: &str = include_str!("../../../contrib/orbit-guard-extension/policy.js");
const GUARD_APPROVALS_JS: &str =
    include_str!("../../../contrib/orbit-guard-extension/approvals.js");
const GUARD_NETWORK_JS: &str = include_str!("../../../contrib/orbit-guard-extension/network.js");
const GUARD_PLAIN_GIT_JS: &str =
    include_str!("../../../contrib/orbit-guard-extension/plain-git.js");
const GUARD_SANDBOX_JS: &str = include_str!("../../../contrib/orbit-guard-extension/sandbox.js");
const GUARD_SANDBOX_TOOL_JS: &str =
    include_str!("../../../contrib/orbit-guard-extension/sandbox-tool.js");
const GUARD_PACKAGE_JSON: &str =
    include_str!("../../../contrib/orbit-guard-extension/package.json");

/// A host has no sandbox yet. Without this, one that is itself a Mac with the
/// switch on would start a sandbox that Orbit does not show.
const REMOTE_SANDBOX_JS: &str = "export const createSandbox = () => ({ start() {}, prepare() {}, stop() {}, approve() {}, verdict: () => null });\n";

const GUARD_FILES: &[(&str, &str)] = &[
    ("index.js", GUARD_INDEX_JS),
    ("policy.js", GUARD_POLICY_JS),
    ("approvals.js", GUARD_APPROVALS_JS),
    ("network.js", GUARD_NETWORK_JS),
    ("plain-git.js", GUARD_PLAIN_GIT_JS),
    ("sandbox.js", GUARD_SANDBOX_JS),
    ("sandbox-tool.js", GUARD_SANDBOX_TOOL_JS),
];

/// The guard as it is written onto a remote host. `package.json` ships too:
/// it carries `"type": "module"`, without which Node loads `index.js` as
/// CommonJS and the guard fails to import.
const REMOTE_GUARD_FILES: [RemoteFile<'static>; 4] = [
    RemoteFile {
        name: "index.js",
        contents: GUARD_INDEX_JS,
    },
    RemoteFile {
        name: "policy.js",
        contents: GUARD_POLICY_JS,
    },
    RemoteFile {
        name: "sandbox-tool.js",
        contents: REMOTE_SANDBOX_JS,
    },
    RemoteFile {
        name: "package.json",
        contents: GUARD_PACKAGE_JSON,
    },
];
const SUGGESTIONS_INDEX_JS: &str =
    include_str!("../../../contrib/orbit-suggestions-extension/index.js");
const TITLE_INDEX_JS: &str = include_str!("../../../contrib/orbit-title-extension/index.js");
const TITLE_HELPERS_JS: &str = include_str!("../../../contrib/orbit-title-extension/title.js");
const WORKFLOW_INDEX_JS: &str = include_str!("../../../contrib/orbit-workflow-extension/index.js");
const WORKFLOW_POLICY_JS: &str =
    include_str!("../../../contrib/orbit-workflow-extension/policy.js");
const WORKFLOW_PACKAGE_JSON: &str =
    include_str!("../../../contrib/orbit-workflow-extension/package.json");

/// The workflow extension as it is written onto a remote host, so the
/// Plan / Build / Ask chip scopes a remote session the way it does a local
/// one. `package.json` ships for the same reason as the guard's.
const REMOTE_WORKFLOW_FILES: [RemoteFile<'static>; 3] = [
    RemoteFile {
        name: "index.js",
        contents: WORKFLOW_INDEX_JS,
    },
    RemoteFile {
        name: "policy.js",
        contents: WORKFLOW_POLICY_JS,
    },
    RemoteFile {
        name: "package.json",
        contents: WORKFLOW_PACKAGE_JSON,
    },
];

/// Guard and workflow stay in the launch script. The larger, versioned
/// bundle travels on stdin before the first RPC request.
const REMOTE_EXTENSIONS: [RemoteExtension<'static>; 1] = [RemoteExtension {
    dir: "remote-workflow",
    files: &REMOTE_WORKFLOW_FILES,
}];
const ACCOUNTS_INDEX_JS: &str = include_str!("../../../contrib/orbit-accounts-extension/index.js");
const ACCOUNTS_ALIASES_JS: &str =
    include_str!("../../../contrib/orbit-accounts-extension/aliases.js");
const SUBAGENTS_INDEX_JS: &str =
    include_str!("../../../contrib/orbit-subagents-extension/index.js");
const SUBAGENTS_AGENTS_JS: &str =
    include_str!("../../../contrib/orbit-subagents-extension/agents.js");
const SUBAGENTS_RUN_JS: &str = include_str!("../../../contrib/orbit-subagents-extension/run.js");
const SUBAGENTS_MODE_JS: &str = include_str!("../../../contrib/orbit-subagents-extension/mode.js");
const SUBAGENTS_RESOURCES_JS: &str =
    include_str!("../../../contrib/orbit-subagents-extension/resources.js");
const SUBAGENTS_LOG_JS: &str = include_str!("../../../contrib/orbit-subagents-extension/log.js");
const SUBAGENTS_BUILTINS_JSON: &str =
    include_str!("../../../contrib/orbit-subagents-extension/builtins.json");

/// The subagent extension's files. `builtins.json` ships beside the entry
/// because the extension reads it with `import.meta.url`, and Orbit embeds the
/// same file so Settings can show and reset the shipped definitions (D-X).
const SUBAGENTS_FILES: &[(&str, &str)] = &[
    ("index.js", SUBAGENTS_INDEX_JS),
    ("agents.js", SUBAGENTS_AGENTS_JS),
    ("run.js", SUBAGENTS_RUN_JS),
    ("mode.js", SUBAGENTS_MODE_JS),
    ("resources.js", SUBAGENTS_RESOURCES_JS),
    ("log.js", SUBAGENTS_LOG_JS),
    ("builtins.json", SUBAGENTS_BUILTINS_JSON),
];

const TITLE_FILES: &[(&str, &str)] = &[("index.js", TITLE_INDEX_JS), ("title.js", TITLE_HELPERS_JS)];
const QUOTA_FILES: &[(&str, &str)] = &[
    ("index.js", QUOTA_INDEX_JS),
    ("adapters.js", QUOTA_ADAPTERS_JS),
];

const REVIEW_FILES: &[(&str, &str)] = &[
    (
        "index.js",
        include_str!("../../../contrib/orbit-review-extension/index.js"),
    ),
    (
        "tools.js",
        include_str!("../../../contrib/orbit-review-extension/tools.js"),
    ),
    (
        "threads.js",
        include_str!("../../../contrib/orbit-review-extension/threads.js"),
    ),
];

const ASK_FILES: &[(&str, &str)] = &[(
    "index.js",
    include_str!("../../../contrib/orbit-ask-extension/index.js"),
)];

const FAST_MODE_FILES: &[(&str, &str)] = &[
    (
        "index.js",
        include_str!("../../../contrib/orbit-fast-mode-extension/index.js"),
    ),
    ("models.json", crate::fast_mode::MODELS_JSON),
];

const REMOTE_ENTRY: &[RemoteFile<'static>] = &[
    RemoteFile {
        name: "index.js",
        contents: include_str!("../../../contrib/orbit-remote-extension/index.mjs"),
    },
    RemoteFile {
        name: "package.json",
        contents: r#"{"type":"module"}"#,
    },
];

/// Only embedded sources cross SSH. The loader supplies ESM scope for all
/// subdirectories; agent definitions and settings come from the host.
fn remote_assets() -> anyhow::Result<(String, Vec<u8>)> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let files = &[
        ("title", TITLE_FILES),
        ("quota", QUOTA_FILES),
        ("subagents", SUBAGENTS_FILES),
        ("review", REVIEW_FILES),
        ("ask", ASK_FILES),
    ];
    let bytes = serde_json::to_vec(files)?;
    // A cache namespace, not a security check: the installer also compares
    // every byte if another launch has already published this version.
    let mut version = DefaultHasher::new();
    bytes.hash(&mut version);
    for file in REMOTE_ENTRY {
        file.contents.hash(&mut version);
    }
    Ok((format!("remote-bundle-v1-{:016x}", version.finish()), bytes))
}

fn remote_extensions(dir: &str) -> [RemoteExtension<'_>; 2] {
    [
        REMOTE_EXTENSIONS[0],
        RemoteExtension {
            dir,
            files: REMOTE_ENTRY,
        },
    ]
}

fn with_asset_install(dir: &str, len: usize, launch: &str) -> String {
    use orbit_rpc::remote::{node_on_path, shell_quote};
    let install = include_str!("../../../contrib/orbit-remote-extension/install.cjs");
    format!(
        "set -eu\n{}node -e {} \"$HOME/.orbit-pi/{dir}\" {len}\n{launch}",
        node_on_path(),
        shell_quote(install),
    )
}

/// The bundled extensions materialized on disk, kept for the process lifetime.
#[derive(Clone, Default)]
pub(crate) struct BundledExtensions {
    /// The quota bridge's `index.js`; `None` when it could not be written
    /// (quota then depends on the `quota.*` RPC, as before).
    quota: Option<PathBuf>,
    /// The guard's `index.js`; `None` when it could not be written (the app
    /// then runs unguarded and the access-mode chip is honest about it).
    guard: Option<PathBuf>,
    /// The auto-title extension's `index.js`; `None` when it could not be
    /// written (sessions then keep their first-message title).
    title: Option<PathBuf>,
    suggestions: Option<PathBuf>,
    /// (pi entry point, native helper) from the same bundled macOS component.
    computer_use: Option<(PathBuf, PathBuf)>,
    /// The workflow extension's `index.js`; `None` when it could not be
    /// written (sessions then run unscoped and the mode chip is honest).
    workflow: Option<PathBuf>,
    /// The subagent extension's `index.js`; `None` when it could not be
    /// written (the `subagent` tool is then absent, not broken).
    subagents: Option<PathBuf>,
    /// The accounts extension's `index.js`; `None` when it could not be
    /// written (only the Default account of each provider is then available).
    accounts: Option<PathBuf>,
    /// The review extension's `index.js`; `None` when it could not be written
    /// (the agent then has no review tools).
    review: Option<PathBuf>,
    /// The ask extension's `index.js`; `None` when it could not be written
    /// (the agent then asks in its reply).
    ask: Option<PathBuf>,
    /// The fast mode extension's `index.js`; `None` when it could not be written
    /// (the switch is then hidden).
    fast_mode: Option<PathBuf>,
}

impl BundledExtensions {
    /// A bundle whose computer-use helper counts as installed (tests only:
    /// nothing runs it, since tests never start a host).
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn with_computer_use_helper() -> Self {
        Self {
            computer_use: Some((PathBuf::from("index.js"), PathBuf::from("helper"))),
            ..Default::default()
        }
    }

    /// A bundle whose fast mode extension counts as installed.
    #[cfg(test)]
    pub(crate) fn with_fast_mode() -> Self {
        Self {
            fast_mode: Some(PathBuf::from("index.js")),
            ..Default::default()
        }
    }

    pub(crate) fn has_fast_mode(&self) -> bool {
        self.fast_mode.is_some()
    }

    /// Materialize the bundled extensions under `~/.orbit-pi/`. Best-effort:
    /// a filesystem failure degrades to no extension, never a blocked launch.
    pub(crate) fn install() -> Self {
        Self {
            quota: install_quota_bridge(),
            guard: install_guard(),
            title: install_title_extension(),
            suggestions: install_suggestions_extension(),
            computer_use: bundled_computer_use(),
            workflow: install_workflow_extension(),
            subagents: install_subagents_extension(),
            accounts: install_accounts_extension(),
            review: install_review_extension(),
            ask: install_ask_extension(),
            fast_mode: install_fast_mode_extension(),
        }
    }

    pub(crate) fn has_computer_use(&self) -> bool {
        self.computer_use.is_some()
    }

    /// The computer-use entry point as the guard compares it with pi's
    /// `sourceInfo.path`; `None` when it isn't loaded or isn't valid UTF-8,
    /// in which case the guard keeps asking.
    fn computer_use_entry(&self) -> Option<String> {
        let (entry, _) = self.computer_use.as_ref()?;
        entry
            .is_absolute()
            .then(|| entry.to_str().map(str::to_owned))
            .flatten()
    }

    /// The value of `ORBIT_REVIEW_EXTENSION`.
    fn review_extension_env(&self) -> &str {
        trusted_entry(&self.review)
    }

    /// The value of `ORBIT_ASK_EXTENSION`.
    fn ask_extension_env(&self) -> &str {
        trusted_entry(&self.ask)
    }

    pub(crate) fn computer_use_helper(&self) -> Option<&Path> {
        self.computer_use
            .as_ref()
            .map(|(_, helper)| helper.as_path())
    }

    /// The quota bridge's `index.js`; `None` when it could not be written.
    pub(crate) fn quota(&self) -> Option<&Path> {
        self.quota.as_deref()
    }

    /// The guard's `index.js`; `None` when it could not be written.
    pub(crate) fn guard(&self) -> Option<&Path> {
        self.guard.as_deref()
    }

    /// The workflow extension's `index.js`; `None` when it could not be written.
    pub(crate) fn workflow(&self) -> Option<&Path> {
        self.workflow.as_deref()
    }

    /// The two guardrail entry points as a JSON array for the spawn
    /// environment. Handed to each session as `ORBIT_BUNDLED_EXTENSIONS` so the
    /// subagent tool can forward them to a child (D-E).
    ///
    /// Only the guard, the workflow extension and the accounts extension: a
    /// child needs the parent's permissions, its Plan/Build/Ask scope, and the
    /// account providers its model may come from, and nothing else. Forwarding
    /// the quota, title and suggestions bridges would make every delegation
    /// fetch provider quota or spend a model call on a session title the user
    /// never sees.
    pub(crate) fn guardrails_json(&self) -> Option<String> {
        let guardrails: Vec<PathBuf> = [&self.guard, &self.workflow, &self.accounts]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        bundled_extensions_env(&guardrails)
    }

    /// Spawn a pi session process with every available bundled extension
    /// loaded. Every session spawn in the app goes through here.
    ///
    /// `apply_default` seeds the child's startup model from the user's
    /// default model (`~/.orbit-pi/session-defaults.json`). Pass `false` for
    /// a process that is about to *resume* a session — a resumed session
    /// keeps the model recorded in its file, never Orbit's default.
    ///
    /// `env` carries Orbit's MCP secret values, so Pi can expand the
    /// `${NAME}` references in `mcp.json` without the config ever holding a
    /// raw credential. It applies to this child only.
    ///
    /// `computer_socket` is the session's app-control relay socket
    /// (`ComputerUseHost`); with `None` the extension registers no app tools.
    pub(crate) fn spawn(
        &self,
        workspace: &Path,
        apply_default: bool,
        env: &[(String, String)],
        approve_project: bool,
        computer_socket: Option<&Path>,
    ) -> anyhow::Result<PiClient> {
        // A session switch or restart in a test must not start the developer's
        // own pi, which would run with their real home and sign-ins. A test
        // that needs an agent here names a scripted one in `PI_BIN`.
        if cfg!(test) && std::env::var_os(orbit_rpc::PI_BIN_ENV).is_none() {
            anyhow::bail!("tests do not start the installed pi");
        }
        // A `pi update` can restore the pristine RPC bundle while Orbit is
        // running; re-check before every spawn so a session switch or Runtime
        // restart still gets custom UI, quota, and auth. The unchanged fast
        // path is a stat, so this costs nothing in the common case.
        crate::rpc_patches::apply_on_launch();
        let mut args = if apply_default {
            SessionDefault::load().cli_args()
        } else {
            Vec::new()
        };
        if let Some((entry, _)) = &self.computer_use {
            args.push("--skill".into());
            args.push(
                entry
                    .with_file_name("SKILL.md")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        let extensions = self.extension_paths();
        let bundled = self.guardrails_json();
        // The extension sees names only, never values: cross-workspace
        // children must remove exactly the secrets their parent received,
        // including hand-written store keys without an MCP_ prefix.
        let mcp_secret_names =
            serde_json::to_string(&env.iter().map(|(name, _)| name).collect::<Vec<_>>())?;
        let mut env_refs: Vec<(&str, &str)> = env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        env_refs.push(("ORBIT_MCP_SECRET_NAMES", mcp_secret_names.as_str()));
        env_refs.push((
            "ORBIT_PROJECT_TRUST",
            if approve_project { "1" } else { "0" },
        ));
        // A child session does not inherit extensions implicitly: the subagent
        // tool reads this list and passes each path on as `--extension`.
        if let Some(bundled) = bundled.as_deref() {
            env_refs.push(("ORBIT_BUNDLED_EXTENSIONS", bundled));
        }
        // The guard skips its own prompt for `computer_use` only when the tool
        // was registered from exactly this entry point: the tool asks itself.
        let computer_use_entry = self.computer_use_entry();
        if let Some(entry) = computer_use_entry.as_deref() {
            env_refs.push(("ORBIT_COMPUTER_USE_EXTENSION", entry));
        }
        // The guard and the workflow extension trust the review and question
        // tools only when registered from exactly these entry points.
        // Always set, so a value inherited from Orbit's own environment
        // never reaches pi.
        env_refs.push(("ORBIT_REVIEW_EXTENSION", self.review_extension_env()));
        env_refs.push(("ORBIT_ASK_EXTENSION", self.ask_extension_env()));
        // The folder a parent session was held to, and what it was allowed.
        // This is nobody's child.
        env_refs.push(("ORBIT_SANDBOX_ROOT", ""));
        env_refs.push(("ORBIT_SANDBOX_ALLOW", ""));
        // The relay socket only means something beside the extension that
        // reads it, and only as an absolute, UTF-8 path.
        let computer_socket = computer_socket
            .filter(|_| self.computer_use.is_some())
            .filter(|path| path.is_absolute())
            .and_then(Path::to_str);
        if let Some(socket) = computer_socket {
            env_refs.push(("ORBIT_COMPUTER_USE_SOCKET", socket));
        }
        PiClient::spawn_with_extensions_and_env_and_args(
            workspace,
            None,
            &extensions,
            &env_refs,
            &args,
            approve_project,
        )
    }

    /// Spawn an agent-only pi session on a remote host over SSH. The launch
    /// script installs the access guard and the workflow extension on the
    /// host and pins its access mode to supervised before it execs pi (see
    /// `orbit_rpc::remote`). `workflow` (a wire id) is the mode the session
    /// starts in, until Orbit records one in the host's store; `None` leaves
    /// it to the session's own record (a resume).
    ///
    /// Fails closed: when the guard could not be materialized locally, the
    /// bundled copy is suspect too, so no remote session starts unguarded.
    pub(crate) fn spawn_remote(
        &self,
        target: &RemoteTarget,
        password: Option<&str>,
        workflow: Option<&str>,
        approve_project: bool,
    ) -> anyhow::Result<PiClient> {
        if self.guard.is_none() {
            anyhow::bail!(
                "Orbit's access guard is unavailable; refusing to start a remote session without it"
            );
        }
        // With a password, ssh answers its one prompt through the askpass
        // helper; without one it never asks (keys and the agent only).
        let askpass = match password {
            Some(_) => Some(crate::remote_hosts::askpass_path()?),
            None => None,
        };
        let password = askpass
            .as_deref()
            .zip(password)
            .map(|(askpass, secret)| orbit_rpc::remote::SshPassword { askpass, secret });
        // A resume carries no workflow mode: the session's own record decides.
        let mut env = vec![
            ("ORBIT_MCP_SECRET_NAMES", "[]"),
            (
                "ORBIT_PROJECT_TRUST",
                if approve_project { "1" } else { "0" },
            ),
        ];
        if let Some(mode) = workflow {
            env.insert(0, ("ORBIT_WORKFLOW_MODE", mode));
        }
        let (dir, assets) = remote_assets()?;
        let launch = RemoteLaunch {
            guard: &REMOTE_GUARD_FILES,
            extensions: &remote_extensions(&dir),
            env: &env,
            approve_project,
        };
        let script = orbit_rpc::remote::launch_script(target, &launch)?;
        let script = with_asset_install(&dir, assets.len(), &script);
        PiClient::spawn_remote_with_script("ssh", target, &script, password, assets)
    }

    /// Start a durable agent owned by the host's supervisor, then attach an
    /// SSH bridge. The bridge's exit does not stop the agent.
    #[allow(clippy::too_many_arguments)]
    ///
    /// Experimental integration: the caller provides a matching supervisor
    /// binary through ORBIT_SUPERVISOR_BINARY. No direct-SSH fallback happens
    /// here; missing binaries or an unavailable supervisor are errors.
    pub(crate) fn spawn_remote_supervised(
        &self,
        host: &crate::remote_hosts::RemoteHost,
        target: &RemoteTarget,
        password: Option<&str>,
        workflow: Option<&str>,
        approve_project: bool,
        run_id: &str,
        last_seq: u64,
        start: bool,
    ) -> anyhow::Result<PiClient> {
        if self.guard.is_none() {
            anyhow::bail!(
                "Orbit's access guard is unavailable; refusing to start a remote session without it"
            );
        }
        let askpass = match password {
            Some(_) => Some(crate::remote_hosts::askpass_path()?),
            None => None,
        };
        let password_for_start = askpass
            .as_deref()
            .zip(password)
            .map(|(askpass, secret)| orbit_rpc::remote::SshPassword { askpass, secret });
        let mut env = vec![
            ("ORBIT_MCP_SECRET_NAMES", "[]"),
            (
                "ORBIT_PROJECT_TRUST",
                if approve_project { "1" } else { "0" },
            ),
        ];
        if let Some(mode) = workflow {
            env.insert(0, ("ORBIT_WORKFLOW_MODE", mode));
        }
        // A new run needs the supervisor installed and launched first: two
        // SSH round trips that may take as long as the host is slow. They run
        // on a thread of their own, never on the caller's (the UI) thread;
        // the bridge opens at once and waits on the host for the run's socket.
        let start_steps = match start {
            true => {
                // Fail at once, not from the start thread, when no helper is set.
                if std::env::var_os("ORBIT_SUPERVISOR_BINARY").is_none() {
                    anyhow::bail!("ORBIT_SUPERVISOR_BINARY is not set");
                }
                let (dir, assets) = remote_assets()?;
                let launch = RemoteLaunch {
                    guard: &REMOTE_GUARD_FILES,
                    extensions: &remote_extensions(&dir),
                    env: &env,
                    approve_project,
                };
                let script = orbit_rpc::remote::supervisor_launch_script(target, &launch, run_id)?;
                Some((with_asset_install(&dir, assets.len(), &script), assets))
            }
            false => None,
        };
        let script = orbit_rpc::remote::supervisor_bridge_script(run_id, start)?;
        let args = orbit_rpc::remote::ssh_args(target, &script, password.is_some());
        let attach = orbit_rpc::client::SupervisorAttach {
            run_id: run_id.to_owned(),
            workspace: std::path::PathBuf::from(&target.dir),
            trust: approve_project,
            last_seq,
        };
        let client =
            PiClient::spawn_supervised_with_bin_and_password("ssh", &args, attach, password_for_start)?;
        if let Some((script, assets)) = start_steps {
            let failure = client
                .start_failure()
                .ok_or_else(|| anyhow::anyhow!("not a supervised transport"))?;
            let host = host.clone();
            let target = target.clone();
            let password = password.map(str::to_owned);
            std::thread::Builder::new()
                .name("orbit-supervisor-start".into())
                .spawn(move || {
                    let outcome = crate::remote_hosts::supervisor_binary_from_env()
                        .and_then(|binary| {
                            crate::remote_hosts::install_supervisor(
                                &host,
                                password.as_deref(),
                                &binary,
                            )
                            .map_err(|failure| format!("{failure:?}"))
                        })
                        .and_then(|()| {
                            crate::remote_hosts::run_script_output(
                                &target,
                                &script,
                                password.as_deref(),
                                "",
                                Some(&assets),
                            )
                            .map(drop)
                            .map_err(|failure| format!("{failure:?}"))
                        });
                    if let Err(error) = outcome {
                        failure.fail(error);
                    }
                })?;
        }
        Ok(client)
    }

    /// The installed bundled extension entry points, in load order.
    fn extension_paths(&self) -> Vec<PathBuf> {
        [
            &self.quota,
            &self.guard,
            &self.title,
            &self.suggestions,
            &self.workflow,
            &self.subagents,
            &self.accounts,
            &self.review,
            &self.ask,
            &self.fast_mode,
        ]
        .into_iter()
        .flatten()
        .chain(self.computer_use.iter().map(|(entry, _)| entry))
        .cloned()
        .collect()
    }
}

/// Write a multi-file extension into its own `<home>/.orbit-pi/<slug>/`
/// directory and return the entry file. `None` on any filesystem failure.
fn install_extension(home: &Path, slug: &str, files: &[(&str, &str)]) -> Option<PathBuf> {
    let dir = home.join(".orbit-pi").join(slug);
    fs::create_dir_all(&dir).ok()?;
    let mut entry = None;
    for (name, contents) in files {
        write_if_changed(&dir.join(name), contents).ok()?;
        if *name == "index.js" {
            entry = Some(dir.join(name));
        }
    }
    entry
}

fn bundled_computer_use() -> Option<(PathBuf, PathBuf)> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let dev_helpers = cfg!(debug_assertions).then(|| Path::new(env!("OUT_DIR")).join("Helpers"));
    computer_use_for_exe(&std::env::current_exe().ok()?, dev_helpers.as_deref())
}

fn computer_use_for_exe(exe: &Path, dev_helpers: Option<&Path>) -> Option<(PathBuf, PathBuf)> {
    let dir = exe.parent()?;
    // Even a debug .app must use its own nested code. An incomplete app
    // must not fall through to a different build or a standalone install.
    let helpers = if dir.ends_with("Contents/MacOS") {
        dir.parent()?.join("Helpers")
    } else {
        dev_helpers?.to_owned()
    };
    let contents = helpers.join("Orbit Computer Use.app/Contents");
    let resources = contents.join("Resources");
    let entry = resources.join("index.js");
    let helper = contents.join("MacOS/orbit-computer-use");
    (helper.is_file()
        && entry.is_file()
        && resources.join("SKILL.md").is_file()
        && resources.join("package.json").is_file())
    .then_some((entry, helper))
}

fn install_quota_bridge() -> Option<PathBuf> {
    install_extension(&home_dir()?, "quota-extension", QUOTA_FILES)
}

/// No `package.json` here, unlike on a host: with one, Node loads the files
/// itself and the sandbox cannot import pi's own package.
fn install_guard() -> Option<PathBuf> {
    install_extension(&home_dir()?, "guard-extension", GUARD_FILES)
}

fn install_accounts_extension() -> Option<PathBuf> {
    install_extension(
        &home_dir()?,
        "accounts-extension",
        &[
            ("index.js", ACCOUNTS_INDEX_JS),
            ("aliases.js", ACCOUNTS_ALIASES_JS),
        ],
    )
}

fn install_title_extension() -> Option<PathBuf> {
    install_extension(&home_dir()?, "title-extension", TITLE_FILES)
}

fn install_suggestions_extension() -> Option<PathBuf> {
    install_extension(
        &home_dir()?,
        "suggestions-extension",
        &[("index.js", SUGGESTIONS_INDEX_JS)],
    )
}

fn install_subagents_extension() -> Option<PathBuf> {
    install_extension(&home_dir()?, "subagents-extension", SUBAGENTS_FILES)
}

fn install_review_extension() -> Option<PathBuf> {
    install_extension(&home_dir()?, "review-extension", REVIEW_FILES)
}

fn install_ask_extension() -> Option<PathBuf> {
    install_extension(&home_dir()?, "ask-extension", ASK_FILES)
}

/// An installed entry point as the guard and workflow extensions compare it
/// with pi's `sourceInfo.path`, or `""`, which proves no tool.
fn trusted_entry(entry: &Option<PathBuf>) -> &str {
    entry
        .as_deref()
        .filter(|entry| entry.is_absolute())
        .and_then(Path::to_str)
        .unwrap_or("")
}

fn install_fast_mode_extension() -> Option<PathBuf> {
    install_extension(&home_dir()?, "fast-mode-extension", FAST_MODE_FILES)
}

fn install_workflow_extension() -> Option<PathBuf> {
    install_extension(
        &home_dir()?,
        "workflow-extension",
        &[
            ("index.js", WORKFLOW_INDEX_JS),
            ("policy.js", WORKFLOW_POLICY_JS),
        ],
    )
}

fn home_dir() -> Option<PathBuf> {
    crate::platform::home_dir_opt()
}

/// The installed entry points as a JSON array for `ORBIT_BUNDLED_EXTENSIONS`.
/// `None` when nothing installed — the variable is then simply absent, which
/// the subagent tool treats the same as an empty list.
fn bundled_extensions_env(paths: &[PathBuf]) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let strings: Vec<String> = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    serde_json::to_string(&strings).ok()
}

/// Write only when the bytes differ, so relaunches don't churn mtimes (and a
/// running pi process is never surprised mid-session).
fn write_if_changed(path: &Path, contents: &str) -> std::io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|current| current == contents) {
        return Ok(());
    }
    fs::write(path, contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir() -> PathBuf {
        // Parallel tests: a counter keeps two dirs made in one nanosecond apart.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let unique = format!(
            "orbit-extensions-test-{}-{n}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_only_when_contents_change() {
        let dir = scratch_dir();
        let path = dir.join("index.js");
        write_if_changed(&path, "one").unwrap();
        let first = fs::metadata(&path).unwrap().modified().unwrap();
        write_if_changed(&path, "one").unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), first);
        write_if_changed(&path, "two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn installs_both_files_and_returns_the_entry() {
        let dir = scratch_dir();
        let entry = install_extension(
            &dir,
            "demo-extension",
            &[("index.js", "// entry"), ("helper.js", "// helper")],
        )
        .expect("install writes files");
        assert!(entry.ends_with("demo-extension/index.js"));
        assert!(entry.exists());
        assert!(entry.with_file_name("helper.js").exists());
        // A directory named without an `index.js` yields no entry point.
        assert!(install_extension(&dir, "no-entry", &[("other.js", "x")]).is_none());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn subagents_extension_ships_every_file_it_imports() {
        // The entry imports five siblings and reads `builtins.json` beside
        // itself; every one of them must be in the embedded set, or a child
        // would fail to load the guardrail extension at all.
        for name in [
            "agents.js",
            "run.js",
            "mode.js",
            "resources.js",
            "builtins.json",
        ] {
            assert!(
                SUBAGENTS_FILES.iter().any(|(file, _)| *file == name),
                "{name} is installed next to index.js"
            );
        }
        assert!(SUBAGENTS_INDEX_JS.contains("./agents.js"));
        assert!(SUBAGENTS_INDEX_JS.contains("./run.js"));
        assert!(SUBAGENTS_INDEX_JS.contains("./mode.js"));
        assert!(SUBAGENTS_INDEX_JS.contains("./resources.js"));
        assert!(SUBAGENTS_AGENTS_JS.contains("./builtins.json"));

        // The tool name and the details version are the contract the card
        // parses; renaming either is a protocol change.
        assert!(SUBAGENTS_INDEX_JS.contains("\"subagent\""));
        assert!(SUBAGENTS_RUN_JS.contains("subagent/1"));
        // The child is a json-mode process with no session to clean up.
        assert!(SUBAGENTS_RUN_JS.contains("\"--mode\", \"json\""));
        assert!(SUBAGENTS_RUN_JS.contains("--no-session"));
        assert!(SUBAGENTS_RUN_JS.contains("--append-system-prompt"));
    }

    #[test]
    fn the_review_extension_ships_every_file_it_imports() {
        // Follow the relative imports from the entry through the shipped set.
        for (file, contents) in REVIEW_FILES {
            for import in contents.split("from \"./").skip(1) {
                let name = import.split('"').next().unwrap();
                assert!(
                    REVIEW_FILES.iter().any(|(shipped, _)| *shipped == name),
                    "{file} imports {name}, which is not shipped"
                );
            }
        }
        let dir = scratch_dir();
        let entry = install_extension(&dir, "review-extension", REVIEW_FILES)
            .expect("review extension installs");
        assert!(entry.ends_with("review-extension/index.js"));
        for name in ["tools.js", "threads.js"] {
            assert!(entry.with_file_name(name).exists(), "{name} is installed");
        }
        fs::remove_dir_all(&dir).ok();

        // Loaded locally and shipped to SSH hosts, never forwarded to a child.
        let extensions = BundledExtensions {
            review: Some(entry.clone()),
            ..Default::default()
        };
        assert_eq!(extensions.extension_paths(), vec![entry]);
        assert!(extensions.guardrails_json().is_none());
        let (_, assets) = remote_assets().unwrap();
        let assets: serde_json::Value = serde_json::from_slice(&assets).unwrap();
        assert!(assets
            .as_array()
            .unwrap()
            .iter()
            .any(|extension| extension[0] == "review"));
    }

    #[test]
    fn the_ask_extension_reaches_sessions_but_not_subagents() {
        let dir = scratch_dir();
        let entry =
            install_extension(&dir, "ask-extension", ASK_FILES).expect("ask extension installs");
        fs::remove_dir_all(&dir).ok();
        let extensions = BundledExtensions {
            ask: Some(entry.clone()),
            ..Default::default()
        };
        assert_eq!(Some(extensions.ask_extension_env()), entry.to_str());
        assert_eq!(extensions.extension_paths(), vec![entry]);
        assert!(extensions.guardrails_json().is_none());
        // Never left as Orbit inherited it, nor relative: pi reports full paths.
        assert_eq!(BundledExtensions::default().ask_extension_env(), "");
        let relative = BundledExtensions {
            ask: Some("ask-extension/index.js".into()),
            ..Default::default()
        };
        assert_eq!(relative.ask_extension_env(), "");
        let (_, assets) = remote_assets().unwrap();
        let assets: serde_json::Value = serde_json::from_slice(&assets).unwrap();
        assert!(assets
            .as_array()
            .unwrap()
            .iter()
            .any(|extension| extension[0] == "ask"));
    }

    #[test]
    fn the_ask_extension_registers_a_tool_the_panel_answers() {
        let (_, source) = ASK_FILES[0];
        let name = source
            .split("ASK_TOOL = \"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap();
        assert!(crate::ask::is_ask_tool(name));
    }

    #[test]
    fn accounts_extension_ships_its_entry_and_helpers() {
        assert!(ACCOUNTS_INDEX_JS.contains("./aliases.js"));
        assert!(ACCOUNTS_INDEX_JS.contains("builtinProviders"));
        assert!(ACCOUNTS_INDEX_JS.contains("accounts.json"));
        assert!(ACCOUNTS_ALIASES_JS.contains("export function aliasProvider"));
        let dir = scratch_dir();
        let entry = install_extension(
            &dir,
            "accounts-extension",
            &[
                ("index.js", ACCOUNTS_INDEX_JS),
                ("aliases.js", ACCOUNTS_ALIASES_JS),
            ],
        )
        .expect("accounts extension installs");
        assert!(entry.ends_with("accounts-extension/index.js"));
        assert!(entry.with_file_name("aliases.js").exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn installs_the_subagents_extension_and_returns_its_entry() {
        let dir = scratch_dir();
        let entry = install_extension(&dir, "subagents-extension", SUBAGENTS_FILES)
            .expect("install writes files");
        assert!(entry.ends_with("subagents-extension/index.js"));
        assert!(entry.exists());
        for name in [
            "agents.js",
            "run.js",
            "mode.js",
            "resources.js",
            "builtins.json",
        ] {
            assert!(entry.with_file_name(name).exists(), "{name} is installed");
        }
        // The shipped builtins must parse as JSON: the page embeds this file.
        let builtins: serde_json::Value =
            serde_json::from_str(SUBAGENTS_BUILTINS_JSON).expect("builtins.json is valid JSON");
        let agents = builtins["agents"].as_array().expect("agents array");
        assert_eq!(agents.len(), 3);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn computer_use_follows_the_running_bundle_and_never_falls_back_if_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Moved and renamed.app/Contents");
        let exe = app.join("MacOS/orbit-pi");
        let dev = dir.path().join("dev/Helpers");
        for helpers in [&dev, &app.join("Helpers")] {
            let contents = helpers.join("Orbit Computer Use.app/Contents");
            for file in [
                "Resources/index.js",
                "Resources/package.json",
                "Resources/SKILL.md",
                "MacOS/orbit-computer-use",
            ] {
                let path = contents.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
        }
        let (entry, helper) = computer_use_for_exe(&exe, Some(&dev)).unwrap();
        assert!(entry.starts_with(&app) && helper.starts_with(&app));
        fs::remove_file(entry.with_file_name("SKILL.md")).unwrap();
        assert!(computer_use_for_exe(&exe, Some(&dev)).is_none());
        let bare = dir.path().join("debug/orbit-pi");
        assert!(computer_use_for_exe(&bare, Some(&dev))
            .unwrap()
            .1
            .starts_with(dev));
        assert!(computer_use_for_exe(&bare, None).is_none());
    }

    #[test]
    fn computer_use_is_loaded_locally_but_not_forwarded() {
        let entry = PathBuf::from("orbit-computer-use/index.js");
        let extensions = BundledExtensions {
            computer_use: Some((entry.clone(), PathBuf::from("helper"))),
            ..Default::default()
        };
        assert_eq!(extensions.extension_paths(), vec![entry]);
        assert!(extensions.guardrails_json().is_none());
        // A relative entry can't be matched against pi's provenance: no exemption.
        assert!(extensions.computer_use_entry().is_none());
        let absolute =
            std::env::temp_dir().join("Orbit Computer Use.app/Contents/Resources/index.js");
        let extensions = BundledExtensions {
            computer_use: Some((absolute.clone(), PathBuf::from("helper"))),
            ..Default::default()
        };
        assert_eq!(
            extensions.computer_use_entry().as_deref(),
            absolute.to_str()
        );
        assert!(REMOTE_EXTENSIONS
            .iter()
            .all(|e| !e.dir.contains("computer")));
    }

    #[test]
    fn the_review_extension_variable_never_keeps_an_inherited_value() {
        let entry = std::env::temp_dir().join("review-extension/index.js");
        let extensions = BundledExtensions {
            review: Some(entry.clone()),
            ..Default::default()
        };
        assert_eq!(Some(extensions.review_extension_env()), entry.to_str());
        assert_eq!(BundledExtensions::default().review_extension_env(), "");
        // A relative entry can't be matched against pi's provenance.
        let extensions = BundledExtensions {
            review: Some("review-extension/index.js".into()),
            ..Default::default()
        };
        assert_eq!(extensions.review_extension_env(), "");
    }

    #[test]
    fn the_spawn_env_lists_only_the_guardrail_extensions() {
        let extensions = BundledExtensions {
            guard: Some("/home/u/.orbit-pi/guard-extension/index.js".into()),
            workflow: Some("/home/u/.orbit-pi/workflow-extension/index.js".into()),
            review: Some("/home/u/.orbit-pi/review-extension/index.js".into()),
            ..Default::default()
        };
        let json = extensions.guardrails_json().expect("non-empty list");
        let parsed: Vec<String> = serde_json::from_str(&json).expect("json array");
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].ends_with("guard-extension/index.js"));
        assert!(parsed[1].ends_with("workflow-extension/index.js"));
        assert!(bundled_extensions_env(&[]).is_none());
    }

    #[test]
    fn title_extension_ships_its_entry_and_helpers() {
        // The embedded sources are real JS entry points, and the entry's
        // sibling `title.js` import resolves next to it.
        assert!(TITLE_INDEX_JS.contains("agent_settled"));
        assert!(TITLE_INDEX_JS.contains("./title.js"));
        assert!(TITLE_HELPERS_JS.contains("buildTitlePrompt"));
        // The automatic pass decides from the session's *name*, not from how
        // many prompts it holds: a resumed untitled session, or one whose first
        // run took a steering message, still gets a title (see CHANGELOG).
        assert!(!TITLE_INDEX_JS.contains("userCount !== 1"));
        assert!(TITLE_INDEX_JS.contains("MAX_ASK_ATTEMPTS"));
        let dir = scratch_dir();
        let entry = install_extension(
            &dir,
            "title-extension",
            &[("index.js", TITLE_INDEX_JS), ("title.js", TITLE_HELPERS_JS)],
        )
        .expect("title extension installs");
        assert!(entry.ends_with("title-extension/index.js"));
        assert!(entry.with_file_name("title.js").exists());
        fs::remove_dir_all(&dir).ok();
    }

    /// The guard fails to load, and so guards nothing, without a file it
    /// imports.
    #[test]
    fn every_file_the_guard_imports_ships_with_it() {
        fn imports(source: &str) -> impl Iterator<Item = &str> {
            source
                .split("from \"./")
                .skip(1)
                .map(|rest| rest.split('"').next().unwrap())
        }
        for (name, source) in GUARD_FILES {
            for import in imports(source) {
                assert!(
                    GUARD_FILES.iter().any(|(file, _)| *file == import),
                    "{name} imports {import}"
                );
            }
        }
        for file in &REMOTE_GUARD_FILES {
            for import in imports(file.contents) {
                assert!(
                    REMOTE_GUARD_FILES.iter().any(|other| other.name == import),
                    "{} imports {import} on a host",
                    file.name
                );
            }
        }
        // The stand-in answers everything the guard asks of the real one.
        for call in GUARD_INDEX_JS.split("sandbox.").skip(1) {
            let name = call.split('(').next().unwrap();
            if name.chars().all(|c| c.is_ascii_lowercase()) {
                assert!(REMOTE_SANDBOX_JS.contains(name), "{name}");
            }
        }
        assert!(!GUARD_FILES.iter().any(|(file, _)| *file == "package.json"));
    }

    /// The launch script travels as one argument of the remote login shell's
    /// `-c`, and Linux caps a single argument at 128 KiB (`MAX_ARG_STRLEN`).
    /// Keep the shipped guard and workflow extension well under it.
    #[test]
    fn the_remote_launch_fits_in_one_shell_argument() {
        let target = RemoteTarget {
            host: "vps".into(),
            port: None,
            dir: "/srv/app".into(),
        };
        let env = [("ORBIT_WORKFLOW_MODE", "plan")];
        let (dir, assets) = remote_assets().unwrap();
        let launch = RemoteLaunch {
            guard: &REMOTE_GUARD_FILES,
            extensions: &remote_extensions(&dir),
            env: &env,
            approve_project: false,
        };
        for script in [
            orbit_rpc::remote::launch_script(&target, &launch).unwrap(),
            orbit_rpc::remote::supervisor_launch_script(&target, &launch, "test").unwrap(),
        ] {
            let script = with_asset_install(&dir, assets.len(), &script);
            assert!(
                script.len() < 96 * 1024,
                "launch script is {} bytes",
                script.len()
            );
            assert!(script.contains("remote-workflow/index.js"));
            assert!(script.contains(&format!("{dir}/index.js")));
            assert!(!script.contains(QUOTA_ADAPTERS_JS));
            assert!(!script.contains(SUBAGENTS_RUN_JS));
            assert!(!script.contains(TITLE_HELPERS_JS));
        }
        assert!(WORKFLOW_PACKAGE_JSON.contains("\"type\": \"module\""));
    }

    #[test]
    #[ignore = "requires ORBIT_TEST_SSH_HOST, ORBIT_TEST_SSH_DIR and ORBIT_SUPERVISOR_BINARY"]
    fn live_supervised_agent_survives_the_ssh_bridge_and_stops_on_request() {
        use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

        let host = crate::remote_hosts::RemoteHost {
            name: "supervised-test".into(),
            ssh: std::env::var("ORBIT_TEST_SSH_HOST").unwrap(),
            user: None,
            port: None,
            dir: std::env::var("ORBIT_TEST_SSH_DIR").unwrap(),
            enabled: true,
            local_dir: None,
        };
        let target = host.target().unwrap();
        use orbit_rpc::remote::{self, shell_quote};
        use std::process::Command;
        // Install guard, settings, run files and helper only in a newly
        // allocated private test home, never in the login account's home.
        assert!(target.dir.starts_with("/tmp/orbit-opi"));
        let home = shell_quote(&format!("{}/home", target.dir));
        let args = |script: &str| {
            let isolated = format!(
                "set -eu\nexport PATH=\"$HOME/.pi/agent/bin:$HOME/.local/share/pi-node/current/bin:$PATH\"\nexport HOME={home}\nexport PI_CODING_AGENT_DIR=\"$HOME/.pi/agent\"\n{script}"
            );
            remote::ssh_args(&target, &isolated, false)
        };
        let binary =
            std::fs::File::open(std::env::var_os("ORBIT_SUPERVISOR_BINARY").unwrap()).unwrap();
        assert!(Command::new("ssh")
            .args(args(&format!(
                "mkdir -m 700 -- {home}\n{}",
                remote::supervisor_install_script()
            )))
            .stdin(binary)
            .status()
            .unwrap()
            .success());
        // A real blocking RPC request without a model, tool call or provider
        // credentials. The test answers only by cancelling after recovery.
        let question = RemoteExtension {
            dir: "test-question",
            files: &[
                RemoteFile {
                    name: "package.json",
                    contents: r#"{"type":"module"}"#,
                },
                RemoteFile {
                    name: "index.js",
                    contents: r#"
export default function (pi) {
  pi.on("session_start", (_, ctx) => {
    setTimeout(async () => {
      const answer = await ctx.ui.select("Recovery check", ["Do nothing"]);
      ctx.ui.notify(answer === undefined ? "Cancelled" : "Answered");
    }, 250);
  });
}
"#,
                },
            ],
        };
        let launch = RemoteLaunch {
            guard: &REMOTE_GUARD_FILES,
            extensions: &[REMOTE_EXTENSIONS[0], question],
            env: &[
                ("ORBIT_PROJECT_TRUST", "0"),
                ("ORBIT_MCP_SECRET_NAMES", "[]"),
            ],
            approve_project: false,
        };
        let run_id = format!(
            "live-{}-{:x}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        assert!(Command::new("ssh")
            .args(args(
                &remote::supervisor_launch_script(&target, &launch, &run_id).unwrap()
            ))
            .status()
            .unwrap()
            .success());
        let bridge = || {
            PiClient::spawn_supervised_with_bin(
                "ssh",
                &args(&remote::supervisor_bridge_script(&run_id, false).unwrap()),
                orbit_rpc::client::SupervisorAttach {
                    run_id: run_id.clone(),
                    workspace: target.dir.clone().into(),
                    trust: false,
                    last_seq: 0,
                },
            )
            .unwrap()
        };
        let client = bridge();
        let response = client
            .send_blocking(orbit_rpc::CommandBody::GetState, Duration::from_secs(20))
            .unwrap();
        assert!(matches!(
            response,
            orbit_rpc::Event::Response { success: true, .. }
        ));
        let first = client.supervisor_state().unwrap().session_id.unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let request = loop {
            if let orbit_rpc::Event::ExtensionUiRequest { id, value, .. } = client
                .events()
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                if value["title"] == "Recovery check" {
                    break id;
                }
            }
        };
        drop(client);
        std::thread::sleep(Duration::from_secs(4));
        let client = bridge();
        let recovered = client
            .recover_supervised(Some(&first), &false.into())
            .unwrap();
        assert_eq!(recovered.state["sessionId"], first);
        assert!(recovered.messages["messages"].is_array());
        assert_eq!(recovered.turn["requests"].as_array().unwrap().len(), 1);
        assert_eq!(recovered.turn["requests"][0]["id"], request);
        client.cancel_dialog(&request).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let orbit_rpc::Event::ExtensionUiRequest { method, value, .. } = client
                .events()
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                if method == "notify" && value["message"] == "Cancelled" {
                    break;
                }
            }
        }
        client.stop_supervised().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut exited = false;
        while Instant::now() < deadline {
            if let Ok(event) = client.events().recv_timeout(Duration::from_secs(1)) {
                if matches!(event, orbit_rpc::Event::ProcessExited) {
                    exited = true;
                    break;
                }
            }
        }
        assert!(exited, "supervisor did not confirm the child exited");

        assert!(Command::new("ssh")
            .args(args(&format!(
                "test ! -S \"$HOME/.orbit-pi/runs/{run_id}/supervisor.sock\""
            )))
            .status()
            .unwrap()
            .success());
    }
}
