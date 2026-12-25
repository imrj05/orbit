//! What the agent did in review threads, each call on one short row: "Replied
//! on src/move.rs:42". The row opens the thread. The same link is on the cards
//! of the comments a person sent.

use gpui::Stateful;

use super::*;
use crate::app::review_comments_ui::lines_suffix;
use crate::review_comments::{Anchor, Side};
use crate::ui::style::control::{ControlExt, TipExt};

/// Stands for the place in a translated sentence while it is taken apart.
const PLACE: &str = "\u{0}";

#[derive(Clone, Copy)]
enum Action {
    Read,
    Comment,
    Reply,
    Resolve,
    Reopen,
}

/// The tools of Orbit's review extension.
pub(super) fn is_ours(name: &str) -> bool {
    matches!(
        name,
        "review_comments" | "review_comment" | "review_reply" | "review_resolve"
    )
}

fn action(tool: &ToolCall) -> Option<Action> {
    let reopens = || field(tool, "resolved").and_then(Value::as_bool) == Some(false);
    match tool.name.as_str() {
        "review_comments" => Some(Action::Read),
        "review_comment" => Some(Action::Comment),
        "review_reply" => Some(Action::Reply),
        "review_resolve" if reopens() => Some(Action::Reopen),
        "review_resolve" => Some(Action::Resolve),
        _ => None,
    }
}

/// What the call did, or else what it was asked to do.
fn field<'a>(tool: &'a ToolCall, key: &str) -> Option<&'a Value> {
    let from = |value: &'a Option<Value>| value.as_ref()?.get(key);
    from(&tool.details).or_else(|| from(&tool.args))
}

fn thread(tool: &ToolCall) -> Option<&str> {
    field(tool, "thread")?.as_str()
}

/// The path, and the lines as they follow it: the thread's, or what the call
/// itself says. Only the thread's id is left of a reply in a thread that is
/// gone.
fn place(tool: &ToolCall, links: Option<&ReviewThreadLinks>) -> (String, String) {
    let id = thread(tool);
    let known = links.zip(id).and_then(|(links, id)| links.places.get(id));
    if let Some(anchor) = known {
        return (anchor.path.clone(), lines_suffix(anchor));
    }
    let Some(path) = field(tool, "path").and_then(Value::as_str) else {
        return (id.unwrap_or("…").to_string(), String::new());
    };
    let line = |key: &str| u32::try_from(field(tool, key)?.as_u64()?).ok();
    let lines = line("start").or_else(|| line("line")).map(|start| {
        let end = line("end").or_else(|| line("endLine"));
        lines_suffix(&Anchor {
            path: String::new(),
            side: Side::New,
            start,
            end: end.unwrap_or(start),
            quote: Vec::new(),
        })
    });
    // A row is one line, whatever the call named.
    let path = path.replace(['\n', '\r'], " ");
    (path, lines.unwrap_or_default())
}

/// The label and the detail of a failed call's card.
pub(super) fn failure(
    tool: &ToolCall,
    links: Option<&ReviewThreadLinks>,
) -> Option<(String, String)> {
    let action = action(tool).filter(|_| tool.failed)?;
    let label = match action {
        Action::Read => return Some((tr!("transcript.review_read_failed"), String::new())),
        Action::Comment => tr!("transcript.review_comment_failed"),
        Action::Reply => tr!("transcript.review_reply_failed"),
        Action::Resolve => tr!("transcript.review_resolve_failed"),
        Action::Reopen => tr!("transcript.review_reopen_failed"),
    };
    let (path, lines) = place(tool, links);
    Some((label, format!("{path}{lines}")))
}

/// How far a call that has not failed got.
#[derive(Clone, Copy, PartialEq)]
enum Progress {
    Done,
    Running,
    /// It has no result and is not running, as when the run was stopped, or it
    /// waits for its turn. The row says only what the call is for.
    Unfinished,
}

fn progress(tool: &ToolCall, pulse: bool) -> Progress {
    if tool.output.is_some() {
        Progress::Done
    } else if pulse {
        Progress::Running
    } else {
        Progress::Unfinished
    }
}

