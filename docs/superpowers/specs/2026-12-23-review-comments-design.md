# Review comments — design

Status: approved · 2026-12-23 · adds a new decision to INTENT.md

## Intent

Orbit shows what the agent changed, but feedback on a change has to be typed as
prose in the chat ("in `move.rs`, around line 42, the thing about width…"). This
feature lets a person comment on the lines themselves and lets the agent answer
there. It came out of comparing Orbit with Pi Roam, which has it.

Success: a person marks three lines in Review, writes a comment on each and
presses Send once. The agent fixes two, replies on the third and resolves what
it fixed. The person sees every answer beside the code it is about, today and
after a restart.

## Decided with the user

- **Two-way threads**, not one-way comments: the agent can reply, resolve and
  leave comments of its own.
- **Threads live in the pi session**, not in a repository or Orbit file.

Everything else here is the author's call, open to correction.

## Goals

1. Comment on a line or a range in the Review pane, unified or split.
2. Send all drafts in one message with the typed text.
3. The agent lists, replies to, resolves, reopens and adds comments.
4. Threads survive a restart, compaction and an SSH reconnect. They follow
   rewind, fork and clone, because they are read from the session's own branch.

## Non-goals

- Commenting on the Git page's Changes tab, or changing GitHub PR comments.
- Sharing threads between sessions, or with other people.
- Editing or deleting a comment after it is sent (resolve it instead).
- Giving subagents the review tools.
- Making the tools available in plain `pi` outside Orbit.

## Anti-goals

- A thread shown beside code it was not written about.
- A comment that disappears without a notice.
- A model call, or an approval prompt, only to change a thread's state.

## Approaches

| | How | Trade-off |
|---|---|---|
| **A. In the pi session (picked)** | Comments ride in the prompt; agent actions are tool results; state changes are custom entries. Orbit derives threads from them. | No second store, works over SSH, follows rewind. A new session starts with no threads. |
| B. Per repository | A review file per repository and branch, shared by sessions. | Review in one session, fix in another. Needs locking, a host-side copy for SSH, and cleanup; disagrees with a rewound session. |
| C. Orbit file per session | A file in `~/.orbit-pi/`. | B's syncing and SSH problems with none of its sharing. Dropped. |

A was picked because it keeps INTENT's rule that pi's session is the truth, and
because quotes and the quota bridge already work this way.

## What the person sees

```text
 41    let width = room.width;
 42 +  move_piece(&mut room, width);                    [+]
       ┌──────────────────────────────────────────────┐
       │ You     This races with the resize handler.  │
       │ Agent   Fixed: width is read under the lock. │
       │                           Reply    Resolve   │
       └──────────────────────────────────────────────┘

Composer   src/move.rs:42   This races with…        ×
           src/room.rs:10–14   Reply: still flickers ×
           Fix these, then run the tests.      [Send]
```

**Adding.** The line under the pointer shows a **+** in its gutter. Click it to
comment on that line, or drag from it over more lines for a range. A range
stays in one file and on one side: the old side for removed lines, the new side
for added and unchanged ones. Rows without a line number offer no **+**. The
field takes several lines; ⌘↵ (Ctrl+Enter) saves, and Esc
cancels. If the field has text, the first Esc only warns and the second discards.

**Keyboard.** With Review focused, `m` puts a line cursor on the current hunk;
↑/↓ move it, Shift+↑/↓ extend it, Enter opens the field, Esc leaves. `t` and
Shift+`t` go to the next and previous open thread. All of them are in the
command registry (D13), and the palette has **Comment on Changes**.

**Drafts.** A saved comment or reply is a draft: marked **Draft** under its
line, and one row above the composer. Clicking the row goes to the line. Either
place can edit or remove it. Drafts are part of the session's composer draft,
like quotes: they survive switching sessions, not quitting Orbit. The rows
scroll after four, so they never push the message box away.

**Sending.** Nothing goes out until Send, and drafts alone are enough to send.
During a run they queue or steer like any message. The sent message shows the
comments as cards that open their thread. If the send is refused, the drafts
come back.

**Threads.** An open thread shows in full. A resolved one folds to one line
with **Reopen**. The header shows the number of open threads; clicking it steps
through them. Resolve and Reopen apply at once, with no model call; both are
disabled, with a reason, while pi is disconnected.

**Agent comments.** They appear under their line, marked **Agent**, without
waiting for the turn to end. In the transcript, each review tool call is a short
row ("Replied on src/move.rs:42") that opens the thread.

**Moved and changed code.** A thread shows at its line when that line still has
the same text; otherwise where the same lines still stand together on that side
of that file, nearest first. If neither is found:
- in a file this view lists, it is **Outdated**, shown under the file's header
  with the code it was written about;
- in a file this view does not list, it is under **Not in this view (n)** at
  the top of the diff.

