//! Project mark detection — a recognisable icon found in a workspace is shown
//! in the folder field and in the sidebar's project header in place of the
//! folder glyph, and anything missing falls back to the folder icon.
//!
//! Five lookups, in order, none of them a guess about one project's layout:
//!
//! 1. `.orbit-pi/icon.*` (or `.orbit-pi/logo.*`) — the explicit override, which
//!    wins outright so a project can pin its own mark.
//! 2. **What the project says.** A web app names its icon itself, in
//!    `<link rel="icon" href="…">` inside `index.html` or the framework's root
//!    component (`app/root.tsx`, `src/routes/__root.tsx`, …). The href is
//!    resolved the way the dev server would: `public/`, the project root, and
//!    the document's own folder. This is the only lookup that finds an icon
//!    with a name nothing else predicts.
//! 3. **What the toolchain packages.** An Xcode asset catalogue's
//!    `AppIcon.appiconset`, an Android `mipmap-*` launcher icon, or the icon
//!    directory Tauri and Electron read.
//! 4. **Conventional folders and names** — `public/`, `static/`,
//!    `assets/icons/`, `resources/`, `app/`, `src/assets/` and their nested
//!    web equivalents, searched for icon-named files (`icon`, `app-icon`,
//!    `favicon`, …) before wordmark-named ones (`logo`, `brand`, …).
//! 5. **A bounded scan** for any mark-named image anywhere in the project,
//!    run only when the first four left nothing usable.
//!
//! The last two rank by shape, not just by name: the mark slot is a small
//! square, so a square image beats a wide wordmark and a 512px icon beats a
//! 16px favicon. Dimensions come from the file header (or an SVG's
//! `viewBox`); nothing is decoded.
//!
//! Deterministic and bounded throughout: no `read_dir` beyond a few known
//! folders, an entry cap and depth cap on the scan, gitignored and vendored
//! trees pruned. The lookup runs once per workspace change; the copy that
//! paints is read once too, and the texture uploads on first paint.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::Image;

use crate::explorer::viewer::image_format;

/// Decodable extensions, preferred first (`image_format` drops the rest).
/// gpui decodes `.ico` too, which is what most web favicons ship as.
const EXTENSIONS: &[&str] = &["svg", "png", "webp", "ico", "jpg", "jpeg"];

/// Stems drawn for a square slot, most specific first. A file named one of
/// these is an icon; a file named `logo` is as often a wordmark.
const ICON_STEMS: &[&str] = &[
    "icon",
    "app-icon",
    "app_icon",
    "appicon",
    "logo-icon",
    "favicon",
    "apple-touch-icon",
    "ic_launcher",
    "launcher-icon",
];

/// Wordmark-ish stems. Only reached when no icon-named file exists.
const WORDMARK_STEMS: &[&str] = &["logo", "logo-dark", "logo-light", "wordmark", "brand"];

/// Conventional folders a project keeps its mark in. The project root comes
/// first, a branding folder before a build or output one that may hold a stale
/// copy, and the nested forms after the flat ones.
const DIRS: &[&str] = &[
    "",
    "public",
    "static",
    "assets/icons",
    "assets/images",
    "assets",
    "app",
    "src/app",
    "src/assets",
    "src/assets/images",
    "resources",
    "icons",
    "images",
    "web/public",
    "frontend/public",
    "site/public",
    "client/public",
    "docs/public",
];

/// Every stem [`scan`] treats as a project mark. Whole stems only: `icons.svg`
/// is an icon sprite, not a mark.
const MARK_STEMS: &[&str] = &[
    "icon",
    "app-icon",
    "app_icon",
    "appicon",
    "logo-icon",
    "favicon",
    "apple-touch-icon",
    "ic_launcher",
    "launcher-icon",
    "logo",
    "logo-dark",
    "logo-light",
    "wordmark",
    "brand",
    "mark",
];

