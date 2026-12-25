//! GitHub bodies → the Markdown Orbit's renderer reads.
//!
//! GitHub stores issue, pull request, comment and review bodies as Markdown
//! with raw HTML in it: Dependabot writes `<details>`, `<blockquote>`, `<ul>`
//! and `<table>`; review bots write badges (`<img>`, `<picture>`) inside
//! headings and list items, and hide their bookkeeping in `<!-- … -->`.
//!
//! Orbit has no HTML engine, so [`markdown_body`] rewrites the tags GitHub
//! allows as Markdown. Two of them have no Markdown form and stay as tags, in
//! one fixed spelling that `transcript_view.rs` understands:
//!
//! - `<details>` / `<summary>` / `</details>`, each on a line of its own;
//! - `<img>`, when it carries a size, a side or a dark-mode variant.
//!
//! A tag that is not on the list is left as it was written: in prose, `Vec<T>`
//! is far more often a type than markup.

/// Rewrite the HTML in a GitHub body as Markdown. Code keeps its text.
pub fn markdown_body(raw: &str) -> String {
    if !looks_like_html(raw) && !raw.contains('&') {
        return raw.to_string();
    }
    let raw = raw.replace("\r\n", "\n");
    let mut converter = Converter::new(&raw);
    let protected = converter.protect(&raw);
    let converted = converter.convert(&protected);
    converter.restore(&decode_entities(&collapse_blank_lines(&converted)))
}

/// A tag is `<` followed by a letter, `/` or `!`, so `a < b` is prose.
fn looks_like_tag_at(text: &str, at: usize) -> bool {
    text[at + 1..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '/' || c == '!')
}

fn looks_like_html(text: &str) -> bool {
    text.match_indices('<')
        .any(|(at, _)| looks_like_tag_at(text, at))
}

/// Where the tag that opens `text` ends: the index of its `>`. One inside a
/// quoted attribute does not count, unless the quote never closes.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (at, ch) in text.char_indices() {
        match (quote, ch) {
            (None, '>') => return Some(at),
            (None, '"' | '\'') if text[..at].trim_end().ends_with('=') => quote = Some(ch),
            (Some(open), _) if ch == open => quote = None,
            _ => {}
        }
    }
    text.find('>')
}

/// One parsed tag.
struct Tag<'a> {
    /// Lowercase.
    name: String,
    closing: bool,
    /// The attributes, as written.
    attrs: &'a str,
    /// The whole tag, as written.
    source: &'a str,
    /// What follows its `>`.
    after: &'a str,
}

fn take_tag(text: &str) -> Option<Tag<'_>> {
    let end = tag_end(text)?;
    let inner = text.get(1..end)?;
    let (closing, inner) = match inner.strip_prefix('/') {
        Some(inner) => (true, inner.trim_start()),
        None => (false, inner.trim()),
    };
    let name_len = inner
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(inner.len());
    Some(Tag {
        name: inner[..name_len].to_ascii_lowercase(),
        closing,
        attrs: inner[name_len..].trim(),
        source: &text[..=end],
        after: &text[end + 1..],
    })
}

/// The value of attribute `name`, quoted either way.
fn attr(attrs: &str, name: &str) -> Option<String> {
    // Lowercasing ASCII keeps every byte offset.
    let lower = attrs.to_ascii_lowercase();
    for (at, _) in lower.match_indices(name) {
        // `src` is neither the end of `data-src` nor the start of `srcset`.
        if lower[..at]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace() && c != '"' && c != '\'')
        {
            continue;
        }
        let rest = attrs[at + name.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        let value = &rest[1..];
        return value.find(quote).map(|end| value[..end].to_string());
    }
    None
}

/// Whether `text` starts with `<name` or `</name`, and not with a longer name:
/// `<b` opens neither `<br>` nor `<blockquote>`.
fn starts_tag(text: &str, prefix: &str, name: &str) -> bool {
    let bytes = text.as_bytes();
    let end = prefix.len() + name.len();
    bytes.len() >= end
        && text.starts_with(prefix)
        && bytes[prefix.len()..end].eq_ignore_ascii_case(name.as_bytes())
        && !bytes.get(end).is_some_and(u8::is_ascii_alphanumeric)
}

/// Split at the `</name>` that closes an already opened `name`, honouring
/// nested ones: what is inside, and what follows. `None` when it never closes.
fn take_until_close<'a>(rest: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let mut depth = 1usize;
    for (at, _) in rest.match_indices('<') {
        let tail = &rest[at..];
        if starts_tag(tail, "</", name) {
            depth -= 1;
            if depth == 0 {
                let end = tail.find('>').map_or(rest.len(), |end| at + end + 1);
                return Some((&rest[..at], &rest[end..]));
            }
        } else if starts_tag(tail, "<", name) {
            depth += 1;
        }
    }
    None
}

