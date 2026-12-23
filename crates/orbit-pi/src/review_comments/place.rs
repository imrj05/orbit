//! Threads placed on the rows of a diff, and a range of rows made into an
//! anchor.

use std::collections::HashMap;

use super::{quote_line, Anchor, Side, MAX_LINES};
use crate::review::{self, LineKind};

/// Where each anchor shows. Values are indexes into the anchors given.
#[derive(Default)]
pub(crate) struct Placement {
    /// Snapshot line index to the anchors on that row.
    pub at: HashMap<usize, Vec<usize>>,
    /// File index to the anchors whose lines are known to have changed.
    pub outdated: HashMap<usize, Vec<usize>>,
    /// Anchors on files this view does not list, or on lines it cannot tell of.
    pub elsewhere: Vec<usize>,
}

/// Letters and digits that make a quote distinctive: enough that lines with the
/// same text are taken for the lines it was made on.
const DISTINCTIVE_CHARS: usize = 12;

/// Why a range of rows has no anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnchorError {
    NoLine,
    TooLong,
}

pub(crate) fn place(snapshot: &review::Snapshot, anchors: &[&Anchor]) -> Placement {
    // The copies of each anchored path, in listed order: a partly staged file
    // has one per section. One without rows is listed but says nothing.
    let mut copies: HashMap<&str, Vec<usize>> = anchors
        .iter()
        .map(|anchor| (anchor.path.as_str(), Vec::new()))
        .collect();
    let mut sides: HashMap<usize, [SideRows; 2]> = HashMap::new();
    for (file_index, file) in snapshot.files.iter().enumerate() {
        if let Some(listed) = copies.get_mut(file.path.as_str()) {
            listed.push(file_index);
            let side = |whole| SideRows {
                whole,
                ..SideRows::default()
            };
            sides.insert(file_index, file.whole.map(side));
        }
    }

    for (at, line) in snapshot.lines.iter().enumerate() {
        let Some([old, new]) = sides.get_mut(&line.file_index) else {
            continue;
        };
        // A hidden line shows on its gap row.
        let rows = match &line.kind {
            LineKind::Gap(gap) => gap.hidden_lines(),
            _ => std::slice::from_ref(line),
        };
        for row in rows {
            let (in_old, in_new) = match row.kind {
                LineKind::Context => (true, true),
                LineKind::Deletion => (true, false),
                LineKind::Addition => (false, true),
                _ => continue,
            };
            if in_old {
                old.push(row.old_line, at, &row.content);
            }
            if in_new {
                new.push(row.new_line, at, &row.content);
            }
        }
    }

    let mut placement = Placement::default();
    for (index, anchor) in anchors.iter().enumerate() {
        let listed = &copies[anchor.path.as_str()];
        let side = |file: &usize| &sides[file][anchor.side as usize];
        let mut rows = listed.iter().map(side);
        // The lines where they were, in any copy, before lines that moved. A
        // copy that does not show the lines may hold them as they were, so all
        // copies must be known to say that they moved or changed.
        let known = !snapshot.recorded && rows.clone().all(|rows| rows.covers(anchor));
        let found = rows.clone().find_map(|rows| rows.unmoved(anchor));
        let found = found.or_else(|| {
            if known {
                rows.find_map(|rows| rows.nearest(anchor))
            } else {
                only_match(rows, anchor)
            }
        });
        if let Some(at) = found {
            placement.at.entry(at).or_default().push(index);
        } else if let Some(&file) = listed.first().filter(|_| known) {
            placement.outdated.entry(file).or_default().push(index);
        } else {
            placement.elsewhere.push(index);
        }
    }
    placement
}

/// The row of the anchor's last line, among lines that are not all known. The
/// same text may be other code there: it counts only if it is distinctive and
/// stands there once over all copies.
fn only_match<'a>(
    copies: impl Iterator<Item = &'a SideRows>,
    anchor: &'a Anchor,
) -> Option<usize> {
    let letters = |line: &String| line.chars().filter(|c| c.is_alphanumeric()).count();
    if anchor.quote.iter().map(letters).sum::<usize>() < DISTINCTIVE_CHARS {
        return None;
    }
    let mut found = copies.flat_map(|rows| rows.ends(anchor).map(|end| rows.rows[end].1));
    let at = found.next()?;
    found.next().is_none().then_some(at)
}