/// Documents that declare the app's icon, most specific first: the HTML a web
/// app ships, then the root components the frameworks that generate it from
/// (Remix, TanStack Start, React Router, Astro) keep in source.
const DOCUMENTS: &[&str] = &[
    "index.html",
    "public/index.html",
    "src/index.html",
    "web/index.html",
    "app/index.html",
    "site/index.html",
    "app/root.tsx",
    "src/root.tsx",
    "app/routes/__root.tsx",
    "src/routes/__root.tsx",
    "app/root.jsx",
    "src/root.jsx",
    "src/layouts/BaseLayout.astro",
];

/// Directories that never hold the project's own mark, and are large enough
/// that walking them would cost more than the icon is worth. `build` and
/// `dist` are output: a copy there is stale the moment the source changes.
const NO_MARKS: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    "vendor",
    "Pods",
    "DerivedData",
    ".build",
    "coverage",
    "__pycache__",
    ".venv",
    "venv",
];

/// How deep the fallback scan walks, and how many entries it looks at before
/// giving up. A project that keeps its mark deeper than this keeps the folder
/// glyph; the point is to bound the cost, not to find everything.
const SCAN_DEPTH: usize = 4;
const SCAN_ENTRIES: usize = 2_048;

/// Upper bound on the mark file, so a stray huge image is skipped instead of
/// being read into memory.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The workspace's mark: the best icon this project offers that exists, is
/// non-empty, and fits [`MAX_BYTES`]. `None` means the caller keeps the folder
/// glyph.
pub fn load(workspace: &Path) -> Option<Arc<Image>> {
    let path = find(workspace)?;
    if std::fs::metadata(&path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let format = image_format(&path)?;
    let bytes = std::fs::read(&path).ok()?;
    (!bytes.is_empty()).then(|| Arc::new(Image::from_bytes(format, bytes)))
}

/// The workspace's mark path, if it has one. Split from [`load`] so the lookup
/// order is unit-testable without decoding.
fn find(workspace: &Path) -> Option<PathBuf> {
    if let Some(path) = override_mark(workspace) {
        return Some(path);
    }
    let mut candidates = Vec::new();
    candidates.extend(declared(workspace));
    candidates.extend(packaged(workspace));
    candidates.extend(conventional(workspace));
    // A wordmark letterboxes into the square slot and a 16px favicon blurs in
    // it. When neither lookup produced a usable square, any square image the
    // project holds is a better mark than what was found.
    if !candidates.iter().any(Candidate::is_settled) {
        candidates.extend(scan(workspace));
    }
    pick(candidates).map(|candidate| candidate.path)
}

/// The explicit override: `.orbit-pi/icon.*`, then `.orbit-pi/logo.*`.
fn override_mark(workspace: &Path) -> Option<PathBuf> {
    [".orbit-pi/icon", ".orbit-pi/logo"]
        .iter()
        .find_map(|stem| first_ext(workspace, stem))
}

/// One possible mark and what decides between it and another.
struct Candidate {
    path: PathBuf,
    shape: Shape,
    /// Lower is better: the position of the lookup that found it. Ties on
    /// shape go to the lookup that says more about the project — a declared
    /// icon, then a packaged one, then a convention, then the scan.
    rank: u16,
}

impl Candidate {
    /// Whether this mark already fits the slot: square, and big enough not to
    /// blur when it is scaled up to the slot's 24–32px.
    fn is_settled(&self) -> bool {
        self.shape.square == 2 && self.shape.resolution > 0
    }
}

/// The best of `candidates`: square before wide, sharp before tiny, and the
/// earlier lookup before the later one when both are equal.
fn pick(mut candidates: Vec<Candidate>) -> Option<Candidate> {
    candidates.sort_by_key(|candidate| {
        (
            candidate.shape.square,
            candidate.shape.resolution,
            Reverse(candidate.rank),
        )
    });
    candidates.pop()
}

/// A mark's shape as its header states it, without decoding a pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Shape {
    /// 2 = square, 1 = near-square, 0 = a wordmark or a very wide banner.
    square: u8,
    /// 2 = at least 128px, 1 = at least 48px, 0 = smaller than that.
    resolution: u8,
}

