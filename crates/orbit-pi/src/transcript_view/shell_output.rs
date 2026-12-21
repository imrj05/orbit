//! Display-only shell output. Fall back to the original for mixed or oversized output.
use super::*;

// A separate slot in the per-card section state, independent of folding.
pub(super) const RAW: u8 = 4;
// Explicitly closed while the global tool preference is Expanded.
pub(super) const CLOSED: u8 = 5;

pub(super) fn exit_code(tool: &ToolCall) -> Option<i64> {
    if !tool.failed {
        return None;
    }
    if let Some(code) = tool.details.as_ref().and_then(|d| d.get("exitCode")) {
        return code.as_i64().filter(|&code| code != 0);
    }
    let output = tool.output.as_ref()?;
    let text = output.as_str().or_else(|| {
        output
            .get("content")?
            .as_array()?
            .iter()
            .rev()
            .find_map(|block| block.get("text")?.as_str())
    })?;
    text.trim_end()
        .rsplit('\n')
        .next()?
        .strip_prefix("Command exited with code ")?
        .parse()
        .ok()
        .filter(|&code| code != 0)
}

pub(super) fn status(tool: &ToolCall, key: (usize, usize), theme: Theme) -> impl IntoElement {
    let label = exit_code(tool).map_or_else(
        || tr!("transcript.shell_failed"),
        |code| tr!("transcript.shell_exit", code = code),
    );
    div()
        .debug_selector(move || format!("shell-status-{}-{}", key.0, key.1))
        .flex_none()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base04.px(&theme))
        .text_size(TextSize::XSmall.px(&theme))
        .text_color(theme.error)
        .child(glyph(
            "icons/circle-x.svg",
            IconSize::XSmall.px(&theme),
            theme.error,
        ))
        .child(label)
}

pub(super) fn mode_switch(
    key: (usize, usize),
    raw: bool,
    state: ExpandedSections,
    scroller: MessageScrollerState,
    theme: Theme,
    opacity: f32,
    summary: Option<&str>,
) -> AnyElement {
    let toggle: ActivityToggleFn = Rc::new(move |cx| {
        let slot = (key.0, key.1, RAW);
        let mut sections = state.borrow_mut();
        if !sections.remove(&slot) {
            sections.insert(slot);
        }
        drop(sections);
        scroller.remeasure_toggle(key.0);
        cx.stop_propagation();
        cx.refresh_windows();
    });
    let (name, icon, mut tip) = if raw {
        (
            "formatted",
            "icons/tools/code.svg",
            tr!("transcript.shell_view_formatted"),
        )
    } else {
        (
            "raw",
            "icons/terminal.svg",
            tr!("transcript.shell_view_raw"),
        )
    };
    if let Some(summary) = summary {
        tip = format!("{tip} · {summary}");
    }
    let id = SharedString::from(format!("shell-mode-{}-{}", key.0, key.1));
    let click = toggle.clone();
    let button = IconButton::glyph(
        SharedString::from(format!("shell-view-{}-{}", key.0, key.1)),
        glyph(
            icon,
            ButtonSize::Default.icon_size().px(&theme),
            theme.text_muted,
        ),
    )
    .size(ButtonSize::Default)
    .variant(IconButtonVariant::Glass)
    .tip(tip)
    .on_click(&theme, move |_, _, cx| click(cx));
    ActivityToggleKeys {
        row: div()
            .id(id.clone())
            .debug_selector(move || format!("shell-{name}-{}-{}", key.0, key.1))
            .lift(&theme, Lift::default())
            .child(button),
        focus_id: id,
        reveal: Some((theme, opacity)),
        toggle,
    }.into_any_element()
}

