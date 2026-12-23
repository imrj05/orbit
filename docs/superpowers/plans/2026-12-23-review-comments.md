# Review Comments Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Comment on lines in Orbit's Review pane, send the comments to the agent, and hold two-way threads with it.

**Architecture:** Threads are derived from the pi session, with no second store. A person's comments ride in the prompt text, the agent's actions are tool results from a new bundled extension, and a person's Resolve/Reopen is a custom entry written by an extension command. Rust folds the entries to draw threads and JavaScript folds them to answer the agent; both run one set of fixtures.

**Tech Stack:** Rust 1.100.1, GPUI 0.3.0, pi extension in plain ES modules (`node --test`), no new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-23-review-comments-design.md`

## Global Constraints

- Follow `AGENTS.md`; read `.agents/skills/orbit-design/SKILL.md` before Tasks 6, 8 and 9. No web UI, no new dependencies, no warnings.
- 20 drafts per message; 50 lines per comment; 4,000 characters per comment. Over a limit is refused with a notice, never cut.
- Markers in the prompt are never translated. All other visible text goes through `tr!`.
- Orbit's own tools only: permission exemptions need the tool's `sourceInfo.path` to equal `ORBIT_REVIEW_EXTENSION`.
- Subagents never get the extension. The Git page's embedded pane shows no comment controls.
- An SSH session never reads this machine's files for comments.
- Run one Cargo job at a time. Paths below are relative to the repo root; `src/` means `crates/orbit-pi/src/`.
- Commit messages end with the attribution lines the session gives.

**Decisions this plan adds to the spec**

- A person's reply to a resolved thread reopens it; otherwise the agent's default list would not show the reply. An agent's reply does not.
- A non-empty comment field is saved as a draft, not lost, when the person sends, opens another field, closes the pane or switches session.
- Quoted lines over 2,000 characters are stored and compared cut to 2,000 (minified files). Trailing `\r` is ignored.
- A thread inside collapsed context shows under that "unchanged lines" row.

## Review Focus

1. **Windows line endings:** a comment on a CRLF file must stay on its line, not turn Outdated → Task 3.
2. **The same text on many lines** (`}`), after lines moved: the thread goes to the nearest match → Task 3.
3. **A partly staged file is listed twice:** the thread shows once → Task 3.
4. **A comment whose own text looks like a marker or has blank lines** must round-trip whole → Task 1.
5. **Switching session or sending with a half-written comment open** must not lose it or put it in the wrong session → Task 8.

## File Structure

| File | Responsibility |
|---|---|
| `contrib/orbit-review-extension/threads.js` | Parse prompt blocks; fold branch entries into threads |
| `contrib/orbit-review-extension/tools.js` | The four tools and their file checks |
| `contrib/orbit-review-extension/index.js` | Registration and `/orbit-review-state` |
| `contrib/orbit-review-extension/fixtures/{format,fold}.json` | Cases shared by Rust and JavaScript |
| `src/review_comments/mod.rs` | Types, limits, thread ids |
| `src/review_comments/format.rs` | Prompt blocks: write and read |
| `src/review_comments/log.rs` | Session entries → threads, live overlay |
| `src/review_comments/place.rs` | Thread → diff row |
| `src/app/review_comments_ui.rs` | Drafts, composer rows, sync with pi, state command |
| `src/sidepane/comments.rs` | Gutter button, selection, field, threads (child module of `sidepane.rs`) |

---

### Task 1: The prompt format, in Rust and JavaScript

**Files:**
- Create: `contrib/orbit-review-extension/{package.json,threads.js,threads.test.mjs,fixtures/format.json}`, `src/review_comments/{mod.rs,format.rs}`
- Modify: `src/main.rs` (add `mod review_comments;` beside `mod annotation;`)

**Interfaces — Produces (Rust, all `pub(crate)`):**

```rust
pub const MAX_DRAFTS: usize = 20;
pub const MAX_LINES: usize = 50;
pub const MAX_BODY_CHARS: usize = 4_000;
pub const MAX_QUOTE_LINE_CHARS: usize = 2_000;
pub enum Side { Old, New }                      // "old" / "new"
pub struct Anchor { pub path: String, pub side: Side, pub start: u32, pub end: u32, pub quote: Vec<String> }
pub enum Block { Comment { thread: String, anchor: Anchor, body: String }, Reply { thread: String, body: String } }
pub fn new_thread_id(taken: impl Fn(&str) -> bool) -> String;   // r + [0-9a-z]{6}
pub fn quote_line(raw: &str) -> String;                          // drop trailing \r, cut to MAX_QUOTE_LINE_CHARS
// format.rs
pub const INTRO: &str = "Review comments. Answer each in its thread with review_reply; call review_resolve when it is done.";
pub fn fold(text: &str, blocks: &[Block]) -> String;
pub fn split(text: &str) -> (Vec<Block>, &str);
```

**Produces (JS, `threads.js`):** `INTRO`, `THREAD_ID` (`/^r[0-9a-z]{6}$/`), `quoteLine(raw)`, `parseMessage(text) → { blocks, rest }` with blocks `{ kind: "comment", thread, path, side, start, end, quote, body }` or `{ kind: "reply", thread, body }`.

The format, exactly:

```text
<INTRO>