impl Shape {
    /// From pixel dimensions, when the format states them.
    fn from_dimensions(width: u32, height: u32) -> Self {
        if width == 0 || height == 0 {
            return Self::default();
        }
        let ratio = width.min(height) as f32 / width.max(height) as f32;
        let square = match ratio {
            r if r >= 0.85 => 2,
            r if r >= 0.6 => 1,
            _ => 0,
        };
        let edge = width.min(height);
        let resolution = match edge {
            e if e >= 128 => 2,
            e if e >= 48 => 1,
            _ => 0,
        };
        Self {
            square,
            resolution,
        }
    }
}

/// A mark's shape: an SVG's `viewBox`/`width`/`height`, or a raster format's
/// own header. An unreadable or unstated size is neutral rather than a
/// disqualification — the file is still a mark, it just cannot be ranked.
fn shape(path: &Path) -> Shape {
    let is_svg = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    let dimensions = if is_svg {
        svg_dimensions(path)
    } else {
        image::image_dimensions(path).ok()
    };
    match dimensions {
        Some((width, height)) => Shape::from_dimensions(width, height),
        // Vector art is sharp at any slot size; an unreadable header is not.
        None if is_svg => Shape {
            square: 1,
            resolution: 2,
        },
        None => Shape::default(),
    }
}

/// An SVG's declared size, from `viewBox` or the `width`/`height` pair. The
/// first 4KB holds the opening tag for every sane icon.
fn svg_dimensions(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(4096)
        .read_to_end(&mut head)
        .ok()?;
    let head = String::from_utf8_lossy(&head);
    if let Some(view_box) = attribute(&head, "viewbox").or_else(|| attribute(&head, "viewBox")) {
        let numbers: Vec<f32> = view_box
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter_map(|part| part.parse().ok())
            .collect();
        if numbers.len() == 4 {
            return Some((numbers[2].max(0.0) as u32, numbers[3].max(0.0) as u32));
        }
    }
    let width = attribute(&head, "width").and_then(pixels);
    let height = attribute(&head, "height").and_then(pixels);
    Some((width?, height?))
}

/// An attribute's raw value from an XML/HTML tag head. The name must stand
/// alone, so `width` never matches inside `stroke-width`.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(at) = tag[from..].find(name) {
        let start = from + at;
        from = start + name.len();
        let preceded_by_name = matches!(
            tag[..start].chars().next_back(),
            None | Some('<' | ' ' | '\t' | '\n' | '\r' | '"' | '\'')
        );
        if !preceded_by_name {
            continue;
        }
        let Some(value) = tag[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next()?;
        if quote == '"' || quote == '\'' {
            let body = &value[1..];
            let end = body.find(quote)?;
            return Some(&body[..end]);
        }
        let end = value
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(value.len());
        return Some(&value[..end]);
    }
    None
}

/// A length in CSS pixels, ignoring a unit suffix (`512`, `512px`, `48pt`).
fn pixels(value: &str) -> Option<u32> {
    let number: String = value
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    number.parse::<f32>().ok().map(|pixels| pixels.max(0.0) as u32)
}

/// What the project says its icon is, when it says anything: the first
/// `rel="…icon…"` href in a document Orbit knows how to read, resolved to a
/// file that exists.
fn declared(workspace: &Path) -> Vec<Candidate> {
    let mut found = Vec::new();
    for (document_index, document) in DOCUMENTS.iter().enumerate() {
        let path = workspace.join(document);
        let Some(text) = std::fs::read_to_string(&path).ok() else {
            continue;
        };
        let html = document.ends_with(".html");
        for href in icon_hrefs(&text, html) {
            for resolved in resolve_href(workspace, document, &href) {
                found.push(Candidate {
                    rank: document_index as u16,
                    shape: shape(&resolved),
                    path: resolved,
                });
            }
        }
        if !found.is_empty() {
            return found;
        }
    }
    found
}

