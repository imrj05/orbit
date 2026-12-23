//! Session entries folded into comment threads.
//!
//! Threads have no store of their own. They are what the records on the open
//! branch add up to: a person's blocks in a user message, the agent's review
//! tool results and the custom entry behind Resolve and Reopen.
//! `foldEntries` in `contrib/orbit-review-extension/threads.js` does the same,
//! and both sides run `fixtures/fold.json`.
//!
//! What was just sent or done shows before pi has stored it: those records are
//! "live" until the entry that holds them arrives.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{format, Anchor, Author, Block, Comment, Side, Thread};

/// What a live record is recognised by when its entry arrives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LiveKey {
    /// A tool result's `toolCallId`.
    Tool(String),
    /// The full prompt text.
    Prompt(String),
    /// What the custom entry behind Resolve and Reopen says.
    State { thread: String, resolved: bool },
}

/// How much longer a live record waits for its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    /// The entry can still be written.
    Open,
    /// It is written by now, or never will be: the next read tells.
    Ended,
    /// That read was asked for.
    LastRead,
}

/// Records shown before the entry that holds them is read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Live {
    key: LiveKey,
    records: Vec<Record>,
    wait: Wait,
}

/// One change to the threads.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Record {
    Open {
        author: Author,
        thread: String,
        anchor: Anchor,
        body: String,
    },
    Reply {
        author: Author,
        thread: String,
        body: String,
    },
    State {
        thread: String,
        resolved: bool,
    },
}

impl Record {
    fn thread(&self) -> &str {
        match self {
            Self::Open { thread, .. } | Self::Reply { thread, .. } | Self::State { thread, .. } => {
                thread
            }
        }
    }
}

/// What is kept of an entry: its place in the tree and its records.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Node {
    parent: Option<usize>,
    records: Vec<Record>,
}

/// The review records of one session and the threads they make.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewLog {
    nodes: Vec<Node>,
    /// Entry id to its place in `nodes`.
    index: HashMap<String, usize>,
    cursor: Option<String>,
    leaf: Option<String>,
    /// The open branch was read, so a thread that is not here is not on it.
    read: bool,
    /// The branch moved and no read was sent since: one still under way may
    /// tell of the branch before.
    moved: bool,
    /// A read was sent since the log started over.
    asked: bool,
    live: Vec<Live>,
    threads: Vec<Thread>,
    /// The threads whose first comment is on the open branch, not only live, and
    /// that no live tool result is about.
    stored_threads: HashSet<String>,
    /// Goes up when what [`Self::threads`] or [`Self::is_stored`] says changes.
    revision: u64,
    /// Goes up when the log is cleared.
    session: u64,
}

impl ReviewLog {
    pub fn clear(&mut self) {
        *self = Self {
            revision: self.revision + 1,
            session: self.session + 1,
            ..Self::default()
        };
    }

    /// Whoever saw this number has seen the threads as they are.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Goes up whenever the log starts over: another session, a fork, a rewind
    /// or a new process.
    pub fn session(&self) -> u64 {
        self.session
    }

    /// Forget the entries but not what waits for one: the session is read again
    /// from the start. The threads stay as they are until then.
    pub fn restart(&mut self) {
        *self = Self {
            live: std::mem::take(&mut self.live),
            threads: std::mem::take(&mut self.threads),
            stored_threads: std::mem::take(&mut self.stored_threads),
            revision: self.revision,
            session: self.session,
            ..Self::default()
        };
    }

    /// The last entry id seen: what to read on from.
    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    /// Whether the open branch was read: until then a thread may be missing.
    pub fn is_read(&self) -> bool {
        self.read
    }

    /// Whether the open session's entries were asked for, answered or not.
    pub fn was_asked(&self) -> bool {
        self.asked
    }

    /// The session stands on another branch, which the next read tells.
    pub fn branch_moved(&mut self) {
        self.read = false;
        self.moved = true;
    }