/// The first `<name>` in `text`: what precedes it, its attributes, and what
/// follows the tag.
fn find_open<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let (at, _) = text
        .match_indices('<')
        .find(|&(at, _)| starts_tag(&text[at..], "<", name))?;
    let tag = take_tag(&text[at..])?;
    Some((&text[..at], tag.attrs, tag.after))
}

/// Tags that hold blocks. Their text is not one flowing line.
const BLOCK_TAGS: [&str; 14] = [
    "p",
    "div",
    "ul",
    "ol",
    "pre",
    "table",
    "details",
    "blockquote",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
];

fn holds_blocks(html: &str) -> bool {
    html.contains("\n\n") || BLOCK_TAGS.iter().any(|name| find_open(html, name).is_some())
}

/// Whether a line opens with a Markdown list marker.
fn is_list_item(trimmed: &str) -> bool {
    let bullet = ["- ", "* ", "+ "].iter().any(|mark| trimmed.starts_with(mark));
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &trimmed[digits..];
    bullet || (digits > 0 && (rest.starts_with(". ") || rest.starts_with(") ")))
}

/// Code is taken out before the tags are read, and put back at the very end:
/// what it says is text, however much it looks like markup.
struct Converter {
    /// Stands for one piece of code, with its index and [`CODE_END`].
    marker: String,
    code: Vec<String>,
    /// How many elements hold the text being converted.
    depth: usize,
}

const CODE_END: &str = "END";

/// How deep elements nest. A body is somebody else's text, so past this its
/// tags are dropped and the text stays, instead of running the stack out.
const MAX_DEPTH: usize = 24;

impl Converter {
    fn new(raw: &str) -> Self {
        let mut marker = "ORBITCODETOKEN".to_string();
        while raw.contains(&marker) {
            marker.push('X');
        }
        Self {
            marker,
            code: Vec::new(),
            depth: 0,
        }
    }

    /// Take `code` out, returning what stands for it.
    fn hold(&mut self, code: impl Into<String>) -> String {
        self.code.push(code.into());
        format!("{}{}{CODE_END}", self.marker, self.code.len() - 1)
    }

    /// Put every piece of code back.
    fn restore(&self, text: &str) -> String {
        let mut output = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(&self.marker) {
            output.push_str(&rest[..at]);
            let tail = &rest[at + self.marker.len()..];
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            let code = tail[..digits]
                .parse::<usize>()
                .ok()
                .and_then(|index| self.code.get(index));
            if let Some(code) = code {
                output.push_str(code);
            }
            rest = tail[digits..].strip_prefix(CODE_END).unwrap_or(&tail[digits..]);
        }
        output.push_str(rest);
        output
    }

    /// Hold the Markdown code in `raw` and drop its comments. They go in one
    /// pass, because each can hold the other's delimiter.
    fn protect(&mut self, raw: &str) -> String {
        let mut output = String::with_capacity(raw.len());
        let mut fence: Option<(u8, usize)> = None;
        let mut in_comment = false;
        let mut in_list = false;
        let mut indented_code = false;
        let mut after_blank = true;
        for line in raw.split_inclusive('\n') {
            let (content, newline) = match line.strip_suffix('\n') {
                Some(content) => (content, "\n"),
                None => (line, ""),
            };
            let trimmed = content.trim_start_matches(' ');
            let indent = content.len() - trimmed.len();
            let first = trimmed.as_bytes().first().copied();
            let run = first.map_or(0, |ch| trimmed.bytes().take_while(|&b| b == ch).count());
            // In a list a fence is indented as far as the item's text.
            let fence_line = !in_comment
                && (indent <= 3 || in_list || fence.is_some())
                && matches!(first, Some(b'`' | b'~'))
                && run >= 3;
            if let Some((ch, length)) = fence {
                if fence_line
                    && first == Some(ch)
                    && run >= length
                    && trimmed[run..].trim().is_empty()
                {
                    fence = None;
                }
                output.push_str(&self.hold(content));
                output.push_str(newline);
                continue;
            }
            // ```` ```code``` ```` on one line is inline code, not a fence.
            if fence_line && !(first == Some(b'`') && trimmed[run..].contains('`')) {
                fence = first.map(|ch| (ch, run));
                output.push_str(&self.hold(content));
                output.push_str(newline);
                after_blank = false;
                continue;
            }
            let blank = content.trim().is_empty();
            // Four spaces are code only after an empty line, and in a list
            // they are the item's own indentation.
            let indented = content.starts_with("    ") || content.starts_with('\t');
            indented_code = !in_comment
                && !in_list
                && ((indented && !blank && (after_blank || indented_code))
                    || (blank && indented_code));
            if indented_code && !blank {
                output.push_str(&self.hold(content));
            } else {
                self.protect_line(content, &mut in_comment, &mut output);
            }
            output.push_str(newline);
            if !blank {
                in_list = is_list_item(trimmed) || (in_list && indent >= 2);
            }
            after_blank = blank;
        }
        output
    }