/// The anchor for `side` of rows `from..=to`, or why there is none. The drag
/// began on `from`; `to` may be above it.
pub(crate) fn anchor_for(
    snapshot: &review::Snapshot,
    from: usize,
    to: usize,
    side: Side,
) -> Result<Anchor, AnchorError> {
    let first = snapshot.lines.get(from).ok_or(AnchorError::NoLine)?;
    let number_of = |line: &review::Line| match side {
        Side::Old => line.old_line,
        Side::New => line.new_line,
    };
    let path = &snapshot
        .files
        .get(first.file_index)
        .ok_or(AnchorError::NoLine)?
        .path;
    // The prompt format writes the path on one line.
    if number_of(first).is_none() || path.contains('\n') {
        return Err(AnchorError::NoLine);
    }

    // Walk towards `to`, no further than the file's own rows.
    let mut last = from;
    while last != to {
        let next = if to > from { last + 1 } else { last - 1 };
        match snapshot.lines.get(next).map(|line| &line.kind) {
            None | Some(LineKind::FileHeader | LineKind::SectionHeader { .. }) => break,
            Some(_) => last = next,
        }
    }

    let (mut start, mut end) = (0, 0);
    let mut quote = Vec::new();
    for line in &snapshot.lines[from.min(last)..=from.max(last)] {
        let rows = match &line.kind {
            // A compact patch counts these lines but did not keep them.
            LineKind::Gap(gap) if gap.count() > 0 && !gap.is_expandable() => {
                return Err(AnchorError::NoLine)
            }
            LineKind::Gap(gap) => gap.hidden_lines(),
            _ => std::slice::from_ref(line),
        };
        for row in rows {
            let Some(number) = number_of(row) else {
                continue;
            };
            if quote.is_empty() {
                start = number;
            } else if number != end + 1 {
                // Hunks that do not join up cannot be quoted as one range.
                return Err(AnchorError::NoLine);
            }
            end = number;
            quote.push(quote_line(&row.content));
        }
    }
    if quote.len() > MAX_LINES {
        return Err(AnchorError::TooLong);
    }
    Ok(Anchor {
        path: path.clone(),
        side,
        start,
        end,
        quote,
    })
}

/// The numbered lines of one side of one file, indexed by their text.
#[derive(Default)]
struct SideRows {
    /// In file order: line number, row it shows on, text.
    rows: Vec<(u32, usize, String)>,
    by_text: HashMap<String, Vec<usize>>,
    /// These are all lines of the file.
    whole: bool,
    /// Some lines came without a number, from an edit whose place was not
    /// recorded. The numbers of the others may be from before it.
    unnumbered: bool,
}

impl SideRows {
    fn push(&mut self, number: Option<u32>, at: usize, content: &str) {
        let Some(number) = number else {
            self.unnumbered = true;
            return;
        };
        let text = quote_line(content);
        self.by_text
            .entry(text.clone())
            .or_default()
            .push(self.rows.len());
        self.rows.push((number, at, text));
    }

    /// The row of the anchor's last line, if the whole quote still stands at
    /// its numbers.
    fn unmoved(&self, anchor: &Anchor) -> Option<usize> {
        self.ends(anchor)
            .find(|&end| self.rows[end].0 == anchor.end)
            .map(|end| self.rows[end].1)
    }

    /// Whether the lines the anchor was made on are known here, whatever they
    /// say now.
    fn covers(&self, anchor: &Anchor) -> bool {
        if self.whole {
            return true;
        }
        let first = self.rows.partition_point(|row| row.0 < anchor.start);
        // The numbers rise by at least one from row to row.
        let last = first + anchor.end.saturating_sub(anchor.start) as usize;
        let number = |at: usize| self.rows.get(at).map(|row| row.0);
        !self.unnumbered && number(first) == Some(anchor.start) && number(last) == Some(anchor.end)
    }

    /// The row of the anchor's last line in the place nearest to its numbers
    /// where the whole quote stands.
    fn nearest(&self, anchor: &Anchor) -> Option<usize> {
        self.ends(anchor)
            .min_by_key(|&end| {
                let number = self.rows[end].0;
                (number.abs_diff(anchor.end), number)
            })
            .map(|end| self.rows[end].1)
    }

    /// The positions in `rows` where the whole quote ends.
    fn ends<'a>(&'a self, anchor: &'a Anchor) -> impl Iterator<Item = usize> + 'a {
        let last = anchor.quote.last().and_then(|line| self.by_text.get(line));
        last.into_iter()
            .flatten()
            .copied()
            .filter(|&end| self.stands_together(end, &anchor.quote))
    }

    /// Whether the lines up to `end` are `quote`, with consecutive numbers.
    fn stands_together(&self, end: usize, quote: &[String]) -> bool {
        let Some(start) = (end + 1).checked_sub(quote.len()) else {
            return false;
        };
        let lines = &self.rows[start..=end];
        lines.iter().zip(quote).all(|(line, text)| line.2 == *text)
            && lines.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{
        parse_collected, parse_sections, ExpansionDirection, SectionInput, Snapshot, Source,
        MAX_RENDERED_DIFF_LINES,
    };

    /// The anchor on the side row `from` is on in the unified diff.
    fn anchor_for(snapshot: &Snapshot, from: usize, to: usize) -> Result<Anchor, AnchorError> {
        let removed = matches!(
            snapshot.lines.get(from),
            Some(line) if matches!(line.kind, LineKind::Deletion)
        );
        let side = if removed { Side::Old } else { Side::New };
        super::anchor_for(snapshot, from, to, side)
    }

    /// A patch of one hunk in `path`; each row starts with its diff marker.
    fn patch(path: &str, old_start: u32, new_start: u32, rows: &[&str]) -> String {
        format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{}",
            hunk(old_start, new_start, rows)
        )
    }