    /// Take the entries newer than [`Self::cursor`] and the leaf the session
    /// stands on. True when the threads, or [`Self::is_stored`], changed.
    pub fn extend(&mut self, entries: &[Value], leaf: Option<&str>) -> bool {
        for entry in entries {
            let Some(id) = entry.get("id").and_then(Value::as_str) else {
                continue;
            };
            self.cursor = Some(id.to_string());
            if self.index.contains_key(id) {
                continue;
            }
            // A parent is written before its children, so it is already here.
            let parent = entry
                .get("parentId")
                .and_then(Value::as_str)
                .and_then(|id| self.index.get(id).copied());
            let (key, records) = read_entry(entry);
            if let Some(key) = key {
                // One entry answers for one live record: the same words can
                // be sent twice. It has to say the same, too: some providers
                // use a call id again, and an older entry can be read late.
                let waits = |live: &Live| live.key == key && live.records == records;
                if let Some(at) = self.live.iter().position(waits) {
                    self.live.remove(at);
                }
            }
            self.index.insert(id.to_string(), self.nodes.len());
            self.nodes.push(Node { parent, records });
        }
        self.leaf = leaf.map(str::to_string);
        self.read = !self.moved;
        self.live.retain(|live| live.wait != Wait::LastRead);
        self.refold()
    }

    /// Show a finished review tool call before its entry is read. pi says that a
    /// call ended before it stores the result, so the entry is never here yet,
    /// even if one with the same call id is.
    pub fn apply_tool_result(&mut self, tool_call_id: &str, details: &Value) -> bool {
        let Some(record) = tool_record(details) else {
            return false;
        };
        let key = LiveKey::Tool(tool_call_id.to_string());
        let records = vec![record];
        let mut live = self.live.iter();
        if live.any(|live| live.key == key && live.records == records) {
            return false;
        }
        self.show(key, records)
    }

    /// Show the comments of a prompt that was just sent.
    pub fn apply_prompt(&mut self, message: &str) -> bool {
        let records = prompt_records(message);
        if records.is_empty() {
            return false;
        }
        self.show(LiveKey::Prompt(message.to_string()), records)
    }

    /// Show a person's Resolve or Reopen that was just asked for.
    pub fn apply_state(&mut self, thread: &str, resolved: bool) -> bool {
        let thread = thread.to_string();
        let record = Record::State {
            thread: thread.clone(),
            resolved,
        };
        self.show(LiveKey::State { thread, resolved }, vec![record])
    }

    fn show(&mut self, key: LiveKey, records: Vec<Record>) -> bool {
        self.live.push(Live {
            key,
            records,
            wait: Wait::Open,
        });
        self.refold()
    }

    /// Take back what [`Self::apply_prompt`] showed: pi refused the message.
    pub fn drop_prompt(&mut self, message: &str) -> bool {
        self.take_back(&LiveKey::Prompt(message.to_string()))
    }

    /// Take back what [`Self::apply_state`] showed: pi refused the command.
    pub fn drop_state(&mut self, thread: &str, resolved: bool) -> bool {
        self.take_back(&LiveKey::State {
            thread: thread.to_string(),
            resolved,
        })
    }

    fn take_back(&mut self, key: &LiveKey) -> bool {
        let Some(at) = self.live.iter().rposition(|live| live.key == *key) else {
            return false;
        };
        self.live.remove(at);
        self.refold()
    }

    /// Take back everything that still waits for its entry: pi is gone.
    pub fn drop_live(&mut self) -> bool {
        self.live.clear();
        self.refold()
    }

    /// The run is over. A prompt or tool result the next read does not bring
    /// was never stored, as when the run was stopped first.
    pub fn run_ended(&mut self) {
        for live in &mut self.live {
            if live.wait == Wait::Open && !matches!(live.key, LiveKey::State { .. }) {
                live.wait = Wait::Ended;
            }
        }
    }