    /// One line outside a fence: hold its code spans, drop its comments.
    fn protect_line(&mut self, line: &str, in_comment: &mut bool, output: &mut String) {
        let mut rest = line;
        loop {
            if *in_comment {
                let Some(end) = rest.find("-->") else { return };
                rest = &rest[end + 3..];
                *in_comment = false;
            }
            let comment = rest.find("<!--");
            let tick = rest.find('`');
            match (comment, tick) {
                (Some(comment), tick) if tick.is_none_or(|tick| comment < tick) => {
                    output.push_str(&rest[..comment]);
                    rest = &rest[comment + 4..];
                    *in_comment = true;
                }
                (_, Some(start)) => {
                    output.push_str(&rest[..start]);
                    let ticks = rest[start..].bytes().take_while(|&b| b == b'`').count();
                    let after = start + ticks;
                    let close = rest[after..].find(&"`".repeat(ticks));
                    let end = close.map_or(after, |close| after + close + ticks);
                    if close.is_some() {
                        output.push_str(&self.hold(&rest[start..end]));
                    } else {
                        output.push_str(&rest[start..end]);
                    }
                    rest = &rest[end..];
                }
                _ => {
                    output.push_str(rest);
                    return;
                }
            }
        }
    }

    /// The recursive rewrite.
    fn convert(&mut self, html: &str) -> String {
        let mut out = String::with_capacity(html.len());
        let mut rest = html;
        loop {
            let open = rest
                .match_indices('<')
                .map(|(at, _)| at)
                .find(|&at| looks_like_tag_at(rest, at));
            let Some(open) = open else {
                out.push_str(rest);
                return out;
            };
            out.push_str(&rest[..open]);
            rest = &rest[open..];
            let Some(tag) = take_tag(rest) else {
                // A lone '<' with no '>' is prose, not markup.
                out.push('<');
                rest = &rest[1..];
                continue;
            };
            let paired = if tag.closing || self.depth >= MAX_DEPTH {
                None
            } else {
                take_until_close(tag.after, &tag.name).or_else(|| {
                    // GitHub cuts a long body short. What is left belongs to
                    // the element still open, as in a browser.
                    matches!(tag.name.as_str(), "details" | "blockquote" | "ul" | "ol")
                        .then_some((tag.after, ""))
                })
            };
            self.depth += 1;
            let converted = paired
                .filter(|(inner, _)| self.convert_pair(&tag, inner, &mut out))
                .map(|(_, after)| after);
            self.depth -= 1;
            rest = match converted {
                Some(after) => after,
                _ => {
                    self.convert_single(&tag, &mut out);
                    // GitHub's `<br>` ends the line it is written on; the
                    // line's own end is not a second break.
                    match tag.after.strip_prefix('\n') {
                        Some(after) if tag.name == "br" => after,
                        _ => tag.after,
                    }
                }
            };
        }
    }

