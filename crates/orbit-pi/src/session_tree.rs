//! The open session as a tree of prompts.
//!
//! A pi session file is append-only: going back to an earlier message and
//! writing something else starts a second branch in the same file. The tree is
//! built from `get_entries`, a flat list with parent ids. pi's `get_tree` is
//! not used: it nests every entry inside its parent, so an ordinary long
//! conversation is deeper than a JSON parser accepts.
//!
//! Tool calls, answers and bookkeeping entries are not worth a row each. A row
//! is one prompt with everything that followed it up to the next prompt.

use std::collections::HashMap;

use serde_json::Value;

/// One prompt and its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeTurn {
    /// The last entry of the turn: where the session continues from.
    pub target: String,
    /// The prompt, as one line.
    pub text: String,
    /// How many forks lie above it.
    pub depth: usize,
    /// On the branch the session stands on.
    pub on_branch: bool,
    /// The session stands at the end of this turn.
    pub current: bool,
    /// Nothing followed the prompt. pi cannot stand on a prompt: it goes to
    /// the message before and leaves the prompt to be sent again. This is that
    /// message as stored: `text` is only a preview of it.
    pub unanswered: Option<Value>,
}

/// Read a full `get_entries` reply into rows, parents before children and
/// branches in the order they were written.
pub fn turns(data: &Value) -> Vec<TreeTurn> {
    let empty = Vec::new();
    let entries = data
        .get("entries")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let id = |entry: &Value| entry.get("id").and_then(Value::as_str).map(str::to_string);
    // Entries are appended after their parent, so one pass resolves both the
    // parent and the turn each entry belongs to.
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(entries.len());
    let mut owner: Vec<Option<usize>> = Vec::with_capacity(entries.len());
    for (ix, entry) in entries.iter().enumerate() {
        let up = entry
            .get("parentId")
            .and_then(Value::as_str)
            .and_then(|id| index.get(id).copied());
        parent.push(up);
        owner.push(if is_prompt(entry) {
            Some(ix)
        } else {
            up.and_then(|up| owner[up])
        });
        if let Some(id) = id(entry) {
            index.insert(id, ix);
        }
    }

    let leaf = data
        .get("leafId")
        .and_then(Value::as_str)
        .and_then(|id| index.get(id).copied());
    let mut on_branch = vec![false; entries.len()];
    let mut at = leaf;
    while let Some(ix) = at {
        on_branch[ix] = true;
        at = parent[ix];
    }

    // The end of each turn. On the open branch that is where the branch left
    // it; elsewhere the newest entry.
    let mut last: HashMap<usize, usize> = HashMap::new();
    for (ix, turn) in owner.iter().enumerate() {
        let Some(turn) = *turn else { continue };
        let end = last.entry(turn).or_insert(ix);
        if on_branch[ix] || !on_branch[*end] || !on_branch[turn] {
            *end = ix;
        }
    }

    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (ix, turn) in owner.iter().enumerate() {
        if *turn == Some(ix) {
            let up = parent[ix].and_then(|up| owner[up]);
            children.entry(up).or_default().push(ix);
        }
    }
    let current = leaf.and_then(|leaf| owner[leaf]);
    let mut rows = Vec::new();
    // An explicit stack: a long conversation is one deep chain.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let push = |stack: &mut Vec<(usize, usize)>, up: Option<usize>, depth: usize| {
        let Some(below) = children.get(&up) else {
            return;
        };
        let depth = depth + usize::from(below.len() > 1);
        stack.extend(below.iter().rev().map(|&ix| (ix, depth)));
    };
    push(&mut stack, None, 0);
    while let Some((ix, depth)) = stack.pop() {
        let end = last[&ix];
        if let Some(target) = id(&entries[end]) {
            rows.push(TreeTurn {
                target,
                text: crate::sessions::first_user_text(&entries[ix]["message"]),
                depth,
                on_branch: on_branch[ix],
                current: current == Some(ix),
                unanswered: (end == ix).then(|| entries[ix]["message"].clone()),
            });
        }
        push(&mut stack, Some(ix), depth);
    }
    rows
}

fn is_prompt(entry: &Value) -> bool {
    entry.get("type").and_then(Value::as_str) == Some("message")
        && entry["message"].get("role").and_then(Value::as_str) == Some("user")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(id: &str, parent: Option<&str>, role: &str, text: &str) -> Value {
        json!({
            "type": "message", "id": id, "parentId": parent,
            "message": {"role": role, "content": text}
        })
    }

    fn rows(entries: Vec<Value>, leaf: &str) -> Vec<TreeTurn> {
        turns(&json!({"entries": entries, "leafId": leaf}))
    }

    #[test]
    fn a_fork_indents_both_branches_and_marks_the_open_one() {
        let entries = vec![
            message("u1", None, "user", "start"),
            message("a1", Some("u1"), "assistant", "ok"),
            message("u2", Some("a1"), "user", "try A"),
            message("a2", Some("u2"), "assistant", "A"),
            json!({"type": "custom", "id": "c1", "parentId": "a1", "customType": "orbit:branch"}),
            message("u3", Some("c1"), "user", "try B"),
            message("a3", Some("u3"), "assistant", "B"),
        ];
        let rows = rows(entries, "a3");
        let seen: Vec<_> = rows
            .iter()
            .map(|row| (row.text.as_str(), row.depth, row.on_branch, row.current))
            .collect();
        assert_eq!(
            seen,
            [
                ("start", 0, true, false),
                ("try A", 1, false, false),
                ("try B", 1, true, true),
            ]
        );
        assert_eq!(rows[0].target, "c1", "the open branch left the turn here");
        assert_eq!(rows[1].target, "a2");
    }

    #[test]
    fn a_long_conversation_is_flat_and_does_not_recurse() {
        let mut entries = Vec::new();
        let mut parent: Option<String> = None;
        for n in 0..20_000 {
            let id = format!("e{n}");
            let role = if n % 2 == 0 { "user" } else { "assistant" };
            entries.push(message(&id, parent.as_deref(), role, "text"));
            parent = Some(id);
        }
        let rows = rows(entries, "e19999");
        assert_eq!(rows.len(), 10_000);
        assert!(rows.iter().all(|row| row.depth == 0 && row.on_branch));
        assert!(rows.last().unwrap().current);
    }

    #[test]
    fn a_prompt_with_no_answer_is_its_own_target() {
        let rows = rows(
            vec![
                message("u1", None, "user", "one"),
                message("a1", Some("u1"), "assistant", "ok"),
                message("u2", Some("a1"), "user", "two"),
            ],
            "a1",
        );
        assert_eq!(rows[1].target, "u2");
        let kept = rows[1].unanswered.as_ref().expect("the message as stored");
        assert_eq!(kept["content"], "two");
        assert!(!rows[1].current);
        assert!(rows[0].current && rows[0].unanswered.is_none());
    }

    #[test]
    fn a_reply_without_entries_has_no_rows() {
        assert!(turns(&json!({})).is_empty());
        assert!(turns(&json!({"entries": [], "leafId": null})).is_empty());
    }
}