An outdated draft can still be sent; it carries its original code.

**Limits.** 20 drafts per message, 50 lines per comment, 4,000 characters per
comment. Each limit is refused with a notice, never cut silently.

## What the agent gets

Four tools, from a new bundled extension `contrib/orbit-review-extension/`:

| Tool | Does |
|---|---|
| `review_comments({ all? })` | Lists open threads, oldest first; `all` includes resolved ones. |
| `review_reply({ thread, body })` | Replies in a thread. |
| `review_resolve({ thread, resolved? })` | Resolves it; `resolved: false` reopens it. |
| `review_comment({ path, line, endLine?, body })` | Comments on lines of a file as it is on disk now. |

- `path` is relative to the repository root (the working folder when there is no
  repository). A path that leaves that root, after following links, is refused,
  as is a line past the file's end or more than 50 lines.
- An unknown thread is an error that says how to list threads.
- Tool guidance: answer review comments in their threads, and resolve only what
  is done. When asked to review, comment on lines instead of listing them in
  chat.

**Permissions.** The tools change no code, so they run in every access mode
without a prompt and stay available in Plan and Ask. That applies only to a tool
proven to come from Orbit's own entry point, by the same check the computer-use
tools get. A user's own Ask or Deny rule still wins outside Full access.

## How it is stored

Three kinds of record, all in the session file:

1. **A person's comments and replies: the prompt text.** Orbit picks the thread
   id: `r` and six random base-36 characters, unique in the session.

   ```text
   Review comments. Answer each in its thread with review_reply; call
   review_resolve when it is done.

   [review r7k2mq4 new 42-42] src/move.rs
   > move_piece(&mut room, width);
     This races with the resize handler.
     It needs the lock.

   [review-reply r3f9aa1]
     Still flickers on a slow resize.

   Fix these, then run the tests.
   ```

   Comment lines are indented two spaces, and blank ones keep the indent, so an
   empty line always ends a block. The blocks lead the message, before
   quotes, typed text and files. Markers are never translated. As with quotes, a
   typed message that opens with this exact shape reads back as a comment.
2. **The agent's actions: tool results.** Their `details` carry a version, the
   action, the thread and, for a new comment, its anchor.
3. **The person's Resolve and Reopen: a custom entry** (`orbit:review`), which
   never reaches the model. Orbit asks for it with an extension command,
   `/orbit-review-state`, which pi runs without starting a turn, also mid-run.
   That is how **Generate title** already works. `review_comments` reports the
   state, so the agent sees it the next time it lists.

An **anchor** is path, side, first and last line, and the lines' text.

Threads are a fold over the entries on the session's current branch, from the
root to the leaf `get_entries` names. Orbit does it in Rust to draw them, and
the extension does it in JavaScript to answer `review_comments`. Both run
against one set of fixtures, so they cannot drift apart. Unknown versions
and broken records are skipped. Orbit reads the entries when a session opens and
after a compaction, rewind or fork, then only new ones; a finishing review tool
updates the pane at once and the entries confirm it. This read has its own
cursor, so the quota poll keeps its own.

## Where it touches the code

- `contrib/orbit-review-extension/`: tools, command, fold, tests.
- `bundled_extensions.rs` and `contrib/orbit-remote-extension/`: load it locally
  and in the SSH bundle. It is not among the extensions given to subagents.
- `orbit-guard-extension/policy.js`, `orbit-workflow-extension/policy.js`: the
  permission rule above.
- New pure Rust module: format, fold and placement, with no GPUI.
- `sidepane.rs`, `diff_view.rs`: gutter button, selection, threads. A thread is
  drawn in the list row of its last line, so rows stay one per diff line. The
  Git page's embedded pane does not turn any of this on.
- `app/composer_ops.rs`, `app/session.rs`, `transcript_view.rs`: draft rows,
  send, sent cards, tool rows.
- `commands.rs`, `locales/en.yml`, then the usual sync and translations.

UI work follows `.agents/skills/orbit-design/SKILL.md`: existing theme roles and
components, names and roles for screen readers, focus rings, Reduce Motion.

## When something is missing

- **The extension could not load:** comments still send as readable text and
  still show. Resolve is disabled and says why.
- **Plain `pi`:** the comments read as normal text; there are no review tools.
- **A diff reload while a field is open:** the field stays with its line if the
  line is found, else it moves under **Outdated** with its text intact.
- **SSH:** paths, tools and entries are all the host's; nothing reads this
  machine's files.

## How we know it works

- Rust: format round trip (multi-line, blank lines, odd paths, mixed with quotes
  and files); fold (order, reply, resolve, reopen, branches, broken records);
  placement (same line, moved, repeated text, gone, other side); limits; refused
  sends restore drafts; drafts stay with their session.
- Node: each tool, path escapes, unknown thread, the command, and the shared
  fixtures; guard and workflow allow only Orbit's own tools.