[review r7k2mq new 42-43] src/my file.rs
> first line
>
  Comment text, two spaces before every line.
  
  A blank comment line is two spaces.

[review-reply r3f9aa]
  Reply text.

the typed message
```

`package.json` copies the subagents one with name `orbit-review-bridge`.

- [ ] **Step 1: Check the build baseline.** Run `cargo check -p orbit-pi`. Expected: finishes with no warnings. If this machine lacks a system library, install it with `apt-get`; if that fails, stop and report.
- [ ] **Step 2: Write `format.json`** as `[{ "name", "text", "blocks", "message" }]`, where `message` is the exact folded string. Cases: one comment with text; comment and reply with no text; a range with a blank quoted line; a path with spaces and `]`; a body with a blank line; a body whose lines are `[review raaaaaa new 1-1] x`, `> quoted` and the INTRO; text starting with `> a quote`; text ending with an `@src/main.rs` line. Add `[{ "name", "message", "rest" }]` cases under a second key `plain` that must give no blocks and `rest == message`: ordinary prose; INTRO alone; INTRO followed by a malformed header.
- [ ] **Step 3: Write the failing tests.** Rust: `folding_every_fixture_gives_its_message`, `splitting_every_fixture_gives_its_blocks_and_text`, `messages_that_are_not_reviews_stay_whole`, `quote_line_drops_a_carriage_return_and_cuts_long_lines` (2,001 `é` → 2,000), `thread_ids_avoid_taken_ones`. Node: the same two parse checks through `parseMessage`. Rust reads the fixture with `include_str!`.
- [ ] **Step 4: Run them.** `cargo test -p orbit-pi --bin orbit-pi review_comments` and `node --test contrib/orbit-review-extension/*.test.mjs`. Expected: both fail (missing items).
- [ ] **Step 5: Implement both sides.** Parse block by block after INTRO, splitting at `\n\n`; stop at the first block that is not valid and return the rest from there. Zero valid blocks means the whole message is `rest`, INTRO included. Take id randomness from `uuid` or whatever the crate already uses for ids; add nothing.
- [ ] **Step 6: Run both commands again.** Expected: PASS.
- [ ] **Step 7: Commit** `feat(review): add the review comment prompt format`.

### Task 2: Fold session entries into threads

**Files:**
- Create: `contrib/orbit-review-extension/fixtures/fold.json`, `src/review_comments/log.rs`
- Modify: `threads.js`, `threads.test.mjs`, `src/review_comments/mod.rs`

**Interfaces — Consumes:** Task 1. **Produces (Rust):**

```rust
pub enum Author { You, Agent }
pub struct Comment { pub author: Author, pub body: String }
pub struct Thread { pub id: String, pub anchor: Anchor, pub comments: Vec<Comment>, pub resolved: bool }
pub enum LiveKey { Tool(String), Prompt(String) }        // toolCallId, or the full prompt text
#[derive(Default)] pub struct ReviewLog { .. }
impl ReviewLog {
    pub fn clear(&mut self);
    pub fn cursor(&self) -> Option<&str>;                // last entry id seen
    pub fn extend(&mut self, entries: &[Value], leaf: Option<&str>) -> bool;   // true when threads changed
    pub fn apply_tool_result(&mut self, tool_call_id: &str, details: &Value) -> bool;
    pub fn apply_prompt(&mut self, message: &str) -> bool;
    pub fn drop_prompt(&mut self, message: &str) -> bool;
    pub fn threads(&self) -> &[Thread];                  // oldest first
}
```

**Produces (JS):** `foldEntries(entries) → [{ id, path, side, start, end, quote, comments: [{ author: "you"|"agent", body }], resolved }]` over an already-ordered branch.

Records, by where they come from:

| Entry | Record |
|---|---|
| `type: "message"`, role `user` | its blocks (`content` is a string or an array; use the text blocks joined by `\n\n`) |
| `type: "message"`, role `toolResult`, `toolName` starting `review_`, not `isError` | `details` with `v: 1` and `review: "comment" \| "reply" \| "state"` |
| `type: "custom"`, `customType: "orbit:review"` | `data` `{ v: 1, thread, resolved }` |

`details` shapes: `{ v, review: "comment", thread, path, side, start, end, quote, body }`, `{ v, review: "reply", thread, body }`, `{ v, review: "state", thread, resolved }`.

- [ ] **Step 1: Write `fold.json`** as `[{ "name", "entries", "leafId", "threads" }]`: comment then agent reply then resolve; reopen by custom entry; a person's reply reopens and an agent's does not; an agent comment; a second comment with a used id is ignored; reply or state for an unknown thread is ignored; `v: 2`, missing fields and `isError` are skipped; two branches where only the leaf's branch counts; entries before a `compaction` entry still count.
- [ ] **Step 2: Write the failing tests.** Rust: `every_fold_fixture_gives_its_threads`; `entries_in_two_batches_equal_one_batch`; `moving_the_leaf_drops_the_other_branch`; `a_live_tool_result_shows_once_after_its_entry_arrives`; `a_live_prompt_shows_once_after_its_entry_arrives`; `a_refused_prompt_is_dropped`. Node: the fixture test, walking `parentId` from `leafId` first.
- [ ] **Step 3: Run both commands from Task 1.** Expected: FAIL.
- [ ] **Step 4: Implement.** Keep every entry's id and parent but only review records, not whole entries. Live records fold after the stored ones and are removed when `extend` sees their key. Cache the folded threads.
- [ ] **Step 5: Run.** Expected: PASS.
- [ ] **Step 6: Commit** `feat(review): fold review threads from session entries`.

### Task 3: Place threads on diff rows

**Files:**
- Create: `src/review_comments/place.rs`
- Modify: `src/review.rs` (add `Gap::hidden_lines(&self) -> &[Line]`), `src/review_comments/mod.rs`

**Interfaces — Produces:**

```rust
#[derive(Default)]
pub struct Placement {
    pub at: HashMap<usize, Vec<usize>>,        // snapshot line index → anchor indexes
    pub outdated: HashMap<usize, Vec<usize>>,  // file index → anchor indexes
    pub elsewhere: Vec<usize>,
}
pub fn place(snapshot: &review::Snapshot, anchors: &[&Anchor]) -> Placement;
/// The anchor for rows `from..=to`, or why there is none.
pub fn anchor_for(snapshot: &review::Snapshot, from: usize, to: usize) -> Result<Anchor, AnchorError>;
pub enum AnchorError { NoLine, TooLong }
```

`anchor_for` takes its side from row `from`: `Deletion` is `Old`, others `New`. It collects that side's rows between the two, stops at the file's edge, and skips gap rows only if nothing is hidden there; a range over hidden lines includes them.

- [ ] **Step 1: Write the failing tests**, building snapshots with `review::parse_collected`: `a_thread_sits_at_its_line`, `a_moved_line_takes_its_thread_along`, `repeated_text_goes_to_the_nearest_match` (`}` at 10 and 40, anchor at 38 → 40), `a_crlf_line_still_matches`, `a_partly_staged_file_shows_a_thread_once` (first listed copy that matches), `a_changed_line_is_outdated_under_its_file`, `a_file_not_listed_goes_elsewhere`, `old_and_new_sides_do_not_mix`, `a_thread_in_hidden_context_sits_on_the_gap_row`, `a_range_over_fifty_lines_is_refused`, `a_row_without_a_number_has_no_anchor`, `a_drag_backwards_gives_the_same_range`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi review_comments::place`. Expected: FAIL.
- [ ] **Step 3: Implement.** Match first by number plus last line's text on that side, then by the whole quote standing together with the end line nearest to `anchor.end` (ties: the earlier). Compare through `quote_line`.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): place review threads on diff lines`.

### Task 4: The extension's tools and command

**Files:**
- Create: `contrib/orbit-review-extension/{tools.js,index.js,tools.test.mjs,index.test.mjs}`

**Interfaces — Consumes:** `threads.js`. **Produces:** default `activate(pi)` registering `review_comments`, `review_comment`, `review_reply`, `review_resolve` and the command `orbit-review-state`, whose argument is `{"thread":"r…","resolved":true}`.

- [ ] **Step 1: Write the failing tests** with a fake `pi` and temp directories (real `git init` where a root is needed):
  - `review_comments` lists open threads only, `all: true` adds resolved ones, and an empty list says "No open review comments."
  - `review_reply` and `review_resolve` return the `details` of Task 2; an unknown thread throws with `Call review_comments to list them.`
  - `review_comment` quotes the file's lines as on disk, is relative to the Git root from a subfolder, falls back to `ctx.cwd` without Git, and returns `side: "new"`.
  - It refuses `../x`, an absolute path outside the root, a symlink leading out, a line past the end, `endLine < line`, 51 lines, a file over 5 MB, a binary file, an empty body and a 4,001-character body.
  - Two comments in one turn get different ids, neither used by a thread on the branch.
  - The command appends `orbit:review` with `{ v: 1, thread, resolved }`; bad JSON or an unknown thread appends nothing.
- [ ] **Step 2: Run** `node --test contrib/orbit-review-extension/*.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.** Register at load, as plain JSON-schema parameters like the subagents extension. Read threads from `ctx.sessionManager.getBranch()` on each call, plus ids issued since. Errors are thrown so pi marks them. Put this in the tools' guidelines: "Answer review comments in their threads with review_reply. Call review_resolve only when the comment is done. When asked to review changes, leave comments on lines with review_comment instead of listing them in chat."
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): add the review extension`.

### Task 5: Load it everywhere, with the right permissions

**Files:**
- Modify: `src/bundled_extensions.rs`, `contrib/orbit-remote-extension/{index.mjs,index.test.mjs}`, `contrib/orbit-guard-extension/{policy.js,index.js,policy.test.mjs,index.test.mjs}`, `contrib/orbit-workflow-extension/{policy.js,index.js,policy.test.mjs,index.test.mjs}`

**Interfaces — Produces:** env `ORBIT_REVIEW_EXTENSION` (absolute entry path); guard `isReviewTool(toolName, tools, expectedPath) → boolean`; workflow `provenReviewTools(tools, expectedPath) → Set<string>`.

- [ ] **Step 1: Write the failing tests.**
  - Guard: each of the four names from the expected path is allowed in supervised and auto-accept-edits; the same name from another path, registered twice, or with no path still asks; an Ask or Deny rule on the tool still wins.
  - Workflow: in Plan and Ask the proven tools stay active and are not blocked; unproven ones are removed and blocked.
  - Rust: `the_review_extension_ships_every_file_it_imports`; extend `the_spawn_env_lists_only_the_guardrail_extensions` so it asserts review is absent; `the_remote_launch_fits_in_one_shell_argument` still passes.
  - Remote: the installed entry registers the four tools and sets `ORBIT_REVIEW_EXTENSION` to its own entry, replacing any inherited value.
- [ ] **Step 2: Run** the three `node --test` sets and `cargo test -p orbit-pi --bin orbit-pi bundled_extensions`. Expected: FAIL.
- [ ] **Step 3: Implement.** Add a `review` slot, `REVIEW_FILES`, `install_review_extension()` (`review-extension`), its place in `extension_paths()` and the env var in `spawn`. Add `("review", REVIEW_FILES)` to `remote_assets()`. In the guard, pass `selfGated: isSelfGated(..) || isReviewTool(..)`. In the workflow extension, pass the union of both proven sets and accept review names as observers. Update the module comments that count the extensions.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): load the review extension in local and SSH sessions`.

### Task 6: Drafts, sending and sent cards

**Files:**
- Create: `src/app/review_comments_ui.rs`, `src/app/review_comments_tests.rs`
- Modify: `src/app.rs`, `src/app/{composer_ops,session,view,rewind_ui}.rs`, `src/transcript_view.rs`, `crates/orbit-pi/locales/en.yml`

**Interfaces — Produces:**

```rust
#[derive(Clone)] pub(crate) struct ReviewDraft { pub id: String, pub kind: DraftKind, pub body: String }
#[derive(Clone)] pub(crate) enum DraftKind { Comment(Anchor), Reply { thread: String } }  // a Comment's id is its thread id
// OrbitApp { review_drafts: Vec<ReviewDraft>, .. }
fn save_review_draft(&mut self, draft: ReviewDraft, cx: &mut Context<Self>) -> bool;  // same id replaces; false = refused with a toast
fn remove_review_draft(&mut self, id: &str, cx: &mut Context<Self>);
fn review_drafts_row(&self, theme: Theme, cx: &Context<Self>) -> Option<AnyElement>;
```

A reply's id is `reply-<thread>`, so a thread has one reply draft at most.

- [ ] **Step 1: Write the failing tests**, using the `window_app` and `RecordingPi` patterns of `annotation_tests.rs`: `drafts_follow_their_session`, `the_twenty_first_draft_is_refused_with_a_toast`, `a_body_over_the_limit_is_refused`, `drafts_alone_make_send_live`, `a_failed_send_keeps_the_drafts`, `sending_puts_comments_before_quotes_text_and_files` (assert the exact message), `removing_a_draft_leaves_the_others`. In `transcript_view.rs`: `a_sent_review_message_draws_comment_cards_and_the_typed_text`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi review_comments`. Expected: FAIL.
- [ ] **Step 3: Implement the state.** Add the field to `OrbitApp` and `ComposerDraft`, and treat it like `annotations` at every place `rg -n '\bannotations\b' src/app.rs src/app` shows: draft emptiness, save, restore, clear, send, all restore-on-refusal paths, send-live, suggestion, rewind and draft checks.
- [ ] **Step 4: Implement the rows and cards.** One row per draft above the quotes: file name and lines (or `Reply:`), the body on one line, a remove button. Four rows show, the rest scroll. In `render_user_bubble`, call `review_comments::format::split` before `annotation::split`; draw each block as a card with path, lines, code clamped to four lines, and body.
- [ ] **Step 5: Run**, plus `cargo test -p orbit-pi --bin orbit-pi annotation`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(review): hold review drafts in the composer and send them`.

### Task 7: Keep threads in step with pi

**Files:**
- Modify: `src/app/{review_comments_ui,events,runtime,session,session_tree_ui}.rs`, `src/app.rs`, `src/app/review_comments_tests.rs`

**Interfaces — Consumes:** `ReviewLog`. **Produces:**

```rust
// OrbitApp { review_log: ReviewLog, .. }
fn sync_review_log(&mut self);                      // coalesced get_entries { since: cursor }
fn can_set_review_state(&self) -> bool;             // pi alive, not detached, command registered
fn set_review_resolved(&mut self, thread: &str, resolved: bool, cx: &mut Context<Self>);
```

- [ ] **Step 1: Write the failing tests** with a scripted pi: `opening_a_session_reads_its_threads`; `switching_sessions_never_shows_the_other_ones_threads` (a late reply is ignored); `a_dead_cursor_reads_from_the_start` (`Entry not found`); `a_tool_result_shows_before_its_entry`; `resolve_sends_the_command_and_adds_no_message`; `resolve_is_off_without_the_command_or_without_pi`; `the_command_is_not_in_the_slash_menu`; `quota_polling_is_not_affected` (each keeps its own cursor).
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi review_comments`. Expected: FAIL.
- [ ] **Step 3: Implement.** Track the request id as `tree_fetch_id` does, routed before the quota handler; one request in flight, one more if asked meanwhile. Sync after a session is active, a user message or review tool ends, the run settles, compaction ends, and a tree move, rewind, fork or state command replies. Clear the log where `reset_quota_entries` is called and on `adopt_client`. Send the state command with `send_tracked` as `generate_session_title` does; claim it out of `slash_commands` as `claim_tree_command` does. On an idle send with comments call `apply_prompt`, and `drop_prompt` if pi refuses it. A queued message shows in the queue until pi takes it.
- [ ] **Step 4: Run**, plus `quota` and `session_tree` filters. Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): follow review threads in the open session`.

### Task 8: Commenting in the Review pane

**Files:**
- Create: `src/sidepane/comments.rs`
- Modify: `src/sidepane.rs`, `src/diff_view.rs`, `src/commands.rs`, `src/main.rs`, `src/app.rs`, `src/git.rs`, `src/app/review_comments_ui.rs`, `crates/orbit-pi/locales/en.yml`

**Interfaces — Consumes:** Tasks 3, 6, 7. **Produces:**

```rust
#[derive(Clone, Default, PartialEq)]
pub(crate) struct ReviewThreads { pub threads: Vec<Thread>, pub drafts: Vec<ReviewDraft>, pub can_set_state: bool }
pub(crate) enum ReviewCommentEvent { Save(ReviewDraft), Remove(String), SetResolved { thread: String, resolved: bool } }
impl EventEmitter<ReviewCommentEvent> for SidePane {}
impl SidePane {
    pub(crate) fn set_review_threads(&mut self, view: Rc<ReviewThreads>, cx: &mut Context<Self>);
    pub(crate) fn take_open_draft(&mut self, cx: &mut Context<Self>) -> Option<ReviewDraft>;  // closes the field
    pub(crate) fn reveal_thread(&mut self, thread: &str, cx: &mut Context<Self>) -> bool;
}
// git.rs: folder below the repository root, "" at the root, e.g. "apps/web/"
pub fn repo_prefix(cwd: &Path) -> String;
```

New commands in the registry, context `ReviewDiffTree`: `ReviewComment` (`m`), `ReviewThreadNext` (`t`), `ReviewThreadPrev` (`shift-t`). `ReviewComment` is also in the palette as **Comment on Changes** and opens the pane if it is closed. Field context `ReviewCommentField`: `secondary-enter` saves, `escape` cancels.

- [ ] **Step 1: Write the failing tests** in `sidepane.rs`'s test module: `the_plus_button_opens_a_field_under_its_line` (unified and split); `dragging_picks_a_range_on_one_side`; `a_line_without_a_number_has_no_button`; `the_git_page_pane_has_no_comment_controls`; `m_then_arrows_then_enter_comments_from_the_keyboard`; `escape_warns_once_when_there_is_text_and_then_discards`; `enter_confirming_an_ime_candidate_does_not_save`; `the_field_follows_its_line_through_a_reload` and keeps its text under Outdated when the line is gone. In `review_comments_tests.rs`: `an_open_field_is_saved_as_a_draft_on_send` (and is in the sent message), `…_on_session_switch` (in the old session's draft, not the new one's), `…_when_the_pane_closes`. In `git.rs`: `repo_prefix` at the root, in a subfolder, and outside Git.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi sidepane` and `… review_comments`. Expected: FAIL.
- [ ] **Step 3: Implement.** Wrap the code row in `render_diff_line` so the anchor's last row also holds the field and draft cards; keep one list row per diff line. In split view, a line drawn by its pair (`split_pairing.secondary`) hands its content to that pair's row. Comment content uses `pinned_row`, so it does not pan with unwrapped code. Call `remeasure_diff_rows` when a height changes, not on every frame. Only one field is open at a time. Snapshots built from recorded calls use workspace-relative paths: prefix them with `repo_prefix`, read off the UI thread, for local sessions.
- [ ] **Step 4: Run.** Expected: PASS, with the older sidepane tests unchanged.
- [ ] **Step 5: Commit** `feat(review): comment on lines in the Review pane`.

### Task 9: Threads in the pane and tool rows in the transcript

**Files:**
- Modify: `src/sidepane/comments.rs`, `src/sidepane.rs`, `src/transcript_view.rs`, `src/app/{view,review_comments_ui}.rs`, `crates/orbit-pi/locales/en.yml`

**Interfaces — Consumes:** everything above. **Produces:** `ReviewThreadOpener = Rc<dyn Fn(String, &mut Window, &mut App)>`, passed to the transcript the way `ImageOpener` is.

- [ ] **Step 1: Write the failing tests.** Pane: `an_open_thread_shows_who_wrote_each_comment`; `a_resolved_thread_folds_to_one_line_with_reopen`; `resolve_is_disabled_with_a_reason`; `an_outdated_thread_shows_its_original_code`; `threads_on_unlisted_files_are_under_not_in_this_view`; `t_steps_through_open_threads_and_expands_a_collapsed_file`; `the_header_counts_open_threads`; `a_new_agent_comment_keeps_the_scroll_position`. Transcript: `review_tool_calls_draw_one_short_row`, `a_failed_review_call_shows_its_error`, `clicking_a_row_opens_its_thread`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi sidepane` and `… transcript_view`. Expected: FAIL.
- [ ] **Step 3: Implement** what the spec's *What the person sees* section describes. Comment bodies render with the transcript's Markdown renderer. **Not in this view** and the open field with no line sit above the list, not inside it. Clicking a composer row, a sent card or a tool row calls `reveal_thread`; when the thread is not in the current source, open the pane and show it under **Not in this view**.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): show review threads beside the code`.

### Task 10: Languages, accessibility, docs and the full check

**Files:**
- Modify: `crates/orbit-pi/locales/*.yml`, `src/app/a11y_tests.rs`, `src/app/review_comments_tests.rs`, `INTENT.md`, `README.md`, `CHANGELOG.md`, `docs/agent-reference.md`

- [ ] **Step 1: Add the end-to-end test** `a_review_round_trip_survives_a_reload` with a scripted pi: save a draft, send, the pi returns an agent reply and a resolve, check the pane, reopen the session, check it is the same.
- [ ] **Step 2: Add accessibility tests:** `broken_controls()` is empty with a field open, a thread open and a resolved thread shown; the gutter button's name includes its line number.
- [ ] **Step 3: Translate.** Run `python3 scripts/check_i18n.py --sync`, then write the new lines in all nine languages.
- [ ] **Step 4: Update the docs:** INTENT decision **D34 — Review threads live in the pi session** and *Implementation status*; README *Review and Git*; CHANGELOG `[Unreleased]`; the new files and shortcuts in `docs/agent-reference.md`.
- [ ] **Step 5: Run everything**, each expected to pass with no warnings:

```bash
python3 scripts/check_i18n.py && python3 scripts/check_a11y.py && python3 scripts/check_states.py
node --test contrib/orbit-{review,guard,workflow,remote}-extension/*.test.mjs
cargo clippy -p orbit-pi --all-targets -- -D warnings
cargo test -p orbit-pi --bin orbit-pi
git diff --check
```

- [ ] **Step 6: Commit** `docs(review): describe review comments`.
- [ ] **Step 7: List what still needs a person** in the final report: mouse and keyboard in the real app, light and dark, wrapped and panned, a real pi session, and a real SSH host. Do not claim any of these from tests.