    fn hunk(old_start: u32, new_start: u32, rows: &[&str]) -> String {
        let count = |other| rows.iter().filter(|row| !row.starts_with(other)).count();
        let (old, new) = (count('+'), count('-'));
        let mut hunk = format!("@@ -{old_start},{old} +{new_start},{new} @@\n");
        for row in rows {
            hunk.push_str(row);
            hunk.push('\n');
        }
        hunk
    }

    /// The diff of a file whose lines are all in `patch`.
    fn snapshot(patch: &str) -> Snapshot {
        parse_collected(Source::Uncommitted, "1\t1\tsrc/lib.rs\n", patch, true)
    }

    /// The diff of a file of which `patch` holds only the hunks, as over SSH.
    fn compact(patch: &str) -> Snapshot {
        parse_collected(Source::Uncommitted, "1\t1\tsrc/lib.rs\n", patch, false)
    }

    /// The whole of a file whose lines are `line N`, with line 30 changed, so
    /// that lines 1 to 26 are hidden.
    fn long_patch() -> String {
        let mut rows: Vec<String> = (1..30).map(|n| format!(" line {n}")).collect();
        rows.push("-before".into());
        rows.push("+after".into());
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        patch("src/lib.rs", 1, 1, &rows)
    }

    fn anchor(side: Side, start: u32, quote: &[&str]) -> Anchor {
        Anchor {
            path: "src/lib.rs".into(),
            side,
            start,
            end: start + quote.len() as u32 - 1,
            quote: quote.iter().map(|line| line.to_string()).collect(),
        }
    }

    fn row(snapshot: &Snapshot, content: &str) -> usize {
        snapshot
            .lines
            .iter()
            .position(|line| line.content == content)
            .unwrap()
    }

    fn gap(snapshot: &Snapshot) -> usize {
        snapshot
            .lines
            .iter()
            .position(|line| matches!(line.kind, LineKind::Gap(_)))
            .unwrap()
    }

    #[test]
    fn a_thread_sits_at_its_line() {
        let snapshot = snapshot(&patch("src/lib.rs", 1, 1, &[" a", "+b", "+c"]));
        let one = anchor(Side::New, 2, &["b"]);
        let range = anchor(Side::New, 2, &["b", "c"]);
        let placed = place(&snapshot, &[&one, &range]);
        assert_eq!(placed.at.len(), 2);
        assert_eq!(placed.at[&row(&snapshot, "b")], [0]);
        assert_eq!(placed.at[&row(&snapshot, "c")], [1]);
        assert!(placed.outdated.is_empty());
        assert!(placed.elsewhere.is_empty());
    }

    #[test]
    fn a_moved_line_takes_its_thread_along() {
        let snapshot = snapshot(&patch("src/lib.rs", 8, 8, &[" x", " a", " b"]));
        let moved = anchor(Side::New, 2, &["a", "b"]);
        let placed = place(&snapshot, &[&moved]);
        assert_eq!(placed.at[&row(&snapshot, "b")], [0]);
    }

    #[test]
    fn a_range_that_no_longer_stands_together_is_outdated() {
        let snapshot = snapshot(&patch("src/lib.rs", 8, 8, &[" a", "+new", " b"]));
        let split = anchor(Side::New, 2, &["a", "b"]);
        let placed = place(&snapshot, &[&split]);
        assert!(placed.at.is_empty());
        assert_eq!(placed.outdated[&0], [0]);
    }

    #[test]
    fn repeated_text_goes_to_the_nearest_match() {
        let mut rows = vec![" x"; 41];
        rows[9] = " }";
        rows[39] = " }";
        let snapshot = snapshot(&patch("src/lib.rs", 1, 1, &rows));
        let at_line = |number| {
            snapshot
                .lines
                .iter()
                .position(|line| line.new_line == Some(number))
                .unwrap()
        };
        let near_the_second = anchor(Side::New, 38, &["}"]);
        let halfway = anchor(Side::New, 25, &["}"]);
        let placed = place(&snapshot, &[&near_the_second, &halfway]);
        assert_eq!(placed.at[&at_line(40)], [0]);
        // A tie goes to the earlier match.
        assert_eq!(placed.at[&at_line(10)], [1]);
    }