    /// A tag with its closing one. `false` when the pair means nothing special
    /// and its two tags are read one by one.
    fn convert_pair(&mut self, tag: &Tag, inner: &str, out: &mut String) -> bool {
        match tag.name.as_str() {
            "a" => {
                let label = self.flow(inner);
                // Parentheses and spaces would end a Markdown target early.
                let href = attr(tag.attrs, "href")
                    .unwrap_or_default()
                    .trim()
                    .replace(' ', "%20")
                    .replace('(', "%28")
                    .replace(')', "%29");
                if href.is_empty() || label.is_empty() {
                    out.push_str(&label);
                } else {
                    out.push_str(&format!("[{label}]({href})"));
                }
            }
            "code" | "kbd" | "samp" | "tt" => self.wrap(inner, "`", out),
            "em" | "i" => self.wrap(inner, "*", out),
            "strong" | "b" => self.wrap(inner, "**", out),
            "del" | "s" | "strike" => self.wrap(inner, "~~", out),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(tag.name.as_bytes()[1] - b'0');
                let text = self.flow(inner);
                if !text.is_empty() {
                    out.push_str(&format!("\n\n{} {text}\n\n", "#".repeat(level)));
                }
            }
            "p" => {
                let text = self.flow(inner);
                out.push_str(&format!("\n\n{text}\n\n"));
            }
            "picture" => {
                let dark = dark_source(inner);
                if let Some((_, attrs, _)) = find_open(inner, "img") {
                    out.push_str(&image(attrs, dark));
                }
            }
            "pre" => self.preformatted(tag.attrs, inner, out),
            "blockquote" => {
                let body = collapse_blank_lines(&self.convert(inner));
                out.push_str("\n\n");
                for line in body.lines() {
                    out.push_str(if line.is_empty() { ">" } else { "> " });
                    out.push_str(line);
                    out.push('\n');
                }
                out.push('\n');
            }
            "details" => self.details(tag.attrs, inner, out),
            "summary" => {
                let text = self.flow(inner);
                out.push_str(&format!("\n\n**{text}**\n\n"));
            }
            "ul" | "ol" => {
                let start = (tag.name == "ol").then(|| {
                    attr(tag.attrs, "start")
                        .and_then(|start| start.trim().parse().ok())
                        .unwrap_or(1)
                });
                self.list(start, inner, out);
            }
            "table" => self.table(inner, out),
            _ => return false,
        }
        true
    }

    /// A tag on its own: one that has no closing tag, or half of a pair that
    /// only groups what it holds.
    fn convert_single(&mut self, tag: &Tag, out: &mut String) {
        match tag.name.as_str() {
            "img" if !tag.closing => out.push_str(&image(tag.attrs, None)),
            "br" => out.push('\n'),
            "hr" => out.push_str("\n\n---\n\n"),
            "li" if !tag.closing => out.push_str("\n- "),
            "p" | "ul" | "ol" | "blockquote" | "details" | "summary" | "div" | "section"
            | "center" | "table" | "tr" | "dl" | "dt" | "dd" | "h1" | "h2" | "h3" | "h4"
            | "h5" | "h6" | "pre" => out.push_str("\n\n"),
            "a" | "code" | "kbd" | "samp" | "tt" | "em" | "i" | "strong" | "b" | "del" | "s"
            | "strike" | "sub" | "sup" | "small" | "span" | "ins" | "u" | "font" | "picture"
            | "source" | "li" | "thead" | "tbody" | "tfoot" | "td" | "th" | "img" => {}
            // `<https://…>`: the brackets are Markdown's, not the address's.
            name if name.starts_with("https:") || name.starts_with("http:") => {
                out.push_str(&tag.source[1..tag.source.len() - 1]);
            }
            _ => out.push_str(tag.source),
        }
    }

    /// Text that reads as one paragraph: HTML's line ends are spaces, and only
    /// `<br>` breaks a line.
    fn flow(&mut self, html: &str) -> String {
        let text = if html.contains("\n\n") {
            self.convert(html)
        } else {
            self.convert(&html.replace('\n', " "))
        };
        text.trim().to_string()
    }

    /// Everything on one line, for a table cell or a summary.
    fn one_line(&mut self, html: &str) -> String {
        self.flow(html)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn wrap(&mut self, inner: &str, mark: &str, out: &mut String) {
        let text = self.flow(inner);
        if !text.is_empty() {
            out.push_str(&format!("{mark}{text}{mark}"));
        }
    }

    /// `<pre>` as a fence. Its lines are held one by one, so a quote or a list
    /// around it can still indent them.
    fn preformatted(&mut self, attrs: &str, inner: &str, out: &mut String) {
        let source = self.restore(inner);
        let language = attr(attrs, "lang")
            .or_else(|| find_open(&source, "code").and_then(|(_, attrs, _)| attr(attrs, "class")))
            .unwrap_or_default();
        let language = language.trim_start_matches("language-");
        let mut code = String::with_capacity(source.len());
        let mut rest = source.as_str();
        while let Some(open) = rest.find('<') {
            code.push_str(&rest[..open]);
            rest = &rest[open..];
            match take_tag(rest).filter(|_| looks_like_tag_at(rest, 0)) {
                Some(tag) => {
                    if tag.name == "br" {
                        code.push('\n');
                    }
                    rest = tag.after;
                }
                None => {
                    code.push('<');
                    rest = &rest[1..];
                }
            }
        }
        code.push_str(rest);
        let code = decode(&code);
        let fence = if code.contains("```") { "~~~" } else { "```" };
        out.push_str("\n\n");
        out.push_str(&self.hold(format!("{fence}{language}")));
        for line in code.trim_matches('\n').lines() {
            out.push('\n');
            out.push_str(&self.hold(line));
        }
        out.push('\n');
        out.push_str(&self.hold(fence));
        out.push_str("\n\n");
    }

    fn details(&mut self, attrs: &str, inner: &str, out: &mut String) {
        let (summary, body) = match find_open(inner, "summary") {
            Some((before, _, after)) => {
                let (summary, after) = take_until_close(after, "summary").unwrap_or((after, ""));
                (summary, format!("{before}{after}"))
            }
            // What a browser calls one without a summary.
            None => ("Details", inner.to_string()),
        };
        let open = attrs
            .split(|c: char| c.is_whitespace() || c == '=')
            .any(|word| word.eq_ignore_ascii_case("open"));
        let summary = self.one_line(summary);
        let body = self.convert(&body);
        out.push_str(&format!(
            "\n\n<details{}>\n<summary>{summary}</summary>\n\n{body}\n\n</details>\n\n",
            if open { " open" } else { "" },
        ));
    }

    /// `<ul>`, or `<ol>` counting from `start`. What an item holds past its
    /// first line is indented under it, nested lists included.
    fn list(&mut self, start: Option<u64>, inner: &str, out: &mut String) {
        out.push('\n');
        let mut number = start;
        let mut rest = inner;
        while let Some((before, _, after)) = find_open(rest, "li") {
            self.outside_items(before, out);
            let (item, next) = take_until_close(after, "li").unwrap_or_else(|| {
                // `</li>` may be left out: the item ends where the next starts.
                let end = after
                    .match_indices('<')
                    .map(|(at, _)| at)
                    .find(|&at| starts_tag(&after[at..], "<", "li"))
                    .unwrap_or(after.len());
                after.split_at(end)
            });
            rest = next;
            let text = if holds_blocks(item) {
                self.convert(item)
            } else {
                self.flow(item)
            };
            let marker = match number.as_mut() {
                Some(number) => {
                    let marker = format!("{number}. ");
                    *number += 1;
                    marker
                }
                None => "- ".to_string(),
            };
            let mut lines = text.lines().filter(|line| !line.trim().is_empty());
            let Some(first) = lines.next() else { continue };
            out.push_str(&format!("\n{marker}{}", first.trim_start()));
            for line in lines {
                out.push_str(&format!("\n  {line}"));
            }
        }
        self.outside_items(rest, out);
        out.push_str("\n\n");
    }

    /// What a list or table holds outside its items: usually only line ends.
    fn outside_items(&mut self, html: &str, out: &mut String) {
        let text = self.convert(html);
        if !text.trim().is_empty() {
            out.push_str(&format!("\n\n{}\n\n", text.trim()));
        }
    }

    /// `<table>` as a GFM table. Its first row is the header, as GFM needs one.
    fn table(&mut self, inner: &str, out: &mut String) {
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut rest = inner;
        while let Some((_, _, after)) = find_open(rest, "tr") {
            let (mut row, next) = take_until_close(after, "tr").unwrap_or((after, ""));
            rest = next;
            let mut cells = Vec::new();
            while let Some((name, after)) = next_cell(row) {
                let (cell, next) = take_until_close(after, name).unwrap_or((after, ""));
                row = next;
                let text = self.one_line(cell);
                cells.push(self.restore(&text).replace('|', "\\|"));
            }
            if !cells.is_empty() {
                rows.push(cells);
            }
        }
        let Some(columns) = rows.iter().map(Vec::len).max() else {
            self.outside_items(inner, out);
            return;
        };
        out.push_str("\n\n");
        for (ix, row) in rows.iter_mut().enumerate() {
            row.resize(columns, String::new());
            out.push_str(&format!("| {} |\n", row.join(" | ")));
            if ix == 0 {
                out.push_str(&format!("|{}\n", " --- |".repeat(columns)));
            }
        }
        out.push('\n');
    }
}