    /// pi ran the command [`Self::apply_state`] stands for, so its entry is
    /// written, or the extension did not know the thread.
    pub fn state_answered(&mut self, thread: &str, resolved: bool) {
        let key = LiveKey::State {
            thread: thread.to_string(),
            resolved,
        };
        let waiting = |live: &&mut Live| live.wait == Wait::Open && live.key == key;
        if let Some(live) = self.live.iter_mut().find(waiting) {
            live.wait = Wait::Ended;
        }
    }

    /// The entries after [`Self::cursor`] are being asked for.
    pub fn read_started(&mut self) {
        self.asked = true;
        self.moved = false;
        for live in &mut self.live {
            if live.wait == Wait::Ended {
                live.wait = Wait::LastRead;
            }
        }
    }

    /// Oldest first.
    pub fn threads(&self) -> &[Thread] {
        &self.threads
    }

    /// Whether all the agent did in the thread, and its first comment, is in the
    /// session's entries. Without the comment the extension does not know the
    /// thread. pi stores tool results only when their whole batch is done, so a
    /// person's state would come before an older one of the agent's and lose.
    pub fn is_stored(&self, thread: &str) -> bool {
        self.stored_threads.contains(thread)
    }

    /// Fold the leaf's branch, then the live records. True when that differs
    /// from what was there.
    fn refold(&mut self) -> bool {
        let mut branch = Vec::new();
        let mut at = self
            .leaf
            .as_ref()
            .and_then(|leaf| self.index.get(leaf).copied());
        while let Some(ix) = at {
            branch.push(ix);
            at = self.nodes[ix].parent;
        }
        let stored = branch.iter().rev().flat_map(|&ix| &self.nodes[ix].records);
        let tools = self.live.iter();
        let tools = tools.filter(|live| matches!(live.key, LiveKey::Tool(_)));
        let waiting: HashSet<&str> = tools
            .flat_map(|live| &live.records)
            .map(Record::thread)
            .collect();
        let stored_threads = stored
            .clone()
            .filter(|record| matches!(record, Record::Open { .. }))
            .map(Record::thread)
            .filter(|thread| !waiting.contains(thread))
            .map(str::to_string)
            .collect();
        let live = self.live.iter().flat_map(|live| &live.records);
        let threads = fold(stored.chain(live));
        let changed = threads != self.threads || stored_threads != self.stored_threads;
        self.threads = threads;
        self.stored_threads = stored_threads;
        self.revision += u64::from(changed);
        changed
    }
}

fn fold<'a>(records: impl Iterator<Item = &'a Record>) -> Vec<Thread> {
    let mut threads: Vec<Thread> = Vec::new();
    for record in records {
        let id = record.thread();
        let found = threads.iter_mut().find(|thread| thread.id == id);
        match (record, found) {
            (
                Record::Open {
                    author,
                    anchor,
                    body,
                    ..
                },
                None,
            ) => threads.push(Thread {
                id: id.to_string(),
                anchor: anchor.clone(),
                comments: vec![Comment {
                    author: *author,
                    body: body.clone(),
                }],
                resolved: false,
            }),
            (Record::Reply { author, body, .. }, Some(thread)) => {
                thread.comments.push(Comment {
                    author: *author,
                    body: body.clone(),
                });
                // The agent lists open threads, so a person's answer reopens.
                if *author == Author::You {
                    thread.resolved = false;
                }
            }
            (Record::State { resolved, .. }, Some(thread)) => thread.resolved = *resolved,
            // A used id, or a thread this branch does not have.
            _ => {}
        }
    }
    threads
}

