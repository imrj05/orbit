# Session details: readable text, pull request and access

Status: approved 2026-12-24.

**Why.** The panel is set at 12px beside 14px messages, and it leaves out the
two facts that say where a session stands: its branch's pull request and the
access mode in force.

## Design

- **Text:** one size throughout, `Reading` (14px), matching the messages. This
  replaced a first cut with 13px rows and 12px labels, which still read as
  mismatched. It follows the UI font size.
- **Width:** draggable from 280 to 720px and remembered; the default follows the
  UI font. Values wrap below their label when the two do not fit.
- **Order:** session, environment (with access and instructions), changes
  (with the pull request), MCP servers, model, context, activity, usage, identifiers.
- **Access:** the mode in force. A remote session is always Supervised.
  Changing it stays in the composer.
- **Pull request:** two lines at the top of Changes: the title, then number,
  size and checks done out of all. Review and merge readiness are in the
  tooltip; conflicts or requested changes add a third line. A click opens it on
  the Git page; **…** has GitHub, copy link and refresh. (First built as a
  section with a row per status; made compact on request.)
  A pushed non-base branch without one offers **Create PR**.
- **Instructions and MCP servers** (added from a reference sidebar): the context
  files pi loads, and the enabled servers with their state, folded past four.
  Its remote control, phone approval, memory and outputs rows were left out:
  Orbit has nothing real to show there.
- **Honest gaps:** loading, `gh` missing, signed out and failed each say so, the
  last three with **Retry**. Remote sessions, a detached HEAD and folders
  without a GitHub remote have no section.
- **Refresh:** on open, on a branch change and after a turn or git change, at
  most once a minute, off the UI thread. A request inside that minute is
  deferred, not lost. With background GitHub checks turned off in Settings, only
  opening the panel and Retry ask GitHub.

## Approaches

1. **Share the Git page's lookup (chosen).** One value, so the two surfaces
   cannot disagree; the page must be able to refresh while closed.
2. A second lookup owned by the app: simpler wiring, but two answers to the
   same question and twice the requests.

## Plan

1. `git_panel/branch_pull.rs`: `BranchPullView`, the throttle and
   `GitPanel::refresh_branch_pull`; stale replies are dropped by generation.
2. `app/session_pull_ui.rs`: the section, the access row and the refresh hook.
3. `app/session.rs`: sizes, order. Tests, strings in ten languages, docs.