pub(super) fn presentation(
    command: &str,
    text: &str,
    lang: Option<highlight::Lang>,
) -> (String, Option<highlight::Lang>) {
    // Keep interior whitespace intact: only trailing terminal rows are empty.
    let body = text.trim_end_matches(['\r', '\n']);
    let formatted = format_output(command, body);
    let json = body.trim_start().starts_with(['{', '['])
        && body.len() <= MAX_BYTES
        && (formatted.is_some() || serde_json::from_str::<Value>(body).is_ok());
    (
        formatted.unwrap_or_else(|| body.to_owned()),
        lang.or(json.then_some(highlight::Lang::Json)),
    )
}

pub(super) fn summary(command: &str, lines: &[&str]) -> Option<String> {
    if lines.len() > 1000 || command.len() > MAX_LINE {
        return None;
    }
    match command_words(command) {
        ("npm", "ls" | "list") => {
            let rows = if lines.first().is_some_and(|s| package(s).is_none()) {
                &lines[1..]
            } else {
                lines
            };
            (!rows.is_empty() && rows.iter().all(|s| package(s).is_some()))
                .then(|| tr!("transcript.shell_packages", count = rows.len()))
        }
        ("ls", _) => {
            let rows = if lines.first().is_some_and(|s| s.starts_with("total ")) {
                &lines[1..]
            } else {
                lines
            };
            (!rows.is_empty() && rows.iter().all(|s| listing(s).is_some()))
                .then(|| tr!("transcript.shell_files", count = rows.len()))
        }
        _ => None,
    }
}

const MAX_BYTES: usize = 128 * 1024;
const MAX_LINE: usize = 8192;

fn command_words(command: &str) -> (&str, &str) {
    let mut words = command
        .rsplit("&&")
        .next()
        .unwrap_or_default()
        .split_whitespace();
    let program = words.next().unwrap_or_default();
    (
        program.rsplit('/').next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    )
}

fn format_output(command: &str, text: &str) -> Option<String> {
    if text.len() > MAX_BYTES || command.len() > MAX_LINE || text.contains(['\r', '\x1b', '\0']) {
        return None;
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut out = if body.trim_start().starts_with(['{', '[']) && !body.contains('\n') {
        pretty_json(body)?
    } else {
        if body.lines().take(1001).count() > 1000 || body.lines().any(|s| s.len() > MAX_LINE) {
            return None;
        }
        match command_words(command) {
            ("npm", "ls" | "list") => columns(body, Table::Npm)?,
            ("ls", _) => columns(body, Table::Ls)?,
            _ if body.contains('\t') => columns(body, Table::Tsv)?,
            _ => return None,
        }
    };
    if text.ends_with('\n') {
        out.push('\n');
    }
    (out != text).then_some(out)
}

// Validate, but don't serialize a Value: duplicate keys, order, numeric precision
// and the spelling of escapes all matter in a command's output.
fn pretty_json(text: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(text).ok()?;
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    let mut indent = 0usize;
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if out.len() > MAX_BYTES {
            return None;
        }
        if quoted {
            out.push(c);
            match c {
                '\\' => out.push(chars.next()?),
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                quoted = true;
                out.push(c);
            }
            ':' => out.push_str(": "),
            '{' | '[' | ',' => {
                out.push(c);
                if c != ',' {
                    while chars.next_if(|c| c.is_ascii_whitespace()).is_some() {}
                    if let Some(close) = chars.next_if(|c| matches!(c, '}' | ']')) {
                        out.push(close);
                        continue;
                    }
                    indent += 2;
                }
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent));
            }
            '}' | ']' => {
                indent = indent.checked_sub(2)?;
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent));
                out.push(c);
            }
            _ if c.is_ascii_whitespace() => {}
            _ => out.push(c),
        }
    }
    Some(out)
}