    #[test]
    fn a_crlf_line_still_matches() {
        let mut snapshot = snapshot(&patch("src/lib.rs", 1, 1, &[" a", "+b"]));
        for line in &mut snapshot.lines {
            line.content.push('\r');
        }
        let one = anchor(Side::New, 2, &["b"]);
        let placed = place(&snapshot, &[&one]);
        assert_eq!(placed.at[&row(&snapshot, "b\r")], [0]);
        assert_eq!(
            anchor_for(&snapshot, row(&snapshot, "b\r"), row(&snapshot, "b\r")),
            Ok(one)
        );
    }

    fn partly_staged(staged: &str, changes: &str) -> Snapshot {
        let section = |label: &str, patch| SectionInput {
            label: label.into(),
            icon: None,
            numstat: "1\t1\tsrc/lib.rs\n",
            patch,
            complete_context: true,
        };
        parse_sections(
            Source::Uncommitted,
            &[section("Staged", staged), section("Changes", changes)],
        )
    }

    #[test]
    fn a_partly_staged_file_shows_a_thread_once() {
        let snapshot = partly_staged(
            &patch("src/lib.rs", 1, 1, &["+staged", " both"]),
            &patch("src/lib.rs", 1, 1, &["+changed", " both", "+later"]),
        );
        let in_both = anchor(Side::New, 2, &["both"]);
        let in_the_second = anchor(Side::New, 3, &["later"]);
        let gone = anchor(Side::New, 3, &["gone"]);
        let placed = place(&snapshot, &[&in_both, &in_the_second, &gone]);
        assert_eq!(placed.at.len(), 2);
        assert_eq!(placed.at[&row(&snapshot, "both")], [0]);
        assert_eq!(placed.at[&row(&snapshot, "later")], [1]);
        assert_eq!(placed.outdated.len(), 1);
        assert_eq!(placed.outdated[&0], [2]);
    }

    #[test]
    fn context_revealed_in_a_later_section_belongs_to_its_file() {
        let long = long_patch();
        let mut snapshot = partly_staged(&patch("src/lib.rs", 90, 90, &["+staged"]), &long);
        snapshot
            .expand_gap(gap(&snapshot), ExpansionDirection::All)
            .unwrap();
        let revealed = row(&snapshot, "line 5");
        assert_eq!(snapshot.lines[revealed].file_index, 1);
        let five = anchor(Side::New, 5, &["line 5"]);
        let placed = place(&snapshot, &[&five]);
        assert_eq!(placed.at[&revealed], [0]);
        assert_eq!(anchor_for(&snapshot, revealed, revealed), Ok(five));
    }

    #[test]
    fn a_rewritten_range_with_the_same_last_line_is_outdated() {
        let snapshot = snapshot(&patch("src/lib.rs", 10, 10, &["+new", "+other", " }"]));
        let rewritten = anchor(Side::New, 10, &["old", "body", "}"]);
        let placed = place(&snapshot, &[&rewritten]);
        assert!(placed.at.is_empty());
        assert_eq!(placed.outdated[&0], [0]);
    }

    #[test]
    fn a_moved_range_is_not_held_back_by_its_last_line() {
        let mut rows = vec![" x"; 13];
        rows[2] = " }"; // line 12, where the block used to end
        rows[10] = " fn f() {";
        rows[11] = " body";
        rows[12] = " }"; // line 22
        let snapshot = snapshot(&patch("src/lib.rs", 10, 10, &rows));
        let block = anchor(Side::New, 10, &["fn f() {", "body", "}"]);
        let end = snapshot
            .lines
            .iter()
            .position(|line| line.new_line == Some(22))
            .unwrap();
        assert_eq!(place(&snapshot, &[&block]).at[&end], [0]);
    }

    #[test]
    fn an_exact_line_in_a_later_copy_beats_a_moved_one_in_an_earlier_copy() {
        let snapshot = partly_staged(
            &patch("src/lib.rs", 10, 10, &["+}"]),
            &patch("src/lib.rs", 40, 40, &["+}"]),
        );
        let at_forty = anchor(Side::New, 40, &["}"]);
        let second = snapshot
            .lines
            .iter()
            .position(|line| line.new_line == Some(40))
            .unwrap();
        let placed = place(&snapshot, &[&at_forty]);
        assert_eq!(placed.at.len(), 1);
        assert_eq!(placed.at[&second], [0]);
    }

    #[test]
    fn a_changed_line_is_outdated_under_its_file() {
        let snapshot = snapshot(&patch("src/lib.rs", 1, 1, &[" a", "-b", "+B"]));
        let changed = anchor(Side::New, 2, &["b"]);
        let placed = place(&snapshot, &[&changed]);
        assert!(placed.at.is_empty());
        assert_eq!(placed.outdated[&0], [0]);
        assert!(placed.elsewhere.is_empty());
    }