/// An entry's records, and the key of the live record it replaces. Entries are
/// pi's and an extension's: anything missing or of another type is skipped.
fn read_entry(entry: &Value) -> (Option<LiveKey>, Vec<Record>) {
    let text =
        |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    let kind = entry.get("type").and_then(Value::as_str);
    if kind == Some("custom") {
        let ours = entry.get("customType").and_then(Value::as_str) == Some("orbit:review");
        let record = entry.get("data").filter(|_| ours).and_then(state_record);
        let key = match &record {
            Some(Record::State { thread, resolved }) => Some(LiveKey::State {
                thread: thread.clone(),
                resolved: *resolved,
            }),
            _ => None,
        };
        return (key, record.into_iter().collect());
    }
    let Some(message) = entry.get("message").filter(|_| kind == Some("message")) else {
        return (None, Vec::new());
    };
    match message.get("role").and_then(Value::as_str) {
        Some("user") => {
            let prompt = user_text(message);
            let records = prompt_records(&prompt);
            (Some(LiveKey::Prompt(prompt)), records)
        }
        Some("toolResult") => {
            let ours = is_review_tool(message);
            let failed = message.get("isError").and_then(Value::as_bool) == Some(true);
            let record = message
                .get("details")
                .filter(|_| ours && !failed)
                .and_then(tool_record);
            (
                text(message, "toolCallId").map(LiveKey::Tool),
                record.into_iter().collect(),
            )
        }
        _ => (None, Vec::new()),
    }
}

/// Whether a tool result, or the event that ends a call, is a review tool's.
pub(crate) fn is_review_tool(value: &Value) -> bool {
    value
        .get("toolName")
        .and_then(Value::as_str)
        .is_some_and(|name| name.starts_with("review_"))
}

/// A user message's text: `content` itself, or its text blocks.
fn user_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

fn prompt_records(message: &str) -> Vec<Record> {
    let (blocks, _) = format::split(message);
    blocks
        .into_iter()
        .map(|block| match block {
            Block::Comment {
                thread,
                anchor,
                body,
            } => Record::Open {
                author: Author::You,
                thread,
                anchor,
                body,
            },
            Block::Reply { thread, body } => Record::Reply {
                author: Author::You,
                thread,
                body,
            },
        })
        .collect()
}