/// The `href` of every `<link rel="…icon…">` in `text`. Comments are blanked
/// first, so a commented-out declaration is not a declaration; `rel` is an
/// unordered token list, so `rel="shortcut icon"` counts.
fn icon_hrefs(text: &str, html: bool) -> Vec<String> {
    let source = blank_comments(text, html);
    let mut hrefs = Vec::new();
    let mut rest = source.as_str();
    while let Some(at) = rest.find("<link") {
        rest = &rest[at + "<link".len()..];
        let Some(end) = tag_end(rest) else {
            break;
        };
        let tag = &rest[..end];
        rest = &rest[end..];
        let attributes = attributes(tag);
        let is_icon = attributes
            .iter()
            .find(|(name, _)| name == "rel")
            .is_some_and(|(_, value)| {
                value
                    .split_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("icon"))
            });
        if !is_icon {
            continue;
        }
        let Some((_, href)) = attributes.iter().find(|(name, _)| name == "href") else {
            continue;
        };
        let href = href.trim();
        // A JSX expression, a data URL, or another origin names no project file.
        if href.is_empty() || href.starts_with(['{', '#']) || has_scheme(href) {
            continue;
        }
        hrefs.push(href.to_string());
    }
    hrefs
}

/// Blank out `<!-- … -->` in HTML and `/* … */` in script, keeping byte
/// offsets so the rest of the file reads as it did.
fn blank_comments(text: &str, html: bool) -> String {
    let (open, close) = if html { ("<!--", "-->") } else { ("/*", "*/") };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(open) {
        out.push_str(&rest[..at]);
        let after = &rest[at + open.len()..];
        match after.find(close) {
            Some(end) => {
                out.extend(std::iter::repeat_n(' ', open.len() + end + close.len()));
                rest = &after[end + close.len()..];
            }
            None => {
                out.extend(std::iter::repeat_n(' ', rest[at..].len()));
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The end of a tag's attribute text: the first `>` that is not inside a
/// quoted value.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, char) in tag.char_indices() {
        match (quote, char) {
            (None, '"' | '\'') => quote = Some(char),
            (Some(open), _) if open == char => quote = None,
            (None, '>') => return Some(at),
            _ => {}
        }
    }
    None
}

/// A tag's attributes, lowercased names, quoted or unquoted values.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            return found;
        }
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = &rest[name_end..];
        rest = rest.trim_start();
        let Some(after) = rest.strip_prefix('=') else {
            // A valueless attribute (`<link rel=icon crossorigin>`).
            if !name.is_empty() {
                found.push((name, String::new()));
            }
            continue;
        };
        let after = after.trim_start();
        let (value, tail) = match after.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let body = &after[1..];
                match body.find(quote) {
                    Some(end) => (body[..end].to_string(), &body[end + 1..]),
                    None => (body.to_string(), ""),
                }
            }
            _ => {
                let end = after
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(after.len());
                (after[..end].to_string(), &after[end..])
            }
        };
        rest = tail;
        if !name.is_empty() {
            found.push((name, value));
        }
    }
}

/// Whether an href names something other than a path in this project.
fn has_scheme(href: &str) -> bool {
    href.starts_with("//")
        || href.find(':').is_some_and(|at| {
            at > 0
                && href[..at]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        })
}

/// A document's href resolved the way its dev server would: a leading `/` is
/// served from `public/` (or, inside a nested Vite root such as `web/`, from
/// that folder's `public/`), and a relative one resolves against the document's
/// folder. Every form that exists is returned.
fn resolve_href(workspace: &Path, document: &str, href: &str) -> Vec<PathBuf> {
    let path = href.split(['?', '#']).next().unwrap_or_default();
    let clean = percent_decode(path.trim()).replace('\\', "/");
    let clean = clean.trim_start_matches('/');
    if clean.is_empty() || clean.contains('\0') {
        return Vec::new();
    }
    let mut candidates = vec![workspace.join("public").join(clean), workspace.join(clean)];
    if let Some(parent) = Path::new(document).parent().filter(|p| !p.as_os_str().is_empty()) {
        candidates.push(workspace.join(parent).join("public").join(clean));
        candidates.push(workspace.join(parent).join(clean));
    }
    candidates.retain(|candidate| candidate.is_file());
    candidates.dedup();
    candidates
}

