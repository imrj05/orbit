//! Review comments written into a prompt and read back.
//!
//! The prompt is all pi keeps of what a person wrote, so the text is the store:
//! `contrib/orbit-review-extension/threads.js` reads the same shape, and both
//! sides run `fixtures/format.json`.
//!
//! ```text
//! Review comments. Answer each in its thread with review_reply; call ...
//!
//! [review r7k2mq4 new 42-43] src/my file.rs
//! > first line
//! >
//!   Comment text, two spaces before every line.
//!
//! [review-reply r3f9aa1]
//!   Reply text.
//!
//! the typed message
//! ```
//!
//! Comment lines keep their two-space indent when blank, so an empty line
//! always ends a block. The markers are read back, so they are never translated.

use std::borrow::Cow;

use super::{Anchor, Block, Side};

/// The line that leads a message carrying review comments.
pub(crate) const INTRO: &str =
    "Review comments. Answer each in its thread with review_reply; call review_resolve when it is done.";

const INDENT: &str = "  ";

/// Lead `text` with [`INTRO`] and one block per comment or reply, in order.
pub(crate) fn fold(text: &str, blocks: &[Block]) -> String {
    if blocks.is_empty() {
        return text.to_string();
    }
    let mut parts = vec![INTRO.to_string()];
    parts.extend(blocks.iter().map(write_block));
    if !text.is_empty() {
        parts.push(text.to_string());
    }
    parts.join("\n\n")
}

/// Read the blocks [`fold`] wrote back off the front of a sent message. The
/// remainder is everything from the first part that is not a block; a message
/// with no block at all is returned whole.
pub(crate) fn split(text: &str) -> (Vec<Block>, &str) {
    let mut blocks = Vec::new();
    let Some(mut rest) = text
        .strip_prefix(INTRO)
        .and_then(|rest| rest.strip_prefix("\n\n"))
    else {
        return (blocks, text);
    };
    while !rest.is_empty() {
        let (part, next) = rest.split_once("\n\n").unwrap_or((rest, ""));
        let Some(block) = parse_block(part) else {
            break;
        };
        blocks.push(block);
        rest = next;
    }
    if blocks.is_empty() {
        return (blocks, text);
    }
    (blocks, rest)
}

/// What a one-line preview of a sent message shows: the text after the blocks,
/// or the first comment when there is none. The intro is for the model; it
/// would fill a title. Any other message is returned as it is.
pub(crate) fn preview(text: &str) -> Cow<'_, str> {
    let Some(after_intro) = text
        .strip_prefix(INTRO)
        .and_then(|rest| rest.strip_prefix("\n\n"))
    else {
        return Cow::Borrowed(text);
    };
    let (blocks, rest) = split(text);
    match blocks.into_iter().next() {
        // A host sends only the start of a long message, so its last block may
        // be cut. That is not what the person typed.
        Some(Block::Comment { body, .. } | Block::Reply { body, .. })
            if rest.trim().is_empty() || rest.starts_with("[review") =>
        {
            Cow::Owned(body)
        }
        Some(_) => Cow::Borrowed(rest),
        None => Cow::Borrowed(after_intro),
    }
}

fn write_block(block: &Block) -> String {
    let mut lines = Vec::new();
    let body = match block {
        Block::Comment {
            thread,
            anchor,
            body,
        } => {
            let side = match anchor.side {
                Side::Old => "old",
                Side::New => "new",
            };
            lines.push(format!(
                "[review {thread} {side} {}-{}] {}",
                anchor.start, anchor.end, anchor.path
            ));
            lines.extend(anchor.quote.iter().map(|line| {
                if line.is_empty() {
                    ">".to_string()
                } else {
                    format!("> {line}")
                }
            }));
            body
        }
        Block::Reply { thread, body } => {
            lines.push(format!("[review-reply {thread}]"));
            body
        }
    };
    lines.extend(body.split('\n').map(|line| format!("{INDENT}{line}")));
    lines.join("\n")
}

/// One block: a header, a comment's quoted lines, then the indented text.
fn parse_block(part: &str) -> Option<Block> {
    let mut lines = part.split('\n').peekable();
    let header = lines.next()?;
    if let Some(thread) = header
        .strip_prefix("[review-reply ")
        .and_then(|header| header.strip_suffix(']'))
    {
        return Some(Block::Reply {
            thread: thread_id(thread)?,
            body: parse_body(lines)?,
        });
    }
    // Nothing before the first `] ` can hold one, so the path may.
    let (fields, path) = header.strip_prefix("[review ")?.split_once("] ")?;
    let mut fields = fields.split(' ');
    let thread = thread_id(fields.next()?)?;
    let side = match fields.next()? {
        "old" => Side::Old,
        "new" => Side::New,
        _ => return None,
    };
    let (start, end) = fields.next()?.split_once('-')?;
    let (start, end) = (line_number(start)?, line_number(end)?);
    if fields.next().is_some() || end < start || path.is_empty() {
        return None;
    }
    let mut quote = Vec::new();
    while let Some(line) = lines.next_if(|line| line.starts_with('>')) {
        let line = match line {
            ">" => "",
            _ => line.strip_prefix("> ")?,
        };
        quote.push(line.to_string());
    }
    if quote.is_empty() {
        return None;
    }
    Some(Block::Comment {
        thread,
        anchor: Anchor {
            path: path.to_string(),
            side,
            start,
            end,
            quote,
        },
        body: parse_body(lines)?,
    })
}