    #[test]
    fn a_file_not_listed_goes_elsewhere() {
        let snapshot = snapshot(&patch("src/lib.rs", 1, 1, &["+a"]));
        let mut other = anchor(Side::New, 1, &["a"]);
        other.path = "src/other.rs".into();
        let placed = place(&snapshot, &[&other]);
        assert!(placed.at.is_empty());
        assert!(placed.outdated.is_empty());
        assert_eq!(placed.elsewhere, [0]);
    }

    #[test]
    fn a_file_without_rows_goes_elsewhere() {
        // Listed by numstat with no patch body, so it has no header to sit under.
        let snapshot = snapshot("");
        let one = anchor(Side::New, 1, &["a"]);
        assert_eq!(place(&snapshot, &[&one]).elsewhere, [0]);
    }

    #[test]
    fn old_and_new_sides_do_not_mix() {
        let snapshot = snapshot(&patch("src/lib.rs", 1, 1, &["-gone", "+came", " kept"]));
        let old = anchor(Side::Old, 1, &["gone"]);
        let new = anchor(Side::New, 1, &["came"]);
        let wrong_new = anchor(Side::New, 1, &["gone"]);
        let wrong_old = anchor(Side::Old, 1, &["came"]);
        let context_old = anchor(Side::Old, 2, &["kept"]);
        let context_new = anchor(Side::New, 2, &["kept"]);
        let placed = place(
            &snapshot,
            &[
                &old,
                &new,
                &wrong_new,
                &wrong_old,
                &context_old,
                &context_new,
            ],
        );
        assert_eq!(placed.at[&row(&snapshot, "gone")], [0]);
        assert_eq!(placed.at[&row(&snapshot, "came")], [1]);
        assert_eq!(placed.at[&row(&snapshot, "kept")], [4, 5]);
        assert_eq!(placed.outdated[&0], [2, 3]);
    }

    #[test]
    fn a_thread_in_hidden_context_sits_on_the_gap_row() {
        let long = long_patch();
        let snapshot = parse_collected(Source::Uncommitted, "1\t1\tsrc/lib.rs\n", &long, true);
        let at_its_number = anchor(Side::New, 5, &["line 5"]);
        let moved = anchor(Side::New, 100, &["line 6", "line 7"]);
        let placed = place(&snapshot, &[&at_its_number, &moved]);
        assert_eq!(placed.at[&gap(&snapshot)], [0, 1]);
    }

    #[test]
    fn a_range_over_hidden_lines_includes_them() {
        let long = long_patch();
        let snapshot = parse_collected(Source::Uncommitted, "1\t1\tsrc/lib.rs\n", &long, true);
        let from = row(&snapshot, "after");
        let made = anchor_for(&snapshot, from, gap(&snapshot)).unwrap();
        assert_eq!((made.start, made.end), (1, 30));
        assert_eq!(made.quote.len(), 30);
        assert_eq!(made.quote[0], "line 1");
        assert_eq!(made.quote[29], "after");
    }

    #[test]
    fn a_range_over_lines_that_were_not_kept_has_no_anchor() {
        let mut two_hunks = patch("src/lib.rs", 1, 1, &["+a"]);
        two_hunks.push_str("@@ -9 +10 @@\n+b\n");
        let snapshot = compact(&two_hunks);
        assert_eq!(
            anchor_for(&snapshot, row(&snapshot, "a"), row(&snapshot, "b")),
            Err(AnchorError::NoLine)
        );
    }

    #[test]
    fn a_range_over_fifty_lines_is_refused() {
        let rows: Vec<String> = (1..=MAX_LINES + 1).map(|n| format!("+line {n}")).collect();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let snapshot = snapshot(&patch("src/lib.rs", 1, 1, &rows));
        let first = row(&snapshot, "line 1");
        assert_eq!(
            anchor_for(&snapshot, first, first + MAX_LINES - 1)
                .unwrap()
                .end,
            MAX_LINES as u32
        );
        assert_eq!(
            anchor_for(&snapshot, first, first + MAX_LINES),
            Err(AnchorError::TooLong)
        );
    }

    #[test]
    fn a_row_without_a_number_has_no_anchor() {
        let one_file = snapshot(&patch("src/lib.rs", 1, 1, &["+a"]));
        // The file header, and a row past the end.
        assert_eq!(anchor_for(&one_file, 0, 0), Err(AnchorError::NoLine));
        assert_eq!(anchor_for(&one_file, 99, 99), Err(AnchorError::NoLine));
    }

    #[test]
    fn a_path_with_a_newline_has_no_anchor() {
        let mut snapshot = snapshot(&patch("src/lib.rs", 1, 1, &["+a"]));
        snapshot.files[0].path = "src/two\nlines.rs".into();
        let a = row(&snapshot, "a");
        assert_eq!(anchor_for(&snapshot, a, a), Err(AnchorError::NoLine));
    }