/// The next `<td>` or `<th>` of a row: its name and what follows the tag.
fn next_cell(row: &str) -> Option<(&'static str, &str)> {
    ["td", "th"]
        .into_iter()
        .filter_map(|name| find_open(row, name).map(|(before, _, after)| (before.len(), name, after)))
        .min_by_key(|(at, ..)| *at)
        .map(|(_, name, after)| (name, after))
}

/// The address a `<picture>` offers for dark mode.
fn dark_source(mut inner: &str) -> Option<String> {
    while let Some((_, attrs, after)) = find_open(inner, "source") {
        let dark = attr(attrs, "media").is_some_and(|media| {
            media.contains("prefers-color-scheme") && media.contains("dark")
        });
        if let Some(srcset) = attr(attrs, "srcset").filter(|_| dark) {
            // `srcset` lists `address size` pairs; the first will do.
            return srcset
                .split([' ', ','])
                .find(|url| !url.is_empty())
                .map(str::to_string);
        }
        inner = after;
    }
    None
}

/// An `<img>` as `![alt](src)`, or as a tag again when Markdown cannot carry
/// what it says.
fn image(attrs: &str, dark: Option<String>) -> String {
    let Some(src) = attr(attrs, "src").filter(|src| !src.trim().is_empty()) else {
        return String::new();
    };
    let src = src.trim();
    // Neither form may be cut short by what the alt text says.
    let alt = attr(attrs, "alt")
        .unwrap_or_default()
        .replace("&quot;", "'")
        .replace(['"', '[', ']', '<', '>', '\n'], " ");
    let alt = alt.trim();
    let pixels = |name| {
        attr(attrs, name).filter(|value| {
            let digits = value.trim().trim_end_matches("px");
            digits.parse::<f32>().is_ok_and(|size| size > 0.)
        })
    };
    let mut extra = String::new();
    for name in ["width", "height"] {
        if let Some(value) = pixels(name) {
            let value = value.trim().trim_end_matches("px");
            extra.push_str(&format!(" {name}=\"{value}\""));
        }
    }
    if attr(attrs, "align").is_some_and(|align| align.eq_ignore_ascii_case("right")) {
        extra.push_str(" align=\"right\"");
    }
    if let Some(dark) = dark {
        extra.push_str(&format!(" data-dark=\"{dark}\""));
    }
    if extra.is_empty() && !src.contains(['(', ')', ' ']) {
        format!("![{alt}]({src})")
    } else {
        format!("<img alt=\"{alt}\" src=\"{src}\"{extra}>")
    }
}