/// The indented lines that end a block; there is at least one.
fn parse_body<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    let body = lines
        .map(|line| line.strip_prefix(INDENT))
        .collect::<Option<Vec<_>>>()?;
    (!body.is_empty()).then(|| body.join("\n"))
}

pub(super) fn thread_id(id: &str) -> Option<String> {
    let digits = id.strip_prefix('r')?;
    (digits.len() == 6
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()))
    .then(|| id.to_string())
}

/// Digits only, from 1: `u32::from_str` alone would also take `+5`.
fn line_number(text: &str) -> Option<u32> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|line| *line > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_comments::{Anchor, Block, Side};
    use serde_json::Value;

    const FIXTURES: &str =
        include_str!("../../../../contrib/orbit-review-extension/fixtures/format.json");

    fn fixtures(key: &str) -> Vec<Value> {
        let all: Value = serde_json::from_str(FIXTURES).unwrap();
        let cases = all[key].as_array().unwrap().clone();
        assert!(!cases.is_empty());
        cases
    }

    fn string(value: &Value) -> String {
        value.as_str().unwrap().to_string()
    }

    fn block(value: &Value) -> Block {
        let thread = string(&value["thread"]);
        let body = string(&value["body"]);
        match value["kind"].as_str().unwrap() {
            "reply" => Block::Reply { thread, body },
            "comment" => Block::Comment {
                thread,
                body,
                anchor: Anchor {
                    path: string(&value["path"]),
                    side: match value["side"].as_str().unwrap() {
                        "old" => Side::Old,
                        "new" => Side::New,
                        other => panic!("unknown side {other}"),
                    },
                    start: value["start"].as_u64().unwrap() as u32,
                    end: value["end"].as_u64().unwrap() as u32,
                    quote: value["quote"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(string)
                        .collect(),
                },
            },
            other => panic!("unknown kind {other}"),
        }
    }

    fn blocks(case: &Value) -> Vec<Block> {
        case["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(block)
            .collect()
    }

    #[test]
    fn folding_every_fixture_gives_its_message() {
        for case in fixtures("cases") {
            assert_eq!(
                fold(&string(&case["text"]), &blocks(&case)),
                string(&case["message"]),
                "{}",
                case["name"]
            );
        }
        assert_eq!(fold("plain", &[]), "plain");
    }

    #[test]
    fn splitting_every_fixture_gives_its_blocks_and_text() {
        for case in fixtures("cases") {
            let message = string(&case["message"]);
            let (read, rest) = split(&message);
            assert_eq!(read, blocks(&case), "{}", case["name"]);
            assert_eq!(rest, string(&case["text"]), "{}", case["name"]);
        }
    }

    #[test]
    fn a_preview_shows_what_the_person_wrote() {
        let comment = |body: &str| Block::Comment {
            thread: "r7k2mq4".to_string(),
            anchor: Anchor {
                path: "src/move.rs".to_string(),
                side: Side::New,
                start: 1,
                end: 1,
                quote: vec!["code".to_string()],
            },
            body: body.to_string(),
        };
        let blocks = [comment("This races.\n\nLock it."), comment("Second.")];
        assert_eq!(preview(&fold("Fix these.", &blocks)), "Fix these.");
        assert_eq!(preview(&fold("", &blocks)), "This races.\n\nLock it.");

        // Cut inside the second block, then inside the first.
        let whole = fold("Fix these.", &blocks);
        let second = whole.rfind("> code").unwrap();
        assert_eq!(preview(&whole[..second]), "This races.\n\nLock it.");
        let first = whole.find("> code").unwrap();
        assert!(!preview(&whole[..first]).contains("Review comments."));

        // Anything else is not even copied.
        for text in ["", "plain", "> a quote\n\ntext", INTRO] {
            assert!(matches!(preview(text), Cow::Borrowed(same) if same == text));
        }
    }

    #[test]
    fn messages_that_are_not_reviews_stay_whole() {
        for case in fixtures("plain") {
            let message = string(&case["message"]);
            let (read, rest) = split(&message);
            assert_eq!(read, Vec::new(), "{}", case["name"]);
            assert_eq!(rest, string(&case["rest"]), "{}", case["name"]);
        }
    }
}