/// Decode `%XX` escapes, leaving anything malformed as it was written.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or_default();
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The icon a project type packages: an app icon is not a `logo.png` next to
/// the sources, it is the asset set the platform ships.
fn packaged(workspace: &Path) -> Vec<Candidate> {
    let mut found = Vec::new();
    if is_apple(workspace) {
        if let Some(path) = appiconset_icon(workspace) {
            found.push(Candidate {
                shape: shape(&path),
                path,
                rank: 100,
            });
        }
    }
    if let Some(path) = android_icon(workspace) {
        found.push(Candidate {
            shape: shape(&path),
            path,
            rank: 101,
        });
    }
    // Tauri and Electron put the desktop icon where their bundler reads it.
    for (index, dir) in ["src-tauri/icons", "app-icons", "build/icons", "build"]
        .iter()
        .enumerate()
    {
        let dir = workspace.join(dir);
        if let Some(path) = ICON_STEMS.iter().find_map(|stem| first_ext(&dir, stem)) {
            found.push(Candidate {
                shape: shape(&path),
                path,
                rank: 110 + index as u16,
            });
        }
    }
    found
}

/// Whether the workspace is an Xcode or Swift-package app, whose icon lives in
/// an asset catalogue instead of in a conventional `logo.png`.
fn is_apple(workspace: &Path) -> bool {
    if workspace.join("Package.swift").is_file() {
        return true;
    }
    std::fs::read_dir(workspace)
        .map(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                (name.ends_with(".xcodeproj") || name.ends_with(".xcworkspace"))
                    && entry.path().is_dir()
            })
        })
        .unwrap_or(false)
}

/// The workspace's app icon, out of the `*.appiconset` inside its asset
/// catalogue. Xcode names the app's set `AppIcon` and puts the catalogue beside
/// the target's sources, so this is one of two lookups that walks a few levels
/// — bounded, and only for a project with an Xcode or SPM marker.
fn appiconset_icon(workspace: &Path) -> Option<PathBuf> {
    let set = appiconset_dir(workspace)?;
    largest_png(&set)
}

/// Bounded breadth-first search for an `*.appiconset` folder, preferring one
/// called `AppIcon` at any depth.
fn appiconset_dir(workspace: &Path) -> Option<PathBuf> {
    const MAX_DEPTH: usize = 3;
    let mut level = vec![workspace.to_path_buf()];
    let mut fallback = None;
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for dir in level {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            paths.sort();
            for path in paths {
                if !path.is_dir() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if name.ends_with(".appiconset") {
                    if name == "AppIcon.appiconset" {
                        return Some(path);
                    }
                    fallback.get_or_insert(path);
                    continue;
                }
                if name.starts_with('.') || NO_MARKS.contains(&name) {
                    continue;
                }
                next.push(path);
            }
        }
        level = next;
    }
    fallback
}

/// The largest PNG inside an app icon set. Asset catalogues name each size by
/// its pixel dimension (`1024.png`, `512.png`, sometimes `512 1.png`), so the
/// leading number is the declared size and no decode is needed to pick one.
fn largest_png(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    let mut unlabelled: Option<PathBuf> = None;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return None;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let is_png = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
        if !is_png || !path.is_file() {
            continue;
        }
        let declared = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|digits| digits.parse::<u64>().ok());
        match declared {
            Some(size) if best.as_ref().is_none_or(|(best, _)| size > *best) => {
                best = Some((size, path));
            }
            Some(_) => {}
            None => {
                unlabelled.get_or_insert(path);
            }
        }
    }
    best.map(|(_, path)| path).or(unlabelled)
}