    #[test]
    fn a_range_stops_at_the_files_edge() {
        let mut two_files = patch("src/lib.rs", 1, 1, &["+a", "+b"]);
        two_files.push_str(&patch("src/other.rs", 1, 1, &["+c"]));
        let snapshot = snapshot(&two_files);
        let (a, b, c) = (
            row(&snapshot, "a"),
            row(&snapshot, "b"),
            row(&snapshot, "c"),
        );
        let down = anchor_for(&snapshot, a, c).unwrap();
        assert_eq!((down.path.as_str(), down.end), ("src/lib.rs", 2));
        assert_eq!(down.quote, ["a", "b"]);
        let up = anchor_for(&snapshot, c, b).unwrap();
        assert_eq!(up.path, "src/other.rs");
        assert_eq!(up.quote, ["c"]);
    }

    #[test]
    fn an_unchanged_line_can_be_anchored_on_its_old_side() {
        let snapshot = snapshot(&patch("src/lib.rs", 4, 9, &[" a", "+new", " b"]));
        let (a, b) = (row(&snapshot, "a"), row(&snapshot, "b"));
        assert_eq!(
            super::anchor_for(&snapshot, a, b, Side::Old),
            Ok(anchor(Side::Old, 4, &["a", "b"]))
        );
        let added = row(&snapshot, "new");
        assert_eq!(
            super::anchor_for(&snapshot, added, added, Side::Old),
            Err(AnchorError::NoLine)
        );
    }

    #[test]
    fn a_drag_backwards_gives_the_same_range() {
        let snapshot = snapshot(&patch("src/lib.rs", 4, 4, &[" a", "-b", "+B", " c"]));
        let (a, c) = (row(&snapshot, "a"), row(&snapshot, "c"));
        let new = anchor(Side::New, 4, &["a", "B", "c"]);
        assert_eq!(anchor_for(&snapshot, a, c), Ok(new.clone()));
        assert_eq!(anchor_for(&snapshot, c, a), Ok(new));
        // Starting on the removed line picks the old side.
        assert_eq!(
            anchor_for(&snapshot, row(&snapshot, "b"), a),
            Ok(anchor(Side::Old, 4, &["a", "b"]))
        );
    }

    /// Where one anchor went: its row, or the list it is on.
    #[derive(Debug, PartialEq)]
    enum Went {
        Row(usize),
        Outdated(usize),
        Elsewhere,
    }

    fn went(snapshot: &Snapshot, anchor: &Anchor) -> Went {
        let placed = place(snapshot, &[anchor]);
        let count = placed.at.len() + placed.outdated.len() + placed.elsewhere.len();
        assert_eq!(count, 1, "in one place");
        if let Some(row) = placed.at.keys().next() {
            Went::Row(*row)
        } else if let Some(file) = placed.outdated.keys().next() {
            Went::Outdated(*file)
        } else {
            Went::Elsewhere
        }
    }

    /// Two hunks, at lines 40 and 201 of a longer file.
    fn two_hunks() -> String {
        let mut diff = patch("src/lib.rs", 40, 40, &[" let a = 1;", " }", "+new", " end"]);
        diff.push_str(&hunk(200, 201, &[" }", "-old", "+other"]));
        diff
    }

    #[test]
    fn a_thread_between_the_hunks_of_a_compact_diff_is_elsewhere() {
        let diff = compact(&two_hunks());
        for side in [Side::Old, Side::New] {
            // Reproduced over SSH: this one went to line 41.
            assert_eq!(went(&diff, &anchor(side, 120, &["}"])), Went::Elsewhere);
            // Lines the diff does not show may well be as they were.
            let distinct = anchor(side, 120, &["let height = room.height;"]);
            assert_eq!(went(&diff, &distinct), Went::Elsewhere);
        }
        // Half of it is on show.
        let across = anchor(Side::New, 43, &["end", "after the hunk"]);
        assert_eq!(went(&diff, &across), Went::Elsewhere);
    }

    #[test]
    fn a_line_at_its_number_in_a_compact_diff_keeps_its_thread() {
        let diff = compact(&two_hunks());
        let brace = anchor(Side::New, 41, &["}"]);
        assert_eq!(went(&diff, &brace), Went::Row(row(&diff, "}")));
    }

    #[test]
    fn lines_a_compact_diff_shows_are_judged_as_in_a_whole_file() {
        let diff = compact(&two_hunks());
        let changed = anchor(Side::New, 42, &["gone"]);
        assert_eq!(went(&diff, &changed), Went::Outdated(0));
        // "end" was at line 42 before a line came in above it.
        let pushed = anchor(Side::New, 42, &["end"]);
        assert_eq!(went(&diff, &pushed), Went::Row(row(&diff, "end")));
    }

