//! Review comment threads on lines of code: types, limits and thread ids.

pub(crate) mod format;
#[allow(dead_code)] // Read once threads follow the open session.
pub(crate) mod log;
#[allow(dead_code)] // Read by the Review pane.
pub(crate) mod place;

use std::hash::{BuildHasher, RandomState};

/// Drafts one message carries.
pub(crate) const MAX_DRAFTS: usize = 20;
/// Lines one comment covers.
pub(crate) const MAX_LINES: usize = 50;
/// Characters in one comment or reply.
pub(crate) const MAX_BODY_CHARS: usize = 4_000;
/// Characters of a quoted line that are stored and compared (minified files).
pub(crate) const MAX_QUOTE_LINE_CHARS: usize = 2_000;

/// The side of a diff a comment was written on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// Removed lines.
    Old,
    /// Added and unchanged lines.
    New,
}

/// The lines a comment is about, with their text as it was then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    pub path: String,
    pub side: Side,
    /// First and last line, 1-based and inclusive.
    pub start: u32,
    pub end: u32,
    /// One entry per line, each made by [`quote_line`].
    pub quote: Vec<String>,
}

impl Anchor {
    /// The lines as people read them: `42`, or `10–14`.
    pub(crate) fn lines_label(&self) -> String {
        if self.start == self.end {
            self.start.to_string()
        } else {
            format!("{}–{}", self.start, self.end)
        }
    }
}

/// One thing a person wrote into a prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    /// Opens a thread.
    Comment {
        thread: String,
        anchor: Anchor,
        body: String,
    },
    /// Answers in one.
    Reply { thread: String, body: String },
}

/// Who wrote a comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Author {
    You,
    Agent,
}

/// One comment in a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Comment {
    pub author: Author,
    pub body: String,
}

/// A comment on some lines and the answers to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Thread {
    pub id: String,
    pub anchor: Anchor,
    pub comments: Vec<Comment>,
    pub resolved: bool,
}

#[allow(dead_code)] // Called by the Review pane's comment field.
/// A new thread id, `r` and six base-36 characters, that `taken` does not hold.
pub(crate) fn new_thread_id(taken: impl Fn(&str) -> bool) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    loop {
        // std keys `RandomState` from OS randomness, which is enough for an id
        // that is checked against the taken ones, and needs no dependency.
        let mut bits = RandomState::new().hash_one(0u8);
        let mut id = String::from("r");
        for _ in 0..6 {
            id.push(char::from(DIGITS[(bits % 36) as usize]));
            bits /= 36;
        }
        if !taken(&id) {
            return id;
        }
    }
}

/// A file line as a comment stores it: without the `\r` of a CRLF ending, and
/// cut to [`MAX_QUOTE_LINE_CHARS`].
pub(crate) fn quote_line(raw: &str) -> String {
    raw.trim_end_matches('\r')
        .chars()
        .take(MAX_QUOTE_LINE_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_line_drops_a_carriage_return_and_cuts_long_lines() {
        assert_eq!(quote_line("let x = 1;\r"), "let x = 1;");
        assert_eq!(quote_line("  indented\t"), "  indented\t");
        assert_eq!(quote_line(&"é".repeat(2_001)), "é".repeat(2_000));
    }

    #[test]
    fn lines_read_as_one_number_or_a_range() {
        let label = |start, end| {
            Anchor {
                path: "a.rs".to_string(),
                side: Side::New,
                start,
                end,
                quote: vec![String::new()],
            }
            .lines_label()
        };
        assert_eq!(label(42, 42), "42");
        assert_eq!(label(10, 14), "10–14");
    }

    #[test]
    fn thread_ids_avoid_taken_ones() {
        let refused = std::cell::RefCell::new(Vec::new());
        let id = new_thread_id(|id| {
            let mut refused = refused.borrow_mut();
            let taken = refused.len() < 3;
            if taken {
                refused.push(id.to_string());
            }
            taken
        });
        let refused = refused.into_inner();
        assert_eq!(refused.len(), 3);
        assert!(!refused.contains(&id));
        for id in refused.iter().chain([&id]) {
            assert_eq!(id.len(), 7, "{id}");
            assert!(id.starts_with('r'), "{id}");
            assert!(
                id.bytes()
                    .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()),
                "{id}"
            );
        }
    }
}