/// The Android launcher icon, densest drawable first. `ic_launcher` is the
/// manifest's default name, and the adaptive (`mipmap-anydpi-v26`) variant is
/// XML — so the density buckets are the ones holding a bitmap.
fn android_icon(workspace: &Path) -> Option<PathBuf> {
    const DENSITIES: &[&str] = &[
        "mipmap-xxxhdpi",
        "mipmap-xxhdpi",
        "mipmap-xhdpi",
        "mipmap-hdpi",
        "mipmap-mdpi",
        "mipmap",
    ];
    for res in ["app/src/main/res", "android/app/src/main/res"] {
        let res = workspace.join(res);
        for density in DENSITIES {
            if let Some(path) = first_ext(&res.join(density), "ic_launcher") {
                return Some(path);
            }
        }
    }
    None
}

/// The conventional folders, icon-named files before wordmarks. Only the first
/// non-empty group is answered: a project that has an `icon` never needs its
/// `logo` weighed against it.
fn conventional(workspace: &Path) -> Vec<Candidate> {
    for stems in [ICON_STEMS, WORDMARK_STEMS] {
        let mut found = Vec::new();
        for (dir_index, dir) in DIRS.iter().enumerate() {
            let dir = workspace.join(dir);
            for (stem_index, stem) in stems.iter().enumerate() {
                let Some(path) = first_ext(&dir, stem) else {
                    continue;
                };
                found.push(Candidate {
                    shape: shape(&path),
                    path,
                    rank: 200 + (dir_index as u16) * 16 + stem_index as u16,
                });
            }
        }
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// Any mark-named image in the project, found by a bounded walk. Last resort:
/// it costs a directory walk, so [`find`] only runs it when the lookups that
/// ask the project directly came up empty-handed.
fn scan(workspace: &Path) -> Vec<Candidate> {
    let mut builder = ignore::WalkBuilder::new(workspace);
    builder
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        // Only this project's own ignore files count, and a plain folder's
        // `.gitignore` counts too — the same rules the Explorer walks by.
        .parents(false)
        .require_git(false)
        .follow_links(false)
        .max_depth(Some(SCAN_DEPTH))
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            entry
                .file_name()
                .to_str()
                .is_none_or(|name| !NO_MARKS.iter().any(|skip| skip.eq_ignore_ascii_case(name)))
        });
    let mut found = Vec::new();
    for entry in builder.build().flatten().take(SCAN_ENTRIES) {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let Some(stem_index) = MARK_STEMS
            .iter()
            .position(|mark| mark.eq_ignore_ascii_case(stem))
        else {
            continue;
        };
        if image_format(path).is_none() {
            continue;
        }
        found.push(Candidate {
            shape: shape(path),
            path: path.to_path_buf(),
            rank: 400 + (entry.depth() as u16) * 16 + stem_index as u16,
        });
    }
    found
}