/// The `details` of a review tool result.
fn tool_record(details: &Value) -> Option<Record> {
    let text = |key: &str| details.get(key)?.as_str().map(str::to_string);
    let line = |key: &str| u32::try_from(details.get(key)?.as_u64()?).ok();
    let kind = details.get("review")?.as_str()?;
    if kind == "state" {
        return state_record(details);
    }
    if details.get("v")?.as_u64()? != 1 {
        return None;
    }
    let thread = format::thread_id(details.get("thread")?.as_str()?)?;
    let body = text("body")?;
    match kind {
        "reply" => Some(Record::Reply {
            author: Author::Agent,
            thread,
            body,
        }),
        "comment" => {
            let path = text("path").filter(|path| !path.is_empty())?;
            let side = match details.get("side")?.as_str()? {
                "old" => Side::Old,
                "new" => Side::New,
                _ => return None,
            };
            let (start, end) = (line("start")?, line("end")?);
            let quote = details
                .get("quote")?
                .as_array()?
                .iter()
                .map(|line| line.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()?;
            if start == 0 || end < start || quote.is_empty() {
                return None;
            }
            Some(Record::Open {
                author: Author::Agent,
                thread,
                anchor: Anchor {
                    path,
                    side,
                    start,
                    end,
                    quote,
                },
                body,
            })
        }
        _ => None,
    }
}

/// `{ v: 1, thread, resolved }`, from a tool result or the custom entry.
fn state_record(data: &Value) -> Option<Record> {
    if data.get("v")?.as_u64()? != 1 {
        return None;
    }
    Some(Record::State {
        thread: format::thread_id(data.get("thread")?.as_str()?)?,
        resolved: data.get("resolved")?.as_bool()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_comments::{format, Anchor, Author, Block, Comment, Side, Thread};
    use serde_json::{json, Value};

    const FIXTURES: &str =
        include_str!("../../../../contrib/orbit-review-extension/fixtures/fold.json");

    struct Case {
        name: String,
        entries: Vec<Value>,
        leaf: String,
        threads: Vec<Thread>,
    }

    fn string(value: &Value) -> String {
        value.as_str().unwrap().to_string()
    }

    fn thread(value: &Value) -> Thread {
        let list = |key: &str| value[key].as_array().unwrap().iter();
        Thread {
            id: string(&value["id"]),
            anchor: Anchor {
                path: string(&value["path"]),
                side: match value["side"].as_str().unwrap() {
                    "old" => Side::Old,
                    "new" => Side::New,
                    other => panic!("unknown side {other}"),
                },
                start: value["start"].as_u64().unwrap() as u32,
                end: value["end"].as_u64().unwrap() as u32,
                quote: list("quote").map(string).collect(),
            },
            comments: list("comments")
                .map(|comment| Comment {
                    author: match comment["author"].as_str().unwrap() {
                        "you" => Author::You,
                        "agent" => Author::Agent,
                        other => panic!("unknown author {other}"),
                    },
                    body: string(&comment["body"]),
                })
                .collect(),
            resolved: value["resolved"].as_bool().unwrap(),
        }
    }

    fn cases() -> Vec<Case> {
        let all: Vec<Value> = serde_json::from_str(FIXTURES).unwrap();
        assert!(!all.is_empty());
        all.iter()
            .map(|case| Case {
                name: string(&case["name"]),
                entries: case["entries"].as_array().unwrap().clone(),
                leaf: string(&case["leafId"]),
                threads: case["threads"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(thread)
                    .collect(),
            })
            .collect()
    }

    fn user(id: &str, parent: Option<&str>, text: &str) -> Value {
        json!({
            "type": "message", "id": id, "parentId": parent,
            "message": {"role": "user", "content": [{"type": "text", "text": text}]}
        })
    }

    fn result(id: &str, parent: &str, call: &str, details: &Value) -> Value {
        json!({
            "type": "message", "id": id, "parentId": parent,
            "message": {
                "role": "toolResult", "toolCallId": call, "toolName": "review_reply",
                "isError": false, "content": [], "details": details
            }
        })
    }

    fn comment(thread: &str) -> String {
        format::fold(
            "",
            &[Block::Comment {
                thread: thread.to_string(),
                anchor: Anchor {
                    path: "a.rs".to_string(),
                    side: Side::New,
                    start: 1,
                    end: 1,
                    quote: vec!["x".to_string()],
                },
                body: "why?".to_string(),
            }],
        )
    }

    fn reply(thread: &str, body: &str) -> String {
        format::fold(
            "",
            &[Block::Reply {
                thread: thread.to_string(),
                body: body.to_string(),
            }],
        )
    }

    fn bodies(log: &ReviewLog) -> Vec<&str> {
        log.threads()
            .iter()
            .flat_map(|thread| &thread.comments)
            .map(|comment| comment.body.as_str())
            .collect()
    }

    /// A log with one open thread, at the leaf `u1`.
    fn opened() -> ReviewLog {
        let mut log = ReviewLog::default();
        assert!(log.extend(&[user("u1", None, &comment("r7k2mq4"))], Some("u1")));
        log
    }

    #[test]
    fn every_fold_fixture_gives_its_threads() {
        for case in cases() {
            let mut log = ReviewLog::default();
            let changed = log.extend(&case.entries, Some(&case.leaf));
            assert_eq!(log.threads(), case.threads, "{}", case.name);
            assert_eq!(changed, !case.threads.is_empty(), "{}", case.name);
        }
    }

    #[test]
    fn entries_in_two_batches_equal_one_batch() {
        for case in cases() {
            for split in 0..=case.entries.len() {
                let (first, second) = case.entries.split_at(split);
                let mut log = ReviewLog::default();
                log.extend(first, first.last().and_then(|entry| entry["id"].as_str()));
                log.extend(second, Some(&case.leaf));
                assert_eq!(log.threads(), case.threads, "{} at {split}", case.name);
            }
        }
    }

    #[test]
    fn moving_the_leaf_drops_the_other_branch() {
        let mut log = opened();
        let entries = [
            user("u2", Some("u1"), &reply("r7k2mq4", "left")),
            user("u3", Some("u1"), &comment("r3f9aa1")),
        ];
        assert!(log.extend(&entries, Some("u2")));
        assert_eq!(bodies(&log), ["why?", "left"]);
        assert!(log.extend(&[], Some("u3")));
        assert_eq!(bodies(&log), ["why?", "why?"]);
        assert!(!log.extend(&[], Some("u3")), "nothing moved");
        // Back to before the first message.
        assert!(log.extend(&[], None));
        assert!(log.threads().is_empty());
    }

    #[test]
    fn the_cursor_is_the_last_entry_seen_until_cleared() {
        let mut log = ReviewLog::default();
        assert_eq!(log.cursor(), None);
        let other = json!({"type": "model_change", "id": "m1", "parentId": "u1"});
        log.extend(&[user("u1", None, &comment("r7k2mq4")), other], Some("m1"));
        assert_eq!(log.cursor(), Some("m1"));
        log.extend(&[], Some("m1"));
        assert_eq!(log.cursor(), Some("m1"));
        log.apply_prompt(&reply("r7k2mq4", "waiting"));
        log.clear();
        assert_eq!(log.cursor(), None);
        assert!(log.threads().is_empty());
        log.extend(&[user("u1", None, &comment("r7k2mq4"))], Some("u1"));
        assert_eq!(bodies(&log), ["why?"], "the live reply was cleared too");
    }

    #[test]
    fn a_live_tool_result_shows_once_after_its_entry_arrives() {
        let details = json!({"v": 1, "review": "reply", "thread": "r7k2mq4", "body": "done"});
        let mut log = opened();
        assert!(log.apply_tool_result("call-1", &details));
        assert!(!log.apply_tool_result("call-1", &details), "the same call");
        assert_eq!(bodies(&log), ["why?", "done"]);
        let changed = log.extend(&[result("t1", "u1", "call-1", &details)], Some("t1"));
        assert!(changed, "its state can be set again");
        assert_eq!(bodies(&log), ["why?", "done"]);
        assert!(!log.apply_tool_result("call-2", &json!({"v": 2})));
    }

    /// Some providers count their call ids from 0 in every turn.
    #[test]
    fn a_call_id_used_again_shows_live_and_then_once() {
        let details =
            |body: &str| json!({"v": 1, "review": "reply", "thread": "r7k2mq4", "body": body});
        let (first, second) = (details("first"), details("second"));
        let mut log = opened();
        log.apply_tool_result("call_0", &first);
        // The next turn's call can end before the entry of the last one is read.
        assert!(log.apply_tool_result("call_0", &second));
        assert_eq!(bodies(&log), ["why?", "first", "second"]);
        log.extend(&[result("t1", "u1", "call_0", &first)], Some("t1"));
        assert_eq!(bodies(&log), ["why?", "first", "second"]);
        log.extend(&[result("t2", "t1", "call_0", &second)], Some("t2"));
        assert_eq!(bodies(&log), ["why?", "first", "second"]);
        // And after it is.
        let third = details("third");
        assert!(log.apply_tool_result("call_0", &third));
        assert_eq!(bodies(&log), ["why?", "first", "second", "third"]);
        // Read again from the start, the older entries are not what it waits for.
        log.restart();
        let mut entries = vec![
            user("u1", None, &comment("r7k2mq4")),
            result("t1", "u1", "call_0", &first),
            result("t2", "t1", "call_0", &second),
        ];
        log.extend(&entries, Some("t2"));
        assert_eq!(bodies(&log), ["why?", "first", "second", "third"]);
        entries.push(result("t3", "t2", "call_0", &third));
        log.extend(&entries, Some("t3"));
        assert_eq!(bodies(&log), ["why?", "first", "second", "third"]);
    }

    #[test]
    fn a_live_prompt_shows_once_after_its_entry_arrives() {
        let mut log = opened();
        let message = reply("r7k2mq4", "again");
        assert!(log.apply_prompt(&message));
        assert_eq!(bodies(&log), ["why?", "again"]);
        assert!(!log.extend(&[user("u2", Some("u1"), &message)], Some("u2")));
        assert_eq!(bodies(&log), ["why?", "again"]);
        // The same words sent a second time are a second comment.
        assert!(log.apply_prompt(&message));
        assert_eq!(bodies(&log), ["why?", "again", "again"]);
        assert!(!log.extend(&[user("u3", Some("u2"), &message)], Some("u3")));
        assert_eq!(bodies(&log), ["why?", "again", "again"]);
        assert!(!log.apply_prompt("no comments here"));
    }

    #[test]
    fn a_live_record_folds_after_the_stored_ones() {
        let mut log = opened();
        let resolve = json!({"v": 1, "review": "state", "thread": "r7k2mq4", "resolved": true});
        assert!(log.apply_tool_result("call-1", &resolve));
        let entry = json!({
            "type": "custom", "id": "c1", "parentId": "u1", "customType": "orbit:review",
            "data": {"v": 1, "thread": "r7k2mq4", "resolved": false}
        });
        log.extend(&[entry], Some("c1"));
        assert!(log.threads()[0].resolved);
    }

    fn state(id: &str, parent: &str, thread: &str, resolved: bool) -> Value {
        json!({
            "type": "custom", "id": id, "parentId": parent, "customType": "orbit:review",
            "data": {"v": 1, "thread": thread, "resolved": resolved}
        })
    }

    #[test]
    fn a_live_state_gives_way_to_its_entry() {
        let mut log = opened();
        assert!(log.apply_state("r7k2mq4", true));
        assert!(log.apply_state("r7k2mq4", false));
        // The first entry answers for the first press only.
        assert!(!log.extend(&[state("c1", "u1", "r7k2mq4", true)], Some("c1")));
        assert!(!log.threads()[0].resolved);
        assert!(!log.extend(&[state("c2", "c1", "r7k2mq4", false)], Some("c2")));
        assert!(!log.threads()[0].resolved);
        assert!(log.extend(&[state("c3", "c2", "r7k2mq4", true)], Some("c3")));
        assert!(log.threads()[0].resolved, "nothing live is left over it");
    }

    #[test]
    fn a_refused_state_is_dropped() {
        let mut log = opened();
        log.apply_state("r7k2mq4", true);
        assert!(!log.drop_state("r7k2mq4", false));
        assert!(log.drop_state("r7k2mq4", true));
        assert!(!log.threads()[0].resolved);
    }

    #[test]
    fn a_live_record_goes_with_the_first_read_after_its_time() {
        let mut log = opened();
        log.apply_prompt(&reply("r7k2mq4", "never taken"));
        // A read that was under way when the run ended does not count.
        log.read_started();
        log.run_ended();
        log.extend(&[], Some("u1"));
        assert_eq!(bodies(&log), ["why?", "never taken"]);
        log.read_started();
        log.apply_prompt(&reply("r7k2mq4", "the next one"));
        assert!(log.extend(&[], Some("u1")));
        assert_eq!(bodies(&log), ["why?", "the next one"]);

        // The run's end says nothing about a state, only pi's answer does.
        log.apply_state("r7k2mq4", true);
        log.run_ended();
        log.read_started();
        log.extend(&[], Some("u1"));
        assert!(log.threads()[0].resolved);
        log.state_answered("r7k2mq4", true);
        log.read_started();
        assert!(log.extend(&[], Some("u1")));
        assert!(!log.threads()[0].resolved);
    }

    #[test]
    fn a_thread_is_stored_once_its_first_comment_is() {
        let mut log = opened();
        assert!(log.is_stored("r7k2mq4"));
        let message = comment("r3f9aa1");
        log.apply_prompt(&message);
        assert_eq!(log.threads().len(), 2);
        assert!(!log.is_stored("r3f9aa1"));
        let changed = log.extend(&[user("u2", Some("u1"), &message)], Some("u2"));
        assert!(changed, "its state can be set from here");
        assert!(log.is_stored("r3f9aa1"));
        log.extend(&[], Some("u1"));
        assert!(!log.is_stored("r3f9aa1"), "not on this branch");
    }

    /// pi stores a batch's results at its end, so a person's state could be
    /// stored before an agent's earlier one and lose to it.
    #[test]
    fn a_thread_waits_for_what_the_agent_just_did() {
        let resolve = json!({"v": 1, "review": "state", "thread": "r7k2mq4", "resolved": true});
        let answer = json!({"v": 1, "review": "reply", "thread": "r7k2mq4", "body": "done"});
        for details in [resolve, answer] {
            let mut log = opened();
            log.extend(&[user("u2", Some("u1"), &comment("r3f9aa1"))], Some("u2"));
            log.apply_tool_result("call-1", &details);
            assert!(!log.is_stored("r7k2mq4"), "{details}");
            assert!(log.is_stored("r3f9aa1"), "another thread is not held up");
            let seen = log.revision();
            assert!(log.extend(&[result("t1", "u2", "call-1", &details)], Some("t1")));
            assert!(log.is_stored("r7k2mq4"), "{details}");
            assert!(log.revision() > seen, "the pane hears of it");

            // A result that is never stored holds nothing up for good.
            log.apply_tool_result("call-2", &details);
            log.run_ended();
            log.read_started();
            log.extend(&[], Some("t1"));
            assert!(log.is_stored("r7k2mq4"), "{details}");
        }
    }

    #[test]
    fn a_person_is_not_held_up_by_their_own_act() {
        let mut log = opened();
        log.apply_state("r7k2mq4", true);
        log.apply_prompt(&reply("r7k2mq4", "again"));
        assert!(log.is_stored("r7k2mq4"));
    }

    #[test]
    fn the_revision_tells_when_something_changed() {
        let mut log = opened();
        let (seen, session) = (log.revision(), log.session());
        log.extend(&[], Some("u1"));
        log.restart();
        assert_eq!(log.revision(), seen);
        log.apply_prompt(&comment("r3f9aa1"));
        assert!(log.revision() > seen);
        let seen = log.revision();
        assert_eq!(log.session(), session);
        log.clear();
        assert!(log.revision() > seen && log.session() > session);
    }

    #[test]
    fn a_restart_keeps_what_waits_for_its_entry() {
        let mut log = opened();
        log.apply_prompt(&reply("r7k2mq4", "waiting"));
        log.restart();
        assert_eq!(log.cursor(), None);
        assert_eq!(bodies(&log), ["why?", "waiting"]);
        assert!(!log.extend(&[user("u1", None, &comment("r7k2mq4"))], Some("u1")));
        assert_eq!(bodies(&log), ["why?", "waiting"]);
        assert!(log.drop_live());
        assert_eq!(bodies(&log), ["why?"]);
    }

    #[test]
    fn a_refused_prompt_is_dropped() {
        let mut log = opened();
        let kept = reply("r7k2mq4", "kept");
        let refused = comment("r3f9aa1");
        log.apply_prompt(&kept);
        log.apply_prompt(&refused);
        assert!(log.drop_prompt(&refused));
        assert_eq!(bodies(&log), ["why?", "kept"]);
        assert!(!log.drop_prompt(&refused));
        assert!(!log.drop_prompt("never sent"));
    }
}