// Byte offsets of the package name, @version and trailing annotations. Accept
// the padding we insert as well as raw npm lines (including scoped packages).
fn package(line: &str) -> Option<(usize, usize, usize)> {
    let rest = line.trim_start_matches([' ', '│', '|']);
    let stem = ["├── ", "└── ", "+-- ", "`-- "]
        .into_iter()
        .find_map(|s| rest.strip_prefix(s))?;
    let stem = stem.trim_start();
    let name = stem.split_whitespace().next()?;
    let at = name.rfind('@').filter(|&i| i != 0).unwrap_or(name.len());
    let version = stem[at..].trim_start();
    if !version
        .strip_prefix('@')?
        .as_bytes()
        .first()?
        .is_ascii_digit()
    {
        return None;
    }
    let start = line.len() - stem.len();
    let separator = line.len() - version.len();
    Some((
        start,
        separator,
        separator + version.split_whitespace().next()?.len(),
    ))
}

// Traditional Unix long listing only. Don't split the filename (or symlink
// target), even when it starts with spaces.
fn listing(mut line: &str) -> Option<[&str; 9]> {
    let mut row = [""; 9];
    for cell in &mut row[..8] {
        let (field, rest) = line.trim_start_matches(' ').split_once(' ')?;
        *cell = field;
        line = rest;
    }
    row[8] = line;
    let mode = row[0].trim_end_matches(['+', '@', '.']);
    (mode.len() == 10
        && mode.starts_with(['-', 'd', 'l', 's', 'p', 'b', 'c'])
        && mode[1..].bytes().all(|b| b"rwxstST-".contains(&b))
        && row[1].parse::<u64>().is_ok()
        && row[4].starts_with(|c: char| c.is_ascii_digit())
        && row[5].len() == 3
        && row[5].bytes().all(|b| b.is_ascii_alphabetic())
        && row[6].parse::<u8>().is_ok()
        && row[7].bytes().all(|b| b.is_ascii_digit() || b == b':')
        && !line.is_empty())
    .then_some(row)
}

enum Table {
    Npm,
    Ls,
    Tsv,
}

fn columns(text: &str, table: Table) -> Option<String> {
    use std::fmt::Write;
    let ls = matches!(table, Table::Ls);
    let mut out = String::new();
    let mut rows = Vec::new();
    let mut widths = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let row = match table {
            Table::Ls if i == 0 && line.starts_with("total ") => None,
            Table::Ls => Some(listing(line)?.to_vec()),
            Table::Npm
                if i == 0 && package(line).is_none() && !line.starts_with(['├', '└', '│']) =>
            {
                None
            }
            Table::Npm => {
                let (_, at, _) = package(line)?;
                Some(vec![line[..at].trim_end(), &line[at..]])
            }
            Table::Tsv => Some(line.split('\t').take(17).collect()),
        };
        let Some(row) = row else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        if !(2..=16).contains(&row.len()) || (!widths.is_empty() && widths.len() != row.len()) {
            return None;
        }
        widths.resize(row.len(), 0);
        for (width, cell) in widths.iter_mut().zip(&row).take(row.len() - 1) {
            *width = (*width).max(cell.chars().count());
            if *width > 128 {
                return None;
            }
        }
        rows.push(row);
    }
    if rows.len() < 2 {
        return None;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (j, cell) in row.into_iter().enumerate() {
            let width = widths[j];
            if j > 0 {
                out.push_str(if ls { " " } else { "  " });
            }
            if ls && matches!(j, 1 | 4 | 6 | 7) {
                write!(out, "{cell:>width$}").ok()?;
            } else {
                write!(out, "{cell:<width$}").ok()?;
            }
        }
        if out.len() > MAX_BYTES {
            return None;
        }
    }
    Some(out)
}

