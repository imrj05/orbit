//! Todo, plan and search calls drawn as lists instead of JSON. Parsing is all
//! or nothing: a payload with one part this module cannot read keeps the
//! generic card, so nothing is ever dropped from view silently.
use super::*;

/// Fold and copy state for a list body, clear of the other section slots.
pub(super) const SECTION: u8 = 6;

/// A list's parsed form, whichever family the tool belongs to.
#[derive(Clone)]
pub(super) enum ToolList {
    Checklist(Rc<Checklist>),
    Search(Rc<SearchResults>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ItemState {
    Pending,
    Current,
    Done,
    Cancelled,
}

impl ItemState {
    /// What a screen reader says for the mark.
    fn label(self) -> String {
        match self {
            Self::Pending => tr!("transcript.item_pending"),
            Self::Current => tr!("transcript.item_current"),
            Self::Done => tr!("transcript.item_done"),
            Self::Cancelled => tr!("transcript.item_cancelled"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Checklist {
    pub(super) items: Vec<(ItemState, String)>,
    /// `update_plan` may explain why the plan changed.
    pub(super) note: Option<String>,
    /// Plans are ordered, so their steps carry a number.
    pub(super) numbered: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SearchRow {
    File(String),
    Line {
        number: String,
        text: String,
        context: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct SearchResults {
    pub(super) rows: Vec<SearchRow>,
    /// Matching lines; `None` for a search that lists files.
    pub(super) matches: Option<usize>,
    pub(super) files: usize,
    /// pi's own note when a limit cut the results short.
    pub(super) notice: Option<String>,
    raw: String,
}

/// The output a parse was made from, and what it read as.
type SearchCache = HashMap<u64, (Value, Option<Rc<SearchResults>>)>;

thread_local! {
    /// A card repaints every frame and pi returns up to 50 KB of results, so
    /// each output is parsed once. A running tool replaces its output, so a hit
    /// also needs the same output.
    static SEARCH_CACHE: RefCell<SearchCache> = RefCell::new(HashMap::new());
}

pub(super) fn parse(tool: &ToolCall) -> Option<ToolList> {
    if tool.failed {
        return None;
    }
    match tool.name.as_str() {
        "todo" | "todo_write" | "plan" | "update_plan" => {
            checklist(tool).map(|list| ToolList::Checklist(Rc::new(list)))
        }
        "grep" | "search" | "find" | "glob" => search(tool).map(ToolList::Search),
        _ => None,
    }
}

/// What a search looked for, and where. `None` when the call has no pattern.
pub(super) fn search_preview(tool: &ToolCall) -> Option<String> {
    if !matches!(tool.name.as_str(), "grep" | "search" | "find" | "glob") {
        return None;
    }
    let args = tool.args.as_ref()?;
    let pattern = args.get("pattern").and_then(Value::as_str)?.trim();
    if pattern.is_empty() {
        return None;
    }
    let text = match tool
        .path
        .as_deref()
        .filter(|path| !matches!(*path, "" | "."))
    {
        Some(path) => tr!("transcript.search_in", pattern = pattern, path = path),
        None => pattern.to_string(),
    };
    Some(snippet(&text, HEADER_PREVIEW_CAP))
}

impl ToolList {
    /// The item worth naming on a closed row: the step in progress, else the
    /// next one, else the last.
    pub(super) fn headline(&self) -> Option<String> {
        let Self::Checklist(list) = self else {
            return None;
        };
        let find = |state| list.items.iter().find(|(item, _)| *item == state);
        find(ItemState::Current)
            .or_else(|| find(ItemState::Pending))
            .or_else(|| list.items.last())
            .map(|(_, text)| snippet(text, HEADER_PREVIEW_CAP))
    }

    /// The counts beside the headline.
    pub(super) fn summary(&self) -> String {
        match self {
            Self::Checklist(list) => {
                let done = list
                    .items
                    .iter()
                    .filter(|(state, _)| *state == ItemState::Done)
                    .count();
                tr!(
                    "transcript.list_progress",
                    done = done,
                    total = list.items.len()
                )
            }
            Self::Search(results) => {
                // A limit was hit: the real total is unknown, only a floor.
                let more = if results.notice.is_some() { "+" } else { "" };
                let count = |n: usize, one: &str, other: &str, more: &str| {
                    let key = if n == 1 && more.is_empty() {
                        one
                    } else {
                        other
                    };
                    tr!(key, count = format!("{n}{more}"))
                };
                let files = count(
                    results.files,
                    "sidepane.files_count_one",
                    "sidepane.files_count_other",
                    more,
                );
                match results.matches {
                    Some(matches) => format!(
                        "{} · {files}",
                        count(
                            matches,
                            "transcript.search_matches_one",
                            "transcript.search_matches_other",
                            more,
                        )
                    ),
                    None => files,
                }
            }
        }
    }

    /// The whole list as text: Markdown tasks, or the results as pi sent them.
    pub(super) fn copy_text(&self) -> String {
        match self {
            Self::Checklist(list) => list
                .items
                .iter()
                .map(|(state, text)| {
                    let mark = if *state == ItemState::Done { "x" } else { " " };
                    format!("- [{mark}] {text}")
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Search(results) => results.raw.clone(),
        }
    }

    pub(super) fn render(
        &self,
        key: (usize, usize),
        expanded_sections: ExpandedSections,
        scroller: MessageScrollerState,
        theme: Theme,
    ) -> AnyElement {
        let muted = |text: String| {
            div()
                .w_full()
                .min_w_0()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base04.px(&theme))
                .text_size(TextSize::Small.px(&theme))
                .line_height(BufferLineHeight::Standard.relative())
                .text_color(theme.text_muted)
                .child(text)
        };
        let (rows, note, notice) = match self {
            Self::Checklist(list) => (list.items.len(), list.note.clone(), None),
            Self::Search(results) => (results.rows.len(), None, results.notice.clone()),
        };
        let list = self.clone();
        let body = render_folding_rows(
            rows,
            FoldingRows {
                name: "tool-list",
                section: SECTION,
                show_all: "transcript.show_all_items",
                clipped: "transcript.showing_first_items",
            },
            key,
            expanded_sections,
            scroller,
            theme,
            move |ix| list.render_row(ix, key, theme),
        );
        div()
            .debug_selector(move || format!("tool-list-{}-{}", key.0, key.1))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .children(note.map(muted))
            .child(body)
            .children(notice.map(muted))
            .into_any_element()
    }

    fn render_row(&self, ix: usize, key: (usize, usize), theme: Theme) -> AnyElement {
        let id = ElementId::NamedInteger(
            "tool-list-line".into(),
            ((key.0 as u64) << 34) | ((key.1 as u64) << 18) | ix as u64,
        );
        let row = div()
            .w_full()
            .min_w_0()
            .px(DynamicSpacing::Base12.px(&theme))
            .flex()
            .items_start()
            .gap(DynamicSpacing::Base08.px(&theme));
        match self {
            Self::Checklist(list) => {
                let (state, text) = &list.items[ix];
                // Items are sentences, so they read in the UI font. The run
                // carries the weight: it overrides the row's own text style.
                let mut font = ui_font();
                if *state == ItemState::Current {
                    font.weight = FontWeight::MEDIUM;
                }
                let ink = match state {
                    ItemState::Current => theme.text_primary,
                    ItemState::Pending => theme.text_secondary,
                    ItemState::Done | ItemState::Cancelled => theme.text_muted,
                };
                row.py(DynamicSpacing::Base02.px(&theme))
                    .text_size(TextSize::Default.px(&theme))
                    .line_height(theme.ui_px(18.))
                    .text_color(ink)
                    .child(
                        div()
                            .id((id.clone(), "state"))
                            .role(gpui::Role::Image)
                            .aria_label(state.label())
                            .flex_none()
                            .h(theme.ui_px(18.))
                            .flex()
                            .items_center()
                            .child(state_mark(*state, theme)),
                    )
                    .when(list.numbered, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .font(crate::ui::style::text::num_font())
                                .text_color(theme.text_muted)
                                .child(format!("{}.", ix + 1)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(line_text(id, text, ink, font, theme)),
                    )
                    .into_any_element()
            }
            Self::Search(results) => {
                let row = row
                    .min_h(px(EDIT_DIFF_ROW_HEIGHT))
                    .font_family(theme::code_font_family())
                    .text_size(theme.code_px(EDIT_DIFF_TEXT_SIZE))
                    .line_height(theme.code_px(18.));
                match &results.rows[ix] {
                    SearchRow::File(path) => row
                        // Files of a content search head their own lines.
                        .when(results.matches.is_some() && ix > 0, |row| {
                            row.pt(DynamicSpacing::Base06.px(&theme))
                        })
                        .child(div().flex_1().min_w_0().child(line_text(
                            id,
                            path,
                            theme.text_primary,
                            mono_font(),
                            theme,
                        ))),
                    SearchRow::Line {
                        number,
                        text,
                        context,
                    } => {
                        let ink = if *context {
                            theme.text_muted
                        } else {
                            theme.code_text
                        };
                        row.child(
                            div()
                                .flex_none()
                                .min_w(theme.code_px(40.))
                                .text_right()
                                .text_color(theme.text_muted)
                                .child(number.clone()),
                        )
                        .child(div().flex_1().min_w_0().child(line_text(
                            id,
                            text,
                            ink,
                            mono_font(),
                            theme,
                        )))
                    }
                }
                .into_any_element()
            }
        }
    }
}

/// Each state has its own shape, so colour is never the only signal.
fn state_mark(state: ItemState, theme: Theme) -> AnyElement {
    let size = IconSize::XSmall.px(&theme);
    match state {
        ItemState::Done => glyph("icons/circle-check.svg", size, theme.success).into_any_element(),
        ItemState::Current => {
            glyph("icons/circle-dot.svg", size, theme.accent_text).into_any_element()
        }
        ItemState::Cancelled => {
            glyph("icons/circle-x.svg", size, theme.text_muted).into_any_element()
        }
        ItemState::Pending => div()
            .size(size)
            .rounded_full()
            .border_1()
            .border_color(theme.text_muted)
            .into_any_element(),
    }
}

/// One selectable line, copied exactly as written.
fn line_text(key: ElementId, text: &str, ink: Hsla, font: Font, theme: Theme) -> SelectableText {
    let (display, mut runs) = syntax_runs(text, None, ink, theme);
    for run in &mut runs {
        run.font = font.clone();
    }
    let scope = text_scope();
    let range = scope
        .as_ref()
        .and_then(|scope| scope.state.borrow().range_for(&key, &display));
    let runs = highlight_runs(runs, range, selection_color(theme));
    SelectableText::new(
        key,
        StyledText::new(display).with_runs(runs),
        text.to_string().into(),
        Vec::new(),
        scope,
    )
}

fn checklist(tool: &ToolCall) -> Option<Checklist> {
    // The result's state is newer than the request: an action-style todo tool
    // sends `{action, id}` and answers with the full list in `details`.
    let items = [
        tool.details.as_ref(),
        tool.output.as_ref(),
        tool.args.as_ref(),
    ]
    .into_iter()
    .flatten()
    .find_map(checklist_items)?;
    let note = tool
        .args
        .as_ref()
        .and_then(|args| args.get("explanation"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(str::to_string);
    Some(Checklist {
        items,
        note,
        numbered: matches!(tool.name.as_str(), "plan" | "update_plan"),
    })
}

fn checklist_items(value: &Value) -> Option<Vec<(ItemState, String)>> {
    let items = value.as_array().or_else(|| {
        ["todos", "items", "tasks", "plan", "steps"]
            .iter()
            .find_map(|key| value.get(key)?.as_array())
    })?;
    if items.is_empty() {
        return None;
    }
    items.iter().map(checklist_item).collect()
}

fn checklist_item(item: &Value) -> Option<(ItemState, String)> {
    let text = item.as_str().or_else(|| {
        ["content", "text", "title", "step", "task", "description"]
            .iter()
            .find_map(|key| item.get(key)?.as_str())
    })?;
    // One line per item, whatever the tool put in it.
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    let done = ["done", "completed", "checked"]
        .iter()
        .any(|key| item.get(key).and_then(Value::as_bool) == Some(true));
    let status = ["status", "state"]
        .iter()
        .find_map(|key| item.get(key)?.as_str());
    let state = match status {
        Some("completed" | "complete" | "done" | "finished") => ItemState::Done,
        Some("in_progress" | "in-progress" | "active" | "current" | "doing" | "running") => {
            ItemState::Current
        }
        Some("cancelled" | "canceled" | "skipped") => ItemState::Cancelled,
        None if done => ItemState::Done,
        // A status word this build does not know is not claimed as progress.
        _ => ItemState::Pending,
    };
    Some((state, text))
}

fn search(tool: &ToolCall) -> Option<Rc<SearchResults>> {
    let output = tool.output.as_ref()?;
    let Some(id) = tool.id.as_deref() else {
        return build_search(tool).map(Rc::new);
    };
    let key = {
        let mut hasher = DefaultHasher::new();
        id.hash(&mut hasher);
        tool.name.hash(&mut hasher);
        hasher.finish()
    };
    SEARCH_CACHE.with(|cache| {
        if let Some((parsed, hit)) = cache.borrow().get(&key) {
            if parsed == output {
                return hit.clone();
            }
        }
        let results = build_search(tool).map(Rc::new);
        let mut cache = cache.borrow_mut();
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert(key, (output.clone(), results.clone()));
        results
    })
}

fn build_search(tool: &ToolCall) -> Option<SearchResults> {
    let output = tool.output.as_ref()?;
    let value = match output.get("content").and_then(Value::as_array) {
        Some(_) => crate::transcript::tool_result_output(output)?,
        None => output.clone(),
    };
    let raw = value.as_str()?.trim_end();
    // pi ends a cut result with `\n\n[100 matches limit reached. …]`.
    let (body, notice) = match raw.rfind("\n\n[") {
        Some(at) if raw.ends_with(']') => {
            (&raw[..at], Some(raw[at + 3..raw.len() - 1].to_string()))
        }
        _ => (raw, None),
    };
    if body.is_empty() || body.starts_with("No matches found") || body.starts_with("No files found")
    {
        return None;
    }
    let files_only = matches!(tool.name.as_str(), "find" | "glob");
    let mut rows = Vec::new();
    let (mut matches, mut files) = (0, HashSet::new());
    if files_only {
        for line in body.lines() {
            // Prose such as "Found 3 files:" is another tool's format.
            if line.trim() != line || line.is_empty() || line.ends_with(':') {
                return None;
            }
            files.insert(line);
            rows.push(SearchRow::File(line.to_string()));
        }
    } else {
        let mut open = None;
        for line in body.lines() {
            if line.is_empty() || line == "--" {
                continue;
            }
            let (path, number, text, context) = grep_line(line)?;
            if open != Some(path) {
                rows.push(SearchRow::File(path.to_string()));
                open = Some(path);
            }
            files.insert(path);
            matches += usize::from(!context);
            rows.push(SearchRow::Line {
                number: number.to_string(),
                text: text.to_string(),
                context,
            });
        }
    }
    if rows.is_empty() {
        return None;
    }
    Some(SearchResults {
        rows,
        matches: (!files_only).then_some(matches),
        files: files.len(),
        notice,
        raw: raw.to_string(),
    })
}

/// `path:12: text` is a match and `path-12- text` its context. Either marker
/// can also occur inside the text, so the first one in the line decides.
fn grep_line(line: &str) -> Option<(&str, &str, &str, bool)> {
    line.char_indices().skip(1).find_map(|(at, mark)| {
        if mark != ':' && mark != '-' {
            return None;
        }
        let rest = &line[at + 1..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let text = rest[digits..].strip_prefix(mark)?;
        // An empty line keeps no space after its marker once trimmed.
        let text = match text.strip_prefix(' ') {
            Some(text) => text,
            None if text.is_empty() => text,
            None => return None,
        };
        (digits > 0).then(|| (&line[..at], &rest[..digits], text, mark == '-'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(name: &str, args: Value, output: Option<Value>, details: Option<Value>) -> ToolCall {
        ToolCall {
            name: name.into(),
            summary: args.to_string(),
            path: args.get("path").and_then(Value::as_str).map(str::to_string),
            added: 0,
            removed: 0,
            id: None,
            args: Some(args),
            output,
            failed: false,
            facts: Default::default(),
            details,
        }
    }

    fn text(text: &str) -> Option<Value> {
        Some(json!({ "content": [{ "type": "text", "text": text }] }))
    }

    fn items(tool: &ToolCall) -> Vec<(ItemState, String)> {
        match parse(tool) {
            Some(ToolList::Checklist(list)) => list.items.clone(),
            _ => panic!("expected a checklist"),
        }
    }

    fn results(tool: &ToolCall) -> Rc<SearchResults> {
        match parse(tool) {
            Some(ToolList::Search(results)) => results,
            _ => panic!("expected search results"),
        }
    }

    #[test]
    fn a_todo_write_reads_as_a_checklist_with_its_states() {
        let tool = tool(
            "todo_write",
            json!({ "todos": [
                { "content": "Read the code", "status": "completed" },
                { "content": "Fix the\nbug", "status": "in_progress" },
                { "content": "Test", "status": "pending" },
                { "content": "Ship", "status": "cancelled" },
                { "content": "Later", "status": "some-new-status" },
            ]}),
            None,
            None,
        );
        assert_eq!(
            items(&tool),
            [
                (ItemState::Done, "Read the code".to_string()),
                (ItemState::Current, "Fix the bug".to_string()),
                (ItemState::Pending, "Test".to_string()),
                (ItemState::Cancelled, "Ship".to_string()),
                (ItemState::Pending, "Later".to_string()),
            ]
        );
        let list = parse(&tool).unwrap();
        assert_eq!(list.headline().as_deref(), Some("Fix the bug"));
        assert!(list
            .copy_text()
            .starts_with("- [x] Read the code\n- [ ] Fix the bug"));
    }

    #[test]
    fn an_action_todo_shows_the_state_its_result_reports() {
        let tool = tool(
            "todo",
            json!({ "action": "toggle", "id": 1 }),
            text("Todo #1 completed"),
            Some(json!({ "action": "toggle", "todos": [
                { "id": 1, "text": "First", "done": true },
                { "id": 2, "text": "Second", "done": false },
            ]})),
        );
        assert_eq!(
            items(&tool),
            [
                (ItemState::Done, "First".to_string()),
                (ItemState::Pending, "Second".to_string()),
            ]
        );
    }

    #[test]
    fn a_plan_is_numbered_and_keeps_its_explanation() {
        let tool = tool(
            "update_plan",
            json!({ "explanation": "Scope grew", "plan": [
                { "step": "Look", "status": "completed" },
                { "step": "Fix", "status": "in_progress" },
            ]}),
            text("Plan updated"),
            None,
        );
        let Some(ToolList::Checklist(list)) = parse(&tool) else {
            panic!("expected a plan");
        };
        assert!(list.numbered);
        assert_eq!(list.note.as_deref(), Some("Scope grew"));
    }

    #[test]
    fn unknown_or_failed_lists_keep_the_generic_card() {
        for args in [
            json!({ "action": "clear" }),
            json!({ "todos": [] }),
            json!({ "todos": "- [ ] a" }),
            json!({ "todos": [{ "content": "a" }, { "id": 2 }] }),
            json!(null),
        ] {
            assert!(parse(&tool("todo", args, None, None)).is_none());
        }
        let mut failed = tool("todo", json!({ "todos": ["a"] }), None, None);
        failed.failed = true;
        assert!(parse(&failed).is_none());
    }

    #[test]
    fn grep_results_group_by_file_and_count_only_matches() {
        let results = results(&tool(
            "grep",
            json!({ "pattern": "foo" }),
            text("src/a.rs-9- // see b:3: x\nsrc/a.rs:10: foo-1- bar\n--\nsrc/a.rs:20: foo\nsrc/my-2.rs:3: foo\n\n[3 matches limit reached. Use limit=6 for more, or refine pattern]"),
            None,
        ));
        assert_eq!((results.matches, results.files), (Some(3), 2));
        assert_eq!(
            results.rows,
            [
                SearchRow::File("src/a.rs".into()),
                SearchRow::Line {
                    number: "9".into(),
                    text: "// see b:3: x".into(),
                    context: true
                },
                SearchRow::Line {
                    number: "10".into(),
                    text: "foo-1- bar".into(),
                    context: false
                },
                SearchRow::Line {
                    number: "20".into(),
                    text: "foo".into(),
                    context: false
                },
                SearchRow::File("src/my-2.rs".into()),
                SearchRow::Line {
                    number: "3".into(),
                    text: "foo".into(),
                    context: false
                },
            ]
        );
        assert!(results
            .notice
            .as_deref()
            .unwrap()
            .starts_with("3 matches limit reached"));
        // The total is unknown once a limit was hit.
        assert!(ToolList::Search(results).summary().starts_with("3+"));
    }

    #[test]
    fn a_running_search_follows_its_output() {
        let mut call = tool("grep", json!({ "pattern": "foo" }), text("a.rs:1: foo"), None);
        call.id = Some("streamed-search".into());
        assert_eq!(results(&call).matches, Some(1));
        call.output = text("a.rs:1: foo\nb.rs:2: foo");
        let first = results(&call);
        assert_eq!((first.matches, first.files), (Some(2), 2));
        assert!(Rc::ptr_eq(&first, &results(&call)), "the same output is parsed once");
    }

    #[test]
    fn find_results_are_a_list_of_files() {
        let results = results(&tool(
            "find",
            json!({ "pattern": "*.rs" }),
            text("src/a.rs\nsrc/b.rs"),
            None,
        ));
        assert_eq!((results.matches, results.files), (None, 2));
        assert_eq!(results.rows.len(), 2);
    }

    #[test]
    fn results_in_another_format_keep_the_generic_card() {
        for (name, output) in [
            ("grep", "No matches found"),
            ("find", "No files found matching pattern"),
            ("grep", "src/a.rs:10: foo\nsomething else"),
            ("search", "1. A web result\nhttps://example.com"),
            ("glob", "Found 2 files:\na.rs\nb.rs"),
            ("grep", ""),
        ] {
            let call = tool(name, json!({ "pattern": "x" }), text(output), None);
            assert!(parse(&call).is_none(), "{name}: {output}");
        }
        assert!(parse(&tool("grep", json!({ "pattern": "x" }), None, None)).is_none());
        let structured = tool("search", json!({}), Some(json!({ "hits": 3 })), None);
        assert!(parse(&structured).is_none());
    }

    #[test]
    fn a_search_header_names_the_pattern_before_its_folder() {
        let scoped = tool(
            "grep",
            json!({ "pattern": "foo", "path": "src" }),
            None,
            None,
        );
        let preview = activity_preview(&scoped);
        assert!(
            preview.contains("foo") && preview.contains("src"),
            "{preview}"
        );
        let plain = tool("find", json!({ "pattern": "*.rs" }), None, None);
        assert_eq!(activity_preview(&plain), "*.rs");
    }
}