    #[test]
    fn a_distinctive_line_shifted_out_of_a_compact_hunk_is_found() {
        let line = " let width = room.width;";
        let diff = compact(&patch("src/lib.rs", 40, 340, &[line, "+new", " }"]));
        let at = |quote: &[&str]| went(&diff, &anchor(Side::New, 40, quote));
        assert_eq!(
            at(&["let width = room.width;"]),
            Went::Row(row(&diff, "let width = room.width;"))
        );
        // Too little to go by, although each stands there once.
        assert_eq!(at(&["new"]), Went::Elsewhere);
        assert_eq!(at(&["}"]), Went::Elsewhere);
        // The whole quote counts, over all its lines.
        assert_eq!(
            at(&["let width = room.width;", "new", "}"]),
            Went::Row(row(&diff, "}"))
        );

        let twice = compact(&patch("src/lib.rs", 40, 340, &[line, "+new", line]));
        let repeated = anchor(Side::New, 40, &["let width = room.width;"]);
        assert_eq!(went(&twice, &repeated), Went::Elsewhere);
    }

    #[test]
    fn twelve_letters_or_digits_are_distinctive() {
        let diff = compact(&patch(
            "src/lib.rs",
            40,
            340,
            &["+abcdef(12345);", "+abcdef(123456);"],
        ));
        let at = |quote: &str| went(&diff, &anchor(Side::New, 40, &[quote]));
        assert_eq!(at("abcdef(12345);"), Went::Elsewhere);
        assert_eq!(
            at("abcdef(123456);"),
            Went::Row(row(&diff, "abcdef(123456);"))
        );
    }

    #[test]
    fn a_file_cut_at_the_row_cap_is_not_whole() {
        let rows: Vec<String> = (1..=MAX_RENDERED_DIFF_LINES + 10)
            .map(|n| {
                if n == 9 {
                    "+}".into()
                } else {
                    format!("+line {n}")
                }
            })
            .collect();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let mut diff = patch("src/first.rs", 0, 1, &["+first"]);
        diff.push_str(&patch("src/lib.rs", 0, 1, &rows));
        let diff = snapshot(&diff);
        assert!(diff.truncated);
        let below = MAX_RENDERED_DIFF_LINES as u32 + 5;
        assert_eq!(
            went(&diff, &anchor(Side::New, below, &["}"])),
            Went::Elsewhere
        );
        assert_eq!(
            went(&diff, &anchor(Side::New, 5, &["gone"])),
            Went::Outdated(0)
        );
        // The file before the cut has all its lines.
        let mut first = anchor(Side::New, 5, &["gone"]);
        first.path = "src/first.rs".into();
        assert_eq!(went(&diff, &first), Went::Outdated(1));
    }

    /// The host cuts a long diff between lines, so a new file can end early.
    #[test]
    fn a_new_file_is_whole_unless_its_hunk_was_cut() {
        let added = |header: &str| {
            compact(&format!(
                "diff --git a/src/lib.rs b/src/lib.rs\nnew file mode 100644\n\
                 --- /dev/null\n+++ b/src/lib.rs\n{header}\n+one\n+two\n"
            ))
        };
        let gone = anchor(Side::New, 5, &["gone"]);
        assert_eq!(went(&added("@@ -0,0 +1,2 @@"), &gone), Went::Outdated(0));
        assert_eq!(went(&added("@@ -0,0 +1,9 @@"), &gone), Went::Elsewhere);
    }

    #[test]
    fn a_file_listed_for_its_mode_alone_shows_no_line() {
        let diff =
            snapshot("diff --git a/src/lib.rs b/src/lib.rs\nold mode 100644\nnew mode 100755\n");
        assert_eq!(went(&diff, &anchor(Side::New, 1, &["a"])), Went::Elsewhere);
    }

    #[test]
    fn rows_without_numbers_place_nothing_and_outdate_nothing() {
        let header = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n";
        let edits = snapshot(&format!(
            "{header}@@\n let width = room.width;\n-old\n+changed line of code\n"
        ));
        // A file that was written and then edited: the numbers are from before.
        let mixed = snapshot(&format!(
            "{header}@@ -0,0 +1,2 @@\n+one\n+two\n@@\n-two\n+a line of code\n"
        ));
        for quote in ["let width = room.width;", "changed line of code", "gone"] {
            for side in [Side::Old, Side::New] {
                assert_eq!(
                    went(&edits, &anchor(side, 1, &[quote])),
                    Went::Elsewhere,
                    "{quote}"
                );
            }
        }
        assert_eq!(
            went(&mixed, &anchor(Side::New, 2, &["a line of code"])),
            Went::Elsewhere
        );
        assert_eq!(
            went(&mixed, &anchor(Side::New, 9, &["gone"])),
            Went::Elsewhere
        );
        assert_eq!(
            went(&mixed, &anchor(Side::New, 1, &["one"])),
            Went::Row(row(&mixed, "one"))
        );
    }

    /// A partly staged file over SSH: each copy has only its hunks.
    fn compact_copies(staged: &str, changes: &str) -> Snapshot {
        let section = |label: &str, patch| SectionInput {
            label: label.into(),
            icon: None,
            numstat: "1\t1\tsrc/lib.rs\n",
            patch,
            complete_context: false,
        };
        parse_sections(
            Source::Uncommitted,
            &[section("Staged", staged), section("Changes", changes)],
        )
    }