pub(super) fn line_tokens(command: &str, line: &str) -> Vec<Token> {
    use TokenClass::*;
    if line.is_empty() || line.len() > MAX_LINE || command.len() > MAX_LINE {
        return Vec::new();
    }
    let mut tokens = Vec::new();
    let mut mark = |range: std::ops::Range<usize>, class| {
        if !range.is_empty() {
            tokens.push(Token { range, class });
        }
    };
    let end = line.len();
    let cmd = command_words(command);
    if matches!(cmd, ("git", "diff" | "show") | ("diff", _)) {
        let class =
            if line.starts_with("diff ") || line.starts_with("@@") || line.starts_with("index ") {
                Meta
            } else if line.starts_with("+++ ") || line.starts_with("--- ") {
                Path
            } else if line.starts_with('+') {
                Added
            } else if line.starts_with('-') {
                Removed
            } else {
                return tokens;
            };
        mark(0..end, class);
    } else if let Some((start, at, stop)) = package(line) {
        mark(0..start, Comment);
        mark(start..line[..at].trim_end().len(), Type);
        mark(at..stop, Number);
        mark(stop..end, Comment);
    } else if cmd.0 == "ls" {
        if let Some(row) = listing(line) {
            let name = end - row[8].len();
            mark(0..row[0].len(), Flag);
            mark(row[0].len()..name, Comment);
            mark(name..end, Path);
        } else if line.starts_with("total ") {
            mark(0..end, Comment);
        } else {
            mark(0..end, Path);
        }
    } else if cmd == ("git", "status")
        && line.as_bytes().get(2) == Some(&b' ')
        && line.as_bytes()[..2]
            .iter()
            .all(|b| b" MADRCUT?!".contains(b))
        && !line.starts_with("  ")
    {
        let status = &line[..2];
        mark(
            0..2,
            if status.contains(['D', 'U']) {
                Removed
            } else if status.contains(['A', '?']) {
                Added
            } else {
                Keyword
            },
        );
        mark(3..end, Path);
    } else {
        let loc = location_prefix_len(line).unwrap_or(0);
        mark(0..loc, Comment);
        let rest = line[loc..].trim();
        let end = line.trim_end().len();
        let start = end - rest.len();
        let word = rest.split_whitespace().next().unwrap_or_default();
        let label = word.trim_end_matches(':');
        if cmd == ("git", "status") && matches!(label, "modified" | "deleted" | "renamed" | "new") {
            if let Some((status, path)) = rest.split_once(':') {
                mark(
                    start..start + status.len() + 1,
                    match label {
                        "deleted" => Removed,
                        "new" => Added,
                        _ => Keyword,
                    },
                );
                mark(end - path.trim_start().len()..end, Path);
            }
        } else if rest.starts_with("test ") && rest.contains(" ... ") {
            if let Some(result) = rest.split_whitespace().next_back() {
                mark(
                    end - result.len()..end,
                    match result {
                        "ok" => Added,
                        "FAILED" => Removed,
                        _ => Comment,
                    },
                );
            }
        } else if rest.starts_with("test result: ") {
            mark(
                start..end,
                if rest.starts_with("test result: ok.") {
                    Added
                } else {
                    Removed
                },
            );
        } else if matches!(
            label,
            "error" | "ERROR" | "FAIL" | "FAILED" | "fatal" | "panic"
        ) || label.starts_with("error[")
        {
            mark(start..start + word.len(), Removed);
        } else if matches!(label, "warning" | "WARN" | "WARNING" | "note" | "help") {
            mark(start..start + word.len(), Keyword);
        } else if matches!(label, "PASS" | "ok" | "PASSED") {
            mark(start..start + word.len(), Added);
        } else if loc == 0 && (matches!(cmd.0, "find" | "pwd") || rest.starts_with("--> ")) {
            mark(
                start + if rest.starts_with("--> ") { 4 } else { 0 }..end,
                Path,
            );
        } else if loc == 0 && word.contains('/') && !word.contains("://") {
            mark(start..start + word.len(), Path);
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_preview_preserves_interior_breaks_and_aligns_ascii_tree() {
        let text = "/lib\n+-- @ollama/pi-web-search@0.0.5\n`-- npm@11.21.3\n\n";
        let (display, _) = presentation("npm ls -g --depth=0", text, None);
        assert_eq!(display.lines().count(), 3);
        let lines = display.lines().collect::<Vec<_>>();
        assert!(summary("npm ls", &lines).is_some());
        assert_eq!(lines[1].rfind('@'), lines[2].rfind('@'));
        assert_eq!(presentation("cat", "a\n\nb\n\n", None).0, "a\n\nb");
    }

    #[test]
    fn json_preserves_duplicate_keys_order_precision_and_escapes() {
        let input = r#"{"z":12345678901234567890123,"a":[{}, 1.230e-5],"z":"\" , } \u0061"}"#;
        assert_eq!(
            format_output("cat data", input).unwrap(),
            r#"{
  "z": 12345678901234567890123,
  "a": [
    {},
    1.230e-5
  ],
  "z": "\" , } \u0061"
}"#
        );
        assert!(format_output("cat data", "[1,]").is_none());
    }

    #[test]
    fn npm_aligns_nested_scoped_packages_and_retains_annotations() {
        let input = "demo@0.1 /repo\n├── abc@1.0\n│   └── @org/pkg@2.0 deduped\n└── z@3.0\n";
        let out = format_output("cd /repo && npm ls", input).unwrap();
        assert!(out.starts_with("demo@0.1 /repo\n"));
        assert!(out.ends_with("@3.0\n"));
        let columns: Vec<_> = out
            .lines()
            .skip(1)
            .map(|s| s[..s.rfind('@').unwrap()].chars().count())
            .collect();
        assert_eq!(columns, [18; 3]);
        let line = out.lines().nth(2).unwrap();
        let tokens = line_tokens("npm ls", line);
        assert_eq!(&line[tokens[1].range.clone()], "@org/pkg");
        assert_eq!(&line[tokens[2].range.clone()], "@2.0");
        assert!(line.ends_with(" deduped"));
    }

    #[test]
    fn aligns_tables_without_splitting_names_or_empty_cells() {
        let text = "total 2\n-rw-r--r-- 1 me staff 9 May 3 09:00  file name\nlrwxrwxrwx 2 root staff 123 May 12 2022 a -> b";
        let out = format_output("ls -la", text).unwrap();
        assert_eq!(
            out,
            "total 2\n-rw-r--r-- 1 me   staff   9 May  3 09:00  file name\nlrwxrwxrwx 2 root staff 123 May 12  2022 a -> b"
        );
        assert_eq!(
            format_output("cat", "name\tx\ty\na\t\t3\n").unwrap(),
            "name  x  y\na        3\n"
        );
    }

    #[test]
    fn leaves_ambiguous_and_large_output_alone() {
        for (cmd, text) in [
            ("cat", "foo\tbar\nx\ty\tz"),
            ("ls", "a b\nc d"),
            ("npm ls", "├── a@1\n└── b@2\nerror: bad tree"),
            ("echo", "hello"),
        ] {
            assert!(format_output(cmd, text).is_none());
        }
        assert!(format_output("cat", &"a\tb\n".repeat(1001)).is_none());
        assert!(line_tokens("ls", &"界".repeat(MAX_LINE)).is_empty());
    }

    #[test]
    fn spans_are_ordered_utf8_byte_ranges() {
        use TokenClass::*;
        for (cmd, line, expected) in [
            (
                "rg",
                "é.rs:2:1: error: bad",
                vec![("é.rs:2:1:", Comment), ("error:", Removed)],
            ),
            (
                "git status -s",
                " M café.rs",
                vec![(" M", Keyword), ("café.rs", Path)],
            ),
            ("git diff", "+new", vec![("+new", Added)]),
            (
                "cargo test",
                "test café ... FAILED  ",
                vec![("FAILED", Removed)],
            ),
            ("find", "./a b", vec![("./a b", Path)]),
            ("ls", "文件", vec![("文件", Path)]),
            ("echo", "├──  界", vec![]),
            ("git status", "é text", vec![]),
        ] {
            let tokens = line_tokens(cmd, line);
            assert!(tokens
                .windows(2)
                .all(|w| w[0].range.end <= w[1].range.start));
            assert_eq!(
                tokens
                    .into_iter()
                    .map(|t| (&line[t.range], t.class))
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }
}