/// Keeps a decoded `<` from starting a tag. It takes no space.
const WORD_JOINER: char = '\u{2060}';

/// Decode the character references in converted text. The tags are gone by now,
/// so a `<` that comes out of one is text: it must not be read as one of the
/// two tags the renderer knows.
fn decode_entities(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        output.push_str(&rest[..at]);
        rest = &rest[at..];
        match entity(rest) {
            Some((decoded, len)) => {
                rest = &rest[len..];
                output.push(decoded);
                let tag = rest.trim_start_matches('/');
                if decoded == '<'
                    && ["img", "details", "summary"].iter().any(|name| tag.starts_with(name))
                {
                    output.push(WORD_JOINER);
                }
            }
            None => {
                output.push('&');
                rest = &rest[1..];
            }
        }
    }
    output.push_str(rest);
    output
}

/// Decode the character references in code.
fn decode(code: &str) -> String {
    let mut output = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(at) = rest.find('&') {
        output.push_str(&rest[..at]);
        let (decoded, len) = entity(&rest[at..]).unwrap_or(('&', 1));
        output.push(decoded);
        rest = &rest[at + len..];
    }
    output.push_str(rest);
    output
}

/// The character reference that opens `text`, and its length.
fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(12).position(|b| b == b';')?;
    let name = &text[1..end];
    let decoded = match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "middot" => '·',
        "bull" => '•',
        "larr" => '←',
        "rarr" => '→',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "times" => '×',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code).filter(|c| !c.is_control())?
        }
    };
    Some((decoded, end + 1))
}