- A scripted pi, end to end: send, agent replies, resolve, reload.
- `check_i18n.py`, `check_a11y.py`, `check_states.py`.
- By hand in the app: unified and split, wrapped and panned, mouse and keyboard,
  local and SSH, light and dark.

## Changed while building

Where this differs from the text above, this is what was built.

- **Matching takes the whole quote.** A thread sits on lines only if every
  quoted line still matches, even at its original line numbers. A range with one
  edited line is Outdated. The unmoved position in any copy of a
  file wins over a moved one. A trailing `\r` is ignored, and a quoted line is
  stored and compared cut to 2,000 characters.
- **Collapsed context.** A thread in it shows under the "unchanged lines" row.
- **Outdated needs proof.** A thread is Outdated only when the diff shows its
  original lines and they differ, in every listed copy of a partly staged file.
  When a copy does not cover them (SSH diffs, a very large or cut diff) it is
  under **Not in this view**, so some threads that are out of date read that way.
- **Recorded edits prove nothing.** All Changes, and Last Turn without a
  checkpoint, show what the calls wrote, and a command can have changed the file
  since. There a thread is placed or under **Not in this view**, never Outdated.
- **An open field follows the same rule.** Without its line it stands above the
  diff and says **Outdated** only when the lines are known to have changed, else
  **Not in this view**.
- **Moved lines in part of a file.** When not every copy holds the whole file or
  the thread's original lines, and none has them in place, a match elsewhere
  counts only if the quote has at least 12 letters or digits and stands exactly
  once over all copies. Short lines let go of their thread sooner.
- **A listed file with no rows** (cut from a very large diff) sends its threads
  to **Not in this view**.
- **The root is found without running git.** `review_comment` walks up to the
  nearest `.git` and starts no process. A path outside the root is refused, and
  the refused path itself is never touched. With `GIT_DIR` or `core.worktree`
  setups the root is the folder that holds `.git`; without a `.git` entry it is
  the working folder.
- **Rules on reading cover `review_comment`.** It quotes a file, so outside Full
  access the guard also holds its path against the rules for reads, and the
  stricter answer wins. With no matching read rule nothing changes.
- **Links inside the root are refused.** The guard sees only the path as asked, so
  `review_comment` takes none that goes through a link below the root. The error
  names the real path, and the rules then judge that one. A link above the root
  is fine, and one leading outside is only called outside.
- **Resolve waits for the comment to be saved.** It is also disabled, with a
  reason, while a new thread's first comment is not yet in the session, so the
  state cannot land before the comment. The same goes for anything the agent just
  did in the thread: pi stores a batch's results at its end, and a Reopen stored
  before an older resolve would lose to it.
- **A person's reply reopens a resolved thread.** An agent's reply does not.
- **Half-written comments are kept.** A field with text becomes a draft when the
  person sends, opens another field, closes the pane or switches session.
- **An emptied draft counts as removed** whenever the field is left empty: send,
  another field, close, session switch, or a source without its line. Escape
  still restores its text.
- **A reply needs its thread.** After a move in the session tree, or with an old
  prompt recalled, a reply's thread may not be in this session. Nothing is sent
  then: the draft and the text stay, and a notice says to remove the reply. While
  the session's entries are still unread, the reply is sent. A thread opened by a
  comment in the same message counts, and that comment goes before the reply.
- **Old-side lines are labelled "old version"**, not "removed", because an
  unchanged line can be commented on from its old side.
- **Which drafts come back.** A message pi refuses, or one dropped from the
  queue, returns its comments as drafts. A prompt pi took and never answered (it
  died, or was force-stopped) does not; it stays in ↑ history and becomes drafts
  when sent again. A comment whose id already belongs to a thread then gets a
  new one.
- **Previews.** Titles, the sidebar, the queue bar, the session tree and the
  rewind list show the typed text, or else the first comment, never the intro.
- **The first read is shared.** A session's entries are read once from the start,
  for the threads and for the quota poll; from there each has its own cursor and
  timing. If pi does not answer, the quota poll goes on alone after a minute.
- **A read without an answer is given up.** After the same minute, the next reason
  to read, or an answer to the quota poll, sends a fresh one from the same place.
  A late reply to the old one is ignored.
- **The New Task page keeps its drafts** when its folder changes, as it keeps
  quotes. Each row shows its path.

## Left to the builder

Exact spacing and icons, the extension's file split, and the fixture format.

## Suggested order

1. Format, fold and placement in Rust, and the extension with shared fixtures.
2. Commenting, drafts and sending.
3. Threads in the pane, Resolve and Reopen, agent comments and transcript rows.
4. SSH bundle, keyboard, accessibility, translations, docs.

Docs ship with it: an INTENT decision and status, README features, and a
CHANGELOG entry.
