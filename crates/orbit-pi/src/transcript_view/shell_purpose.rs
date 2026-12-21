//! Prefer a supplied purpose; otherwise describe only a recognized invocation.

pub(super) fn caption(tool: &super::ToolCall) -> Option<String> {
    let command = super::tool_command(tool)?;
    let args = tool.args.as_ref()?;
    for key in ["description", "reason"] {
        if let Some(text) = args
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(super::snippet(text, super::HEADER_PREVIEW_CAP));
        }
    }
    infer(command)
}

fn infer(command: &str) -> Option<String> {
    // Match the entire invocation. Never strip shell syntax, wrappers or unknown flags.
    if command.contains(['\r', '\n']) || command.len() > super::HEADER_PREVIEW_CAP {
        return None;
    }
    let words: Vec<_> = command
        .split([' ', '\t'])
        .filter(|s| !s.is_empty())
        .collect();
    let cargo_options = |args: &[&str]| match args {
        [] | ["--workspace" | "--all-targets" | "--lib" | "--quiet" | "-q"] => true,
        ["-p" | "--package", name] => {
            !name.starts_with('-')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        }
        _ => false,
    };
    Some(match words.as_slice() {
        ["git", "status"] | ["git", "status", "-s" | "-sb" | "--short" | "--porcelain"] => {
            tr!("transcript.shell_git_status")
        }
        ["git", "log", flags @ ..] => {
            let flags = flags.strip_prefix(&["--oneline"]).unwrap_or(flags);
            let count = |n: &str| !n.starts_with('+') && n.parse::<std::num::NonZeroU32>().is_ok();
            match flags {
                [] => (),
                [n] if n.strip_prefix('-').is_some_and(count) => (),
                ["-n", n] if count(n) => (),
                _ => return None,
            }
            tr!("transcript.shell_git_log")
        }
        ["git", "diff", flags @ ..] => {
            if !flags.iter().all(|f| {
                matches!(
                    *f,
                    "--cached" | "--staged" | "--stat" | "--name-only" | "--name-status" | "HEAD"
                )
            }) {
                return None;
            }
            tr!("transcript.shell_git_diff")
        }
        ["npm", "ls" | "list", "-g" | "--global"]
        | ["npm", "ls" | "list", "-g" | "--global", "--depth=0"]
        | ["npm", "ls" | "list", "-g" | "--global", "--depth=0", "2>/dev/null"] => {
            tr!("transcript.shell_npm_global")
        }
        ["cargo", "test", args @ ..] if cargo_options(args) => tr!("transcript.shell_cargo_test"),
        ["cargo", "check", args @ ..] if cargo_options(args) => tr!("transcript.shell_cargo_check"),
        ["ls"] | ["ls", "-l" | "-a" | "-la" | "-al" | "-lh" | "-lah" | "-alh"] => {
            tr!("transcript.shell_ls")
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_purpose_is_single_line_and_takes_priority() {
        let mut tool = super::super::ToolCall {
            name: "bash".into(),
            summary: String::new(),
            path: None,
            added: 0,
            removed: 0,
            id: None,
            args: Some(serde_json::json!({
                "command": "ls", "description": " Inspect\n  fixtures ", "reason": "Find inputs"
            })),
            output: None,
            failed: false,
            facts: Default::default(),
            details: None,
        };
        assert_eq!(caption(&tool).as_deref(), Some("Inspect fixtures"));
        tool.args.as_mut().unwrap()["description"] = " ".into();
        assert_eq!(caption(&tool).as_deref(), Some("Find inputs"));
    }

    #[test]
    fn recognizes_simple_commands() {
        for (command, expected) in [
            ("git status -sb", tr!("transcript.shell_git_status")),
            ("git log --oneline -5", tr!("transcript.shell_git_log")),
            ("git diff --cached --stat", tr!("transcript.shell_git_diff")),
            ("npm ls -g --depth=0", tr!("transcript.shell_npm_global")),
            ("cargo test -p orbit-pi", tr!("transcript.shell_cargo_test")),
            ("cargo check", tr!("transcript.shell_cargo_check")),
            ("ls -la", tr!("transcript.shell_ls")),
        ] {
            assert_eq!(infer(command), Some(expected), "{command}");
        }
    }

    #[test]
    fn leaves_ambiguous_commands_to_the_preview() {
        for command in [
            "unknown",
            "git status && ls",
            "git\nstatus",
            "git diff > patch",
            "ls | head",
            "git log --output=history",
            "git diff --quiet",
            "cargo test --no-run",
            "cargo test -p $(whoami)",
            "cargo check --help",
            "npm ls",
            "ls;pwd",
        ] {
            assert_eq!(infer(command), None, "{command}");
        }
    }
}