/// Empty lines at the ends go, and a run of them becomes one.
fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank { "\n\n" } else { "\n" });
        }
        blank = false;
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependabot_html_becomes_markdown() {
        let raw = "Updates `cn` from 0.3.3 to 0.5.2\n\
<details>\n<summary>Release notes</summary>\n\
<p><em>Sourced from <a href=\"https://github.com/shadcn-ui/cn/releases\">cn's releases</a>.</em></p>\n\
<blockquote>\n<h2>cn@0.5.2</h2>\n<h3>Patch Changes</h3>\n<ul>\n<li>\n\
<p><a href=\"https://redirect.github.com/shadcn-ui/cn/pull/162\">#162</a> \
<a href=\"https://github.com/shadcn-ui/cn/commit/b8c5a1b\"><code>b8c5a1b</code></a> Thanks!</p>\n\
</li>\n</ul>\n</blockquote>\n</details>\n<br />\n\
<img alt=\"Image\" src=\"https://example.com/shot.png\" />";
        assert_eq!(
            markdown_body(raw),
            "Updates `cn` from 0.3.3 to 0.5.2\n\n\
<details>\n<summary>Release notes</summary>\n\n\
*Sourced from [cn's releases](https://github.com/shadcn-ui/cn/releases).*\n\n\
> ## cn@0.5.2\n>\n> ### Patch Changes\n>\n\
> - [#162](https://redirect.github.com/shadcn-ui/cn/pull/162) \
[`b8c5a1b`](https://github.com/shadcn-ui/cn/commit/b8c5a1b) Thanks!\n\n\
</details>\n\n\
![Image](https://example.com/shot.png)"
        );
    }

    /// The review comment this module was fixed for: its bookkeeping showed as
    /// text, and its badges tore the heading and the list apart.
    #[test]
    fn a_review_bots_comment_keeps_its_headings_and_findings_whole() {
        let raw = "<!-- greptile_security_summary:0 -->\n\n<!-- greptile_security_run:843481 -->\n\n\
# <a href=\"\"><img alt=\"security\" src=\"https://b.dev/Security.svg?v=2\" height=\"16\"></a> Security Review\n\n\
<details><summary><strong>What was checked</strong></summary>\n\n* The proxy asks.\n</details>\n\n\
## Findings\n\n\
* <a href=\"\"><img alt=\"P1\" src=\"https://b.dev/p1.svg?v=9\" align=\"top\"></a> **Race can redirect edit writes** <a href=\"https://github.com/o/r/pull/1#discussion_r5\">▶</a>\n\n\
<sub>Reviews (1) · [Reviewed by Greptile](https://greptile.com/?a=1&amp;b=2)</sub>\n\n\
<!-- greptile-security:843481:summary:0 -->";
        assert_eq!(
            markdown_body(raw),
            "# <img alt=\"security\" src=\"https://b.dev/Security.svg?v=2\" height=\"16\"> Security Review\n\n\
<details>\n<summary>**What was checked**</summary>\n\n* The proxy asks.\n\n</details>\n\n\
## Findings\n\n\
* ![P1](https://b.dev/p1.svg?v=9) **Race can redirect edit writes** [▶](https://github.com/o/r/pull/1#discussion_r5)\n\n\
Reviews (1) · [Reviewed by Greptile](https://greptile.com/?a=1&b=2)"
        );
    }

    #[test]
    fn numbered_findings_stay_one_list() {
        let raw = "<h2>Findings<a href=\"https://x.dev/?p=a(b) c\"><picture>\
<source media=\"(prefers-color-scheme: dark)\" srcset=\"https://b.dev/FixDark.svg\">\
<source media=\"(prefers-color-scheme: light)\" srcset=\"https://b.dev/Fix.svg\">\
<img alt=\"Fix all\" src=\"https://b.dev/Fix.svg\" align=\"right\"></picture></a></h2>\n\n\
1. <img alt=\"P1\" src=\"https://b.dev/p1.svg\" align=\"top\">&nbsp;**One** <a href=\"https://x.dev/1\">▶</a>\n\
2. <img alt=\"P2\" src=\"https://b.dev/p2.svg\" align=\"top\">&nbsp;**Two** <a href=\"https://x.dev/2\">▶</a>";
        assert_eq!(
            markdown_body(raw),
            "## Findings[<img alt=\"Fix all\" src=\"https://b.dev/Fix.svg\" align=\"right\" \
data-dark=\"https://b.dev/FixDark.svg\">](https://x.dev/?p=a%28b%29%20c)\n\n\
1. ![P1](https://b.dev/p1.svg)\u{a0}**One** [▶](https://x.dev/1)\n\
2. ![P2](https://b.dev/p2.svg)\u{a0}**Two** [▶](https://x.dev/2)"
        );
    }

    #[test]
    fn a_heading_in_a_summary_and_a_diagram_in_the_details_survive() {
        let raw = "<details><summary><h3>Diagram</h3></summary>\n\n\
```mermaid\n%%{init: {'theme': 'neutral'}}%%\nflowchart TD\n  A[Draw<br/>it] --> B{Ok?}\n```\n</details>";
        assert_eq!(
            markdown_body(raw),
            "<details>\n<summary>### Diagram</summary>\n\n\
```mermaid\n%%{init: {'theme': 'neutral'}}%%\nflowchart TD\n  A[Draw<br/>it] --> B{Ok?}\n```\n\n</details>"
        );
    }

    #[test]
    fn comments_go_and_the_code_that_mentions_them_stays() {
        assert_eq!(
            markdown_body("Before\n<!-- one\n\n`two`\n```\nthree -->\nAfter"),
            "Before\n\nAfter"
        );
        assert_eq!(markdown_body("a <!-- x --> b"), "a  b");
        assert_eq!(
            markdown_body("Write `<!-- x -->` here"),
            "Write `<!-- x -->` here"
        );
        let fenced = "```html\n<!-- kept -->\n\n<b>kept</b>\n```";
        assert_eq!(markdown_body(fenced), fenced);
    }

    #[test]
    fn tables_and_code_blocks_become_markdown() {
        let raw = "<table>\n<thead>\n<tr>\n<th>File</th>\n<th>Sum</th>\n</tr>\n</thead>\n<tbody>\n\
<tr>\n<td><a href=\"https://x.dev/a\">a.tar</a></td>\n<td>x | y</td>\n</tr>\n</tbody>\n</table>\n\
<pre lang=\"sh\"><code>brew install x\n\n    &lt;/tr&gt; \n</code></pre>";
        assert_eq!(
            markdown_body(raw),
            "| File | Sum |\n| --- | --- |\n| [a.tar](https://x.dev/a) | x \\| y |\n\n\
```sh\nbrew install x\n\n    </tr> \n```"
        );
    }

    #[test]
    fn lists_nest_number_and_may_leave_items_open() {
        assert_eq!(
            markdown_body("<ol start=\"3\"><li>a\nb</li><li>c<ul><li>d</li></ul></li></ol>"),
            "3. a b\n4. c\n  - d"
        );
        assert_eq!(markdown_body("<ul><li>a<li>b</ul>"), "- a\n- b");
    }

    /// `<b>` is not opened again by `<br>`, nor `<p>` by `<picture>`.
    #[test]
    fn a_tag_is_not_confused_with_a_longer_name() {
        assert_eq!(markdown_body("<b>a<br>b</b> c"), "**a\nb** c");
        assert_eq!(
            markdown_body("<p>x <picture><img src=\"https://b.dev/i.svg\"></picture></p>\ny"),
            "x ![](https://b.dev/i.svg)\n\ny"
        );
    }

    #[test]
    fn html_normalization_preserves_markdown_code_and_indentation() {
        let raw = "<details><summary>Example</summary></details>\n\n    indented code\n\n```rust\nfn f<T>() {\n    println!(\"&lt;T&gt;\");\n}\n```\n\nInline `Vec<T>` and Vec<T>.";
        let result = markdown_body(raw);
        assert!(result.contains("    indented code"), "{result}");
        assert!(
            result.contains("```rust\nfn f<T>() {\n    println!(\"&lt;T&gt;\");\n}\n```"),
            "{result}"
        );
        assert!(result.contains("Inline `Vec<T>` and Vec<T>."), "{result}");
        assert!(result.contains("<summary>Example</summary>"), "{result}");
    }

    #[test]
    fn plain_markdown_and_prose_angles_pass_through() {
        let plain = "Fix the bug.\n\n- step one\n- step two";
        assert_eq!(markdown_body(plain), plain);
        // A `<` that does not open a tag is prose, not markup.
        let prose = "assert!(a < b && c > d)";
        assert_eq!(markdown_body(prose), prose);
        assert_eq!(markdown_body("see <https://x.dev/a>"), "see https://x.dev/a");
    }

    #[test]
    fn references_decode_once_and_never_into_a_tag() {
        assert_eq!(
            markdown_body("a &lt; b &amp;lt; &#39;c&#x27; &mdash; R&D &nope;"),
            "a < b &lt; 'c' — R&D &nope;"
        );
        assert!(!markdown_body("&lt;details&gt; and &lt;img src=x&gt;").contains("<details"));
        assert!(!markdown_body("&lt;details&gt; and &lt;img src=x&gt;").contains("<img"));
    }

    /// Half-written HTML is common, and none of it may panic or lose text.
    #[test]
    fn broken_html_keeps_its_text() {
        for raw in [
            "<", "<a", "a <b", "<b>x", "</b>x", "<a href=\"x>y", "<img>", "<table><tr><td>é",
            "<details>é", "<pre>é", "<li>é", "<!-- é", "`é", "&", "&#xD800;", "<p>é<p>ü",
        ] {
            let _ = markdown_body(raw);
        }
        assert_eq!(markdown_body("<b>x"), "x");
        assert_eq!(markdown_body("<p>é<p>ü"), "é\n\nü");
        assert!(markdown_body("<details>é").contains('é'));
    }

    /// GitHub cuts a long description short, often inside a `<details>`. What
    /// is left still belongs to the element that was open.
    #[test]
    fn a_cut_off_body_stays_in_what_was_open() {
        let raw = "Bumps x.\n<details>\n<summary>Release notes</summary>\n<blockquote>\n<ul>\n\
<li>One</li>\n<li>Two...\n\n_Description has been truncated_";
        assert_eq!(
            markdown_body(raw),
            "Bumps x.\n\n<details>\n<summary>Release notes</summary>\n\n> - One\n\
> - Two...\n>   _Description has been truncated_\n\n</details>"
        );
    }

    /// A comment is somebody else's text: nesting it deeply must not run the
    /// stack out.
    #[test]
    fn deep_nesting_stops_somewhere() {
        for tag in ["blockquote", "details", "ul", "b", "p", "table"] {
            let open = format!("<{tag}>").repeat(6000);
            let close = format!("</{tag}>").repeat(6000);
            assert!(markdown_body(&format!("{open}deep{close}")).contains("deep"), "{tag}");
            assert!(markdown_body(&format!("{open}deep")).contains("deep"), "{tag}");
        }
    }
}