/// The row's sentence, with [`PLACE`] where the path and lines go.
fn sentence(action: Action, progress: Progress) -> String {
    let verb = match action {
        Action::Read => tr!("transcript.review_read_action"),
        Action::Comment => tr!("transcript.review_comment_action"),
        Action::Reply => tr!("sidepane.comment_reply"),
        Action::Resolve => tr!("sidepane.comment_resolve"),
        Action::Reopen => tr!("sidepane.comment_reopen"),
    };
    let done = match (progress, action) {
        (Progress::Unfinished, Action::Read) => return verb,
        (Progress::Unfinished, _) => return format!("{verb} {PLACE}"),
        (progress, _) => progress == Progress::Done,
    };
    match (action, done) {
        (Action::Read, true) => tr!("transcript.review_read"),
        (Action::Read, false) => tr!("transcript.review_reading"),
        (Action::Comment, true) => tr!("transcript.review_commented", place = PLACE),
        (Action::Comment, false) => tr!("transcript.review_commenting", place = PLACE),
        (Action::Reply, true) => tr!("transcript.review_replied", place = PLACE),
        (Action::Reply, false) => tr!("transcript.review_replying", place = PLACE),
        (Action::Resolve, true) => tr!("transcript.review_resolved", place = PLACE),
        (Action::Resolve, false) => tr!("transcript.review_resolving", place = PLACE),
        (Action::Reopen, true) => tr!("transcript.review_reopened", place = PLACE),
        (Action::Reopen, false) => tr!("transcript.review_reopening", place = PLACE),
    }
}

/// `el` as the control that opens `thread` in Review. A press leaves the
/// keyboard where it is, as elsewhere in the transcript.
pub(super) fn opens(
    el: Stateful<gpui::Div>,
    name: String,
    thread: String,
    links: &ReviewThreadLinks,
    theme: &Theme,
) -> Stateful<gpui::Div> {
    let open = links.open.clone();
    el.role(gpui::Role::Button)
        .labelled_tip(name, tr!("composer.review_draft_show"))
        .tab_index(0)
        .focus_ring_reserved(theme)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| open(thread.clone(), window, cx))
}

/// The row of a call that has not failed; `None` for any other tool.
pub(super) fn render(
    tool: &ToolCall,
    pulse: bool,
    theme: Theme,
    key: (usize, usize),
    links: Option<&ReviewThreadLinks>,
) -> Option<AnyElement> {
    let action = action(tool)?;
    let progress = progress(tool, pulse);
    let sentence = sentence(action, progress);
    let (path, lines) = place(tool, links);
    let name = sentence.replace(PLACE, &format!("{path}{lines}"));
    let (before, after) = match sentence.split_once(PLACE) {
        Some((before, after)) => (before.to_string(), Some(after.to_string())),
        None => (sentence, None),
    };
    let working = progress == Progress::Running;
    let id = (key.0 as u64) << 16 | key.1 as u64;
    let words = |text: String| div().flex_none().child(text);
    let row = flat_activity_row(div(), &theme)
        .id(ElementId::NamedInteger("review-row".into(), id))
        .debug_selector(move || format!("review-row-{}-{}", key.0, key.1))
        .w_full()
        .min_w_0()
        .h(activity_row_height(&theme))
        .px(DynamicSpacing::Base08.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .text_size(TextSize::Default.px(&theme))
        .line_height(BufferLineHeight::Standard.relative())
        .text_color(theme.text_secondary)
        .child(activity_glyph(
            activity_icon(&tool.name),
            if working { theme.accent_text } else { theme.text_muted },
            &theme,
        ))
        .child(
            // The lines stay in view however long the path is.
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .font_weight(FontWeight::MEDIUM)
                .child(words(before))
                .children(after.map(|after| {
                    div()
                        .min_w_0()
                        .flex()
                        .child(div().min_w_0().truncate().child(path))
                        .child(words(lines))
                        .child(words(after))
                })),
        )
        .when(working, |row| {
            let spinner = crate::ui::prelude::spinner(
                ElementId::NamedInteger("review-row-spin".into(), id),
                IconSize::XSmall.px(&theme),
                theme.accent_text,
                theme,
            );
            row.child(activity_end_mark(
                move || format!("tool-state-{}-{}", key.0, key.1),
                spinner,
                &theme,
            ))
            // It has no caret, but leaves its place, as other calls do.
            .child(div().flex_none().w(IconSize::XSmall.px(&theme)))
        });
    // A call whose thread is gone, or that has none, leads nowhere.
    let target = links
        .zip(thread(tool))
        .filter(|(links, id)| links.places.contains_key(*id));
    Some(match target {
        Some((links, id)) => opens(row, name, id.to_string(), links, &theme)
            .lift(&theme, Lift::glass(&theme))
            .into_any_element(),
        None => row.into_any_element(),
    })
}

/// What the row of a call says.
#[cfg(test)]
pub(super) fn spoken(
    tool: &ToolCall,
    pulse: bool,
    links: Option<&ReviewThreadLinks>,
) -> Option<String> {
    let (path, lines) = place(tool, links);
    let sentence = sentence(action(tool)?, progress(tool, pulse));
    Some(sentence.replace(PLACE, &format!("{path}{lines}")))
}