/// The first existing `stem.ext` in `dir`, in [`EXTENSIONS`] order. A
/// directory that is not there costs one stat, so a project without a branding
/// folder stays cheap.
fn first_ext(dir: &Path, stem: &str) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    EXTENSIONS.iter().find_map(|ext| {
        let path = dir.join(format!("{stem}.{ext}"));
        path.is_file().then_some(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique scratch directory per call — tests share a process id.
    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("orbit-mark-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &Path, rel: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    /// A real PNG, so the shape of a test mark is read from its header.
    fn png(dir: &Path, rel: &str, width: u32, height: u32) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let pixels = vec![0u8; (width * height * 4) as usize];
        image::save_buffer(&path, &pixels, width, height, image::ColorType::Rgba8).unwrap();
    }

    fn svg(dir: &Path, rel: &str, view_box: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}"/>"#),
        )
        .unwrap();
    }

    #[test]
    fn missing_logo_is_none() {
        let dir = temp_dir("missing");
        assert_eq!(find(&dir), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn explicit_orbit_override_beats_everything() {
        let dir = temp_dir("override");
        svg(&dir, "public/icon.svg", "0 0 512 512");
        touch(&dir, ".orbit-pi/icon.svg");
        assert_eq!(find(&dir), Some(dir.join(".orbit-pi/icon.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_square_mark_beats_a_wide_wordmark_in_the_same_folder() {
        // The shape that used to letterbox `logo.png` into the square slot
        // while the app icon sat beside it.
        let dir = temp_dir("square");
        png(&dir, "assets/icons/logo.png", 1000, 200);
        png(&dir, "assets/icons/icon.png", 512, 512);
        assert_eq!(find(&dir), Some(dir.join("assets/icons/icon.png")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_svg_square_mark_is_read_from_its_viewbox() {
        let dir = temp_dir("viewbox");
        svg(&dir, "assets/logo.svg", "0 0 1200 300");
        svg(&dir, "assets/icon.svg", "0 0 256 256");
        assert_eq!(find(&dir), Some(dir.join("assets/icon.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_wordmark_is_used_when_it_is_all_there_is() {
        let dir = temp_dir("wordmark");
        png(&dir, "public/logo.png", 800, 300);
        assert_eq!(find(&dir), Some(dir.join("public/logo.png")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extension_preference_is_svg_then_png_then_ico() {
        let dir = temp_dir("extension");
        touch(&dir, "public/favicon.ico");
        assert_eq!(find(&dir), Some(dir.join("public/favicon.ico")));
        svg(&dir, "public/favicon.png", "0 0 32 32");
        assert_eq!(find(&dir), Some(dir.join("public/favicon.png")));
        svg(&dir, "public/favicon.svg", "0 0 32 32");
        assert_eq!(find(&dir), Some(dir.join("public/favicon.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_icon_a_project_declares_is_found_where_nothing_would_predict_it() {
        let dir = temp_dir("declared");
        std::fs::write(
            dir.join("index.html"),
            r#"<html><head><link rel="icon" href="/brand/mark.svg"></head></html>"#,
        )
        .unwrap();
        svg(&dir, "public/brand/mark.svg", "0 0 256 256");
        assert_eq!(find(&dir), Some(dir.join("public/brand/mark.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_declared_icon_resolves_against_a_nested_vite_root() {
        let dir = temp_dir("vite-root");
        std::fs::create_dir_all(dir.join("web")).unwrap();
        std::fs::write(
            dir.join("web/index.html"),
            r#"<link rel="icon" href="/brand.svg">"#,
        )
        .unwrap();
        svg(&dir, "web/public/brand.svg", "0 0 128 128");
        assert_eq!(find(&dir), Some(dir.join("web/public/brand.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_root_component_declaration_counts_and_its_comment_does_not() {
        let dir = temp_dir("jsx");
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(
            dir.join("app/root.tsx"),
            r#"
            {/* <link rel="icon" href="/old.svg" /> */}
            export default () => <link rel="shortcut icon" href="/new%20mark.svg" />;
            "#,
        )
        .unwrap();
        svg(&dir, "public/old.svg", "0 0 64 64");
        svg(&dir, "public/new mark.svg", "0 0 64 64");
        assert_eq!(find(&dir), Some(dir.join("public/new mark.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_comment_hides_the_declaration_it_contains() {
        let dir = temp_dir("html-comment");
        std::fs::write(
            dir.join("index.html"),
            r#"<!-- <link rel="icon" href="/old.svg"> --><link rel="icon" href="/new.svg">"#,
        )
        .unwrap();
        svg(&dir, "public/old.svg", "0 0 64 64");
        svg(&dir, "public/new.svg", "0 0 64 64");
        assert_eq!(find(&dir), Some(dir.join("public/new.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_declared_icon_beats_a_conventional_wordmark() {
        let dir = temp_dir("declared-wins");
        std::fs::write(
            dir.join("index.html"),
            r#"<link rel="icon" href="/mark.svg">"#,
        )
        .unwrap();
        svg(&dir, "public/mark.svg", "0 0 256 256");
        png(&dir, "public/logo.png", 1024, 1024);
        assert_eq!(find(&dir), Some(dir.join("public/mark.svg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_square_mark_anywhere_in_the_project_beats_a_wide_wordmark() {
        // Nothing conventional holds an icon, and the only named mark is a
        // wordmark: the bounded scan is what finds the real one.
        let dir = temp_dir("scan");
        png(&dir, "assets/logo.png", 1200, 300);
        png(&dir, "src/branding/mark.png", 512, 512);
        assert_eq!(find(&dir), Some(dir.join("src/branding/mark.png")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_scan_skips_vendored_and_output_trees() {
        let dir = temp_dir("prune");
        png(&dir, "node_modules/pkg/icon.png", 512, 512);
        png(&dir, "target/icon.png", 512, 512);
        png(&dir, "dist/icon.png", 512, 512);
        assert_eq!(find(&dir), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_xcode_project_takes_its_icon_from_the_asset_catalogue() {
        let dir = temp_dir("xcode");
        std::fs::create_dir_all(dir.join("App.xcodeproj")).unwrap();
        png(&dir, "web/public/favicon.png", 32, 32);
        png(&dir, "App/Assets.xcassets/AppIcon.appiconset/32.png", 32, 32);
        png(&dir, "App/Assets.xcassets/AppIcon.appiconset/1024.png", 256, 256);
        touch(&dir, "App/Assets.xcassets/AppIcon.appiconset/Contents.json");
        assert_eq!(
            find(&dir),
            Some(dir.join("App/Assets.xcassets/AppIcon.appiconset/1024.png"))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_swift_package_without_a_catalogue_still_searches_folders() {
        let dir = temp_dir("spm");
        touch(&dir, "Package.swift");
        png(&dir, "resources/icon.png", 256, 256);
        assert_eq!(find(&dir), Some(dir.join("resources/icon.png")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_android_project_takes_the_densest_launcher_icon() {
        let dir = temp_dir("android");
        png(&dir, "app/src/main/res/mipmap-mdpi/ic_launcher.png", 48, 48);
        png(&dir, "app/src/main/res/mipmap-xxxhdpi/ic_launcher.png", 192, 192);
        assert_eq!(
            find(&dir),
            Some(dir.join("app/src/main/res/mipmap-xxxhdpi/ic_launcher.png"))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_tauri_icon_folder_beats_the_root_wordmark() {
        let dir = temp_dir("tauri");
        png(&dir, "logo.png", 1024, 1024);
        png(&dir, "src-tauri/icons/icon.png", 512, 512);
        assert_eq!(find(&dir), Some(dir.join("src-tauri/icons/icon.png")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn directory_named_like_a_logo_is_not_a_hit() {
        let dir = temp_dir("dir");
        std::fs::create_dir_all(dir.join("logo.png")).unwrap();
        assert_eq!(find(&dir), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn percent_escapes_and_trailing_queries_are_resolved() {
        let dir = temp_dir("escape");
        svg(&dir, "public/team mark.svg", "0 0 64 64");
        assert_eq!(
            resolve_href(&dir, "index.html", "/team%20mark.svg?v=2#x"),
            vec![dir.join("public/team mark.svg")]
        );
    }

    #[test]
    fn an_attribute_name_must_stand_alone() {
        assert_eq!(attribute(r#"<svg stroke-width="4" width="512">"#, "width"), Some("512"));
        assert_eq!(attribute(r#"<svg viewBox='0 0 8 8'>"#, "viewBox"), Some("0 0 8 8"));
        assert_eq!(attribute(r#"<svg height="10">"#, "width"), None);
    }
}

#[cfg(test)]
mod scan_real {
    #[test]
    fn zz_scan() {
        let home = std::env::var("HOME").unwrap();
        let raw = std::fs::read_to_string(format!("{home}/.orbit-pi/workspaces.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        for w in v["workspaces"].as_array().unwrap() {
            let path = std::path::PathBuf::from(w["path"].as_str().unwrap());
            let started = std::time::Instant::now();
            match super::load(&path) {
                Some(image) => println!("OK   {:?} {:?} {}B {}ms", path.file_name().unwrap(), image.format, image.bytes.len(), started.elapsed().as_millis()),
                None => println!("NONE {} {}ms", path.file_name().unwrap().to_string_lossy(), started.elapsed().as_millis()),
            }
        }
    }
}