    #[test]
    fn a_copy_that_does_not_show_the_lines_keeps_a_thread_from_being_judged() {
        let staged = patch("src/lib.rs", 118, 118, &[" a", "+b", " other", " }", " c"]);
        let changes = patch("src/lib.rs", 40, 40, &["+changed", " }"]);
        let diff = compact_copies(&staged, &changes);
        // Reproduced over SSH: this one went to line 121 of the staged copy.
        assert_eq!(went(&diff, &anchor(Side::New, 120, &["}"])), Went::Elsewhere);
        for line in [40, 90, 120] {
            let gone = anchor(Side::New, line, &["gone"]);
            assert_eq!(went(&diff, &gone), Went::Elsewhere, "{line}");
        }
        // At its own line in the second copy, before a move in the first.
        let second = diff.lines.iter().position(|line| line.new_line == Some(41));
        assert_eq!(
            went(&diff, &anchor(Side::New, 41, &["}"])),
            Went::Row(second.unwrap())
        );
    }

    #[test]
    fn copies_that_all_show_the_lines_judge_a_thread() {
        let staged = patch("src/lib.rs", 40, 40, &["+staged", " }", " end"]);
        let changes = patch("src/lib.rs", 40, 40, &["+changed", " }", " end"]);
        let diff = compact_copies(&staged, &changes);
        assert_eq!(
            went(&diff, &anchor(Side::New, 40, &["gone"])),
            Went::Outdated(0)
        );
        assert_eq!(
            went(&diff, &anchor(Side::New, 40, &["end"])),
            Went::Row(row(&diff, "end"))
        );
    }

    #[test]
    fn a_distinctive_line_counts_once_over_all_copies() {
        let line = " let width = room.width;";
        let moved = anchor(Side::New, 40, &["let width = room.width;"]);
        let with = patch("src/lib.rs", 340, 340, &["+new", line]);
        let without = patch("src/lib.rs", 40, 40, &["+changed", " }"]);
        for (staged, changes) in [(&with, &without), (&without, &with)] {
            let diff = compact_copies(staged, changes);
            assert_eq!(
                went(&diff, &moved),
                Went::Row(row(&diff, "let width = room.width;"))
            );
        }
        let later = patch("src/lib.rs", 360, 360, &["+new", line]);
        assert_eq!(
            went(&compact_copies(&with, &later), &moved),
            Went::Elsewhere
        );
    }

    /// A copy cut from a very large diff is listed, but says nothing.
    #[test]
    fn a_copy_without_rows_is_not_known() {
        let diff = partly_staged(&patch("src/lib.rs", 1, 1, &[" a", "+b", " }"]), "");
        assert_eq!(diff.files.len(), 2);
        for text in ["gone", "}"] {
            assert_eq!(
                went(&diff, &anchor(Side::New, 2, &[text])),
                Went::Elsewhere,
                "{text}"
            );
        }
        assert_eq!(
            went(&diff, &anchor(Side::New, 2, &["b"])),
            Went::Row(row(&diff, "b"))
        );
    }

    /// The text of a recorded write is not the file: a command can have changed
    /// it since.
    #[test]
    fn a_recorded_write_only_places_threads() {
        let patch = patch(
            "src/lib.rs",
            0,
            1,
            &["+one", "+}", "+let width = room.width;", "+two"],
        );
        let mut diff = snapshot(&patch);
        assert_eq!(
            went(&diff, &anchor(Side::New, 1, &["gone"])),
            Went::Outdated(0)
        );
        diff.mark_recorded();
        for (line, text) in [(1, "gone"), (9, "gone"), (1, "}")] {
            assert_eq!(
                went(&diff, &anchor(Side::New, line, &[text])),
                Went::Elsewhere,
                "{text} at {line}"
            );
        }
        assert_eq!(
            went(&diff, &anchor(Side::New, 2, &["}"])),
            Went::Row(row(&diff, "}"))
        );
        assert_eq!(
            went(&diff, &anchor(Side::New, 9, &["let width = room.width;"])),
            Went::Row(row(&diff, "let width = room.width;"))
        );
    }

    #[test]
    fn a_thread_on_hidden_context_of_a_whole_file_stays_placed_or_outdated() {
        let diff = snapshot(&long_patch());
        assert_eq!(
            went(&diff, &anchor(Side::New, 5, &["line 5"])),
            Went::Row(gap(&diff))
        );
        assert_eq!(
            went(&diff, &anchor(Side::New, 5, &["gone"])),
            Went::Outdated(0)
        );
        assert_eq!(
            went(&diff, &anchor(Side::Old, 400, &["gone"])),
            Went::Outdated(0)
        );
    }
}
