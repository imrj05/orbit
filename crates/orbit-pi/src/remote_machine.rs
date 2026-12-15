//! Read-only facts about another machine for Settings → Permissions, Skills,
//! Plugins and MCP, plus the one write: an explicitly confirmed permission
//! import. The host remains the owner of its files; this module never exposes
//! a host path to a local filesystem call.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::permissions::{Action, Rule, Scope, Target, MAX_RULES};
use crate::remote_hosts::{self, ProbeFailure, RemoteHost};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSkill {
    pub name: String,
    pub path: String,
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePackage {
    pub source: String,
    pub scope: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMcpServer {
    pub name: String,
    pub scope: String,
}

/// What one host's four pages describe, read in a single SSH round trip.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInventory {
    /// The raw `access-rules.json` document, or `null` when absent/invalid.
    #[serde(default)]
    pub rules: Option<Value>,
    /// The host's rules file exists but is not JSON. Import must not replace it
    /// with a policy built from an empty document.
    #[serde(default, rename = "rulesInvalid")]
    pub rules_invalid: bool,
    /// SHA-256 of the host's rules file as read, or `absent`. An import
    /// carries it to the write, which refuses a file that changed since.
    #[serde(default, rename = "rulesRevision")]
    pub rules_revision: Option<String>,
    #[serde(default)]
    pub skills: Vec<RemoteSkill>,
    #[serde(default)]
    pub packages: Vec<RemotePackage>,
    #[serde(default)]
    pub mcp: Vec<RemoteMcpServer>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// The merged policy an import would write, and what changed.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionImport {
    pub document: Value,
    pub added_rules: Vec<String>,
    pub added: usize,
    pub skipped: usize,
    pub host_rules: usize,
    pub merged_rules: usize,
}

pub fn read(host: &RemoteHost, password: Option<&str>) -> Result<RemoteInventory, ProbeFailure> {
    let target = host
        .target()
        .map_err(|error| ProbeFailure::Other(format!("{error:#}")))?;
    let script = orbit_rpc::remote::machine_inventory_script(&target.dir)
        .map_err(|error| ProbeFailure::Other(format!("{error:#}")))?;
    let output = remote_hosts::run_script_output(&target, &script, password, "", None)?;
    serde_json::from_str(&output)
        .map_err(|error| ProbeFailure::Other(format!("could not read the host inventory: {error}")))
}

/// Merge this Mac's rules into the host document without replacing any host
/// rule. A same-scope/target/pattern host rule wins; the host's own list order
/// is preserved and the merged list stays inside the guard's cap.
pub fn merge_permissions(host: Option<&Value>, local: &Value) -> PermissionImport {
    let host_rules: Vec<Value> = host
        .and_then(|doc| doc.get("rules"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let host_rules_len = host_rules.len();
    let mut merged = host_rules;
    let mut keys: HashSet<(String, String, String)> = merged.iter().filter_map(rule_key).collect();
    let mut added_rules = Vec::new();
    let mut added = 0;
    let mut skipped = 0;
    for value in local
        .get("rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(rule) = valid_rule(value) else {
            skipped += 1;
            continue;
        };
        let Some(key) = rule_key(&rule) else {
            skipped += 1;
            continue;
        };
        if keys.contains(&key) {
            skipped += 1;
            continue;
        }
        if merged.len() >= MAX_RULES {
            skipped += 1;
            continue;
        }
        keys.insert(key);
        added_rules.push(describe_rule(&rule));
        merged.push(rule);
        added += 1;
    }
    let merged_rules = merged.len();
    PermissionImport {
        document: json!({ "version": 1, "rules": merged }),
        added_rules,
        added,
        skipped,
        host_rules: host_rules_len,
        merged_rules,
    }
}

/// Write a validated merged policy on the host, after Node has checked it.
/// `revision` is the inventory's `rulesRevision` the preview was built from;
/// a host file that changed since is left alone and reported as an error, so
/// a rule added elsewhere in the meantime is never silently replaced.
pub fn write_permissions(
    host: &RemoteHost,
    document: &Value,
    revision: Option<&str>,
    password: Option<&str>,
) -> Result<(), ProbeFailure> {
    let changed = || ProbeFailure::Other(tr!("remote_machine.rules_changed", host = host.name.clone()));
    let revision = revision.ok_or_else(changed)?;
    let target = host
        .target()
        .map_err(|error| ProbeFailure::Other(format!("{error:#}")))?;
    let script = orbit_rpc::remote::write_permissions_script(revision)
        .map_err(|error| ProbeFailure::Other(format!("{error:#}")))?;
    let bytes = serde_json::to_vec_pretty(document)
        .map_err(|error| ProbeFailure::Other(format!("{error}")))?;
    let output = remote_hosts::run_script_output(&target, &script, password, "", Some(&bytes))?;
    write_outcome(&output).map_err(|()| changed())
}

/// `Ok` when the host script reports the rename, `Err` when it found the
/// rules file changed since the preview (or printed neither).
fn write_outcome(output: &str) -> Result<(), ()> {
    let written = output
        .lines()
        .any(|line| line.trim() == orbit_rpc::remote::PERMISSIONS_WRITTEN);
    match written {
        true => Ok(()),
        false => Err(()),
    }
}

/// A local rule in its stored shape, or `None` when a field is not one the
/// guard understands. Unknown fields are dropped; the policy is Orbit's.
fn valid_rule(value: &Value) -> Option<Value> {
    let scope = Scope::from_wire(value.get("scope")?.as_str()?)?;
    let target = Target::from_wire(value.get("target")?.as_str()?)?;
    let action = Action::from_wire(value.get("action")?.as_str()?)?;
    let pattern = value
        .get("pattern")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let rule = Rule::new(scope, target, pattern, action);
    Some(json!({
        "scope": rule.scope.as_wire(),
        "target": rule.target.as_wire(),
        "pattern": rule.pattern,
        "action": rule.action.as_wire(),
    }))
}

fn describe_rule(value: &Value) -> String {
    let scope = value.get("scope").and_then(Value::as_str).unwrap_or("?");
    let target = value.get("target").and_then(Value::as_str).unwrap_or("?");
    let pattern = value.get("pattern").and_then(Value::as_str).unwrap_or("");
    let action = value.get("action").and_then(Value::as_str).unwrap_or("?");
    format!(
        "{scope} · {target}{} → {action}",
        if pattern.is_empty() {
            String::new()
        } else {
            format!(" · {pattern}")
        }
    )
}

fn rule_key(value: &Value) -> Option<(String, String, String)> {
    Some((
        value.get("scope")?.as_str()?.to_string(),
        value.get("target")?.as_str()?.to_string(),
        value.get("pattern").and_then(Value::as_str)?.to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_reads_the_hosts_camel_case_rule_fields() {
        let inventory: RemoteInventory = serde_json::from_str(
            r#"{"rules":null,"rulesInvalid":true,"rulesRevision":"absent","skills":[]}"#,
        )
        .unwrap();
        assert!(inventory.rules_invalid, "a malformed host file keeps Import off");
        assert_eq!(inventory.rules_revision.as_deref(), Some("absent"));
    }

    #[test]
    fn a_changed_host_file_is_not_reported_as_imported() {
        assert_eq!(write_outcome("orbit-permissions: ok\n"), Ok(()));
        assert_eq!(write_outcome("orbit-permissions: changed\n"), Err(()));
        assert_eq!(write_outcome(""), Err(()));
    }

    #[test]
    fn import_preserves_host_rules_and_skips_duplicates() {
        let host = json!({"version":1,"rules":[
            {"scope":"any","target":"exec","pattern":"rm *","action":"deny"}
        ]});
        let local = json!({"version":1,"rules":[
            {"scope":"any","target":"exec","pattern":"rm *","action":"allow"},
            {"scope":"session","target":"read","pattern":"","action":"allow"},
            {"scope":"bogus","target":"read","pattern":"","action":"allow"}
        ]});
        let import = merge_permissions(Some(&host), &local);
        assert_eq!(import.host_rules, 1);
        assert_eq!(import.added, 1);
        assert_eq!(import.skipped, 2);
        assert_eq!(import.merged_rules, 2);
        assert_eq!(import.added_rules, ["session · read → allow"]);
        let rules = import.document["rules"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "deny", "the host rule wins");
        assert_eq!(rules[1]["scope"], "session");
    }

    #[test]
    fn imported_rules_are_what_the_guard_decides() {
        // The guard is JavaScript; this proves the merged document is read by
        // the same ruleDecision the host extension calls. Skip without Node,
        // like the other extension tests.
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let local = json!({"version":1,"rules":[
            {"scope":"any","target":"exec","pattern":"rm *","action":"deny"},
            {"scope":"any","target":"edit","pattern":"","action":"ask"}
        ]});
        let import = merge_permissions(None, &local);
        let policy = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../contrib/orbit-guard-extension/policy.js");
        let script = r#"
import { pathToFileURL } from 'node:url';
const policy = await import(pathToFileURL(process.argv[1]).href);
const rules = JSON.parse(process.argv[2]).rules;
process.stdout.write(JSON.stringify({
  exec: policy.ruleDecision(rules, null, 'bash', 'exec', { command: 'rm -rf build' }),
  edit: policy.ruleDecision(rules, null, 'write', 'edit', { path: 'notes.md' })
}));
"#;
        let output = std::process::Command::new("node")
            .args([
                "--input-type=module",
                "-e",
                script,
                &policy.display().to_string(),
                &import.document.to_string(),
            ])
            .output()
            .expect("run node");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let decision: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(decision["exec"], "deny");
        assert_eq!(decision["edit"], "ask");
    }

    #[test]
    fn a_missing_host_store_is_an_empty_policy() {
        let import = merge_permissions(None, &json!({"version":1,"rules":[]}));
        assert_eq!(import.merged_rules, 0);
        assert_eq!(import.document["version"], 1);
    }
}
