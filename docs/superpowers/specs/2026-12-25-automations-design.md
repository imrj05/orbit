# Automations, stage 1: scheduled reports

Status: approved 2026-12-25. Scope: report only.

## Why

Some questions are worth asking an agent every day: what changed, what broke a
convention, which dependencies are out of date. Today someone has to remember to
open a chat and ask. An automation is a saved prompt that Orbit asks on a
schedule, leaving the answer where finished work already appears.

## Goals

- Save a prompt with a project, a model and a schedule. Orbit runs it without help.
- A run cannot change files, whatever the access mode is, and never waits for an
  answer nobody is there to give.
- Every run is a real pi chat the person can open, read and continue.
- Runs that find nothing stay quiet.

**Not goals:** changing files, GitHub or other event triggers, chained
automations, SSH projects, running while Orbit is closed, cron expressions.
Changes and GitHub triggers are later stages with their own designs.

**It would be a failure if** a run changed something, or if reports became noise
that people learned to ignore.

## Approaches

1. **A scheduler inside Orbit (picked).** It reuses background chats, approvals
   and notifications on all three platforms. It works only while Orbit is open,
   which includes sitting in the tray.
2. The operating system's scheduler (launchd, systemd, Task Scheduler). Works
   with Orbit closed, but needs three implementations and a second, windowless
   way to run pi.
3. A cloud service. Works with the computer off, but needs servers and accounts,
   and the project would have to leave the machine.

## What the person sees

**Automations** is a row in the sidebar under Search, and a command in the
palette. It opens a page with the list on one side and the selected automation on
the other, as Skills does.

```text
Automations                                          [New automation]

 Morning summary      Weekdays 09:00   |  Morning summary   [Run now] [...]
 Next: Mon 09:00                       |  Project   orbit
                                       |  Model     Default
 Outdated packages    Mondays 10:00    |  Schedule  Weekdays at 09:00
 Paused: failed 3 times                |  Prompt    Summarise yesterday's...
                                       |
                                       |  Runs
                                       |   Today 09:00   Report ready
                                       |   Thu 09:00     Nothing to report
                                       |   Wed 11:42     Failed: signed out
                                       |                 (due 09:00)
```

- **Fields:** name, prompt, project (local only), model and thinking level
  (Orbit's default unless changed), schedule.
- **Schedules:** hourly at a chosen minute; daily, weekdays, or one day a week,
  at a chosen time.
- **Actions:** Run now, Pause or Resume, Edit, Delete. Deleting keeps the chats.
- The form says what a run can read, and that it runs only while Orbit is open.
- With no automations, the page explains them in a sentence and offers New
  automation. No samples are created.

## Rules

### When it runs

- Times are local. A time skipped by a clock change runs at the next valid
  minute; a repeated one runs once.
- **Missed runs:** when Orbit opens or the computer wakes, an automation that
  missed any times runs once, for the latest. The run shows when it was due.
  Times that passed while it was paused, or before it was created or its
  schedule was changed, are not missed.
- **One run at a time** across all automations; others queue. An automation is
  never queued twice: a time that arrives while it is queued or running is skipped.
- **Run now** joins the same queue, works while paused, and does not move the
  schedule.
- A run may start while another chat works in the folder, since it only reads.
  It sees the folder as it is, uncommitted changes included, and does not fetch.
- **Two Orbits:** each due time is claimed under a file lock before it starts, as
  auto-fix claims its fixes, so only one of them runs it.
- Orbit does not keep the computer awake for a run.

### What it may do

Ask mode already has the right limits: reading and searching files, and an
allowlist of read-only commands such as `git log`, `git diff` and `npm outdated`.
Three things make it unsafe or unusable unattended today:

- An unreadable mode falls back to **Build**, which can write.
- In Supervised, the guard asks before every command, even a read-only one.
- Full access skips the person's deny rules.

So a scheduled run starts pi with a **report-only lock**, an environment variable
set by Orbit for that process:

- The workflow extension uses Ask and ignores the saved mode, the session's own
  record and later changes. There is no fallback to Build.
- The guard ignores the access mode. Commands go through without a question,
  because the workflow extension has the final say on them. Deny rules always
  apply. Anything else that would ask is refused at once, with a reason the
  agent can read. That covers Ask rules and leaving the sandbox.
- The question tool and app control are not available.
- A question from any other extension is dismissed.
- Subagents inherit the lock, including an agent whose own settings pin it to
  Build.
- Orbit clears the variable for every other chat, so one inherited from Orbit's
  own environment has no effect.
- **If the guard or the workflow extension is missing, the run does not start.**
  Both confirm the lock before Orbit sends the prompt, so one that pi failed to
  load also stops the run.
- A project the person has not trusted runs without its own extensions and
  settings, as with auto-fix. Nothing asks about trust from the background.

This is Orbit's check on tool calls, not an operating system sandbox. When the
sandbox is on, it applies as well.

**What reports cannot cover yet:** GitHub (`gh`), the web and MCP servers, which
Ask mode blocks because Orbit cannot prove a call only reads. Pipes are blocked
too. The form says so.

### The run

- Orbit starts a new chat in the project and names it after the automation and
  the date. The saved prompt follows a short note: this is a scheduled run, it is
  read-only, nobody can answer, and what to reply if there is nothing to report.
- **Nothing to report** is one fixed reply, matched exactly and never translated.
  Anything else counts as a report.
- A run is stopped after 30 minutes and counts as failed.
- If the chosen model is gone, the run fails. It never uses another one.
- When a run ends, Orbit stops its pi process, and the lock goes with it. If the
  chat is open on screen, this happens too, and the next message starts pi
  normally. The chat is saved as Ask, so the person can continue it and choose
  Build themselves.
- During a run the mode control shows Ask and cannot be changed. Stop works as
  in any chat.

### Results

| Outcome | Attention section | Notification | Chat |
| --- | --- | --- | --- |
| Report ready | Yes, until read | Yes | Kept |
| Nothing to report | No | No | Archived |
| Failed | Yes, until read | Yes | Kept, if it started |
| Stopped by the person | No | No | Kept |
| Interrupted (Orbit quit) | No | No | Kept, if it started |

- Notifications use the existing banner, sound and toast settings.
- **Three failures in a row pause the automation**, with a notification saying
  why. A report or "nothing to report" resets the count; the last two rows of the
  table leave it alone. Resume resets it.
- An interrupted run is not repeated. The next one comes at its usual time.
- **Keeping the sidebar short:** when a run finishes, earlier chats from the same
  automation are archived if they were read, are not pinned and were not
  continued by the person.
- The page lists the last 50 runs of each automation. If a chat was deleted, its
  row says so.

## Constraints

- GPUI only, following the orbit-design skill. Strings go in every locale.
- The schedule rules are pure code with no UI, clock or network, like
  `auto_fix.rs`. The existing heartbeat asks them what is due.
- Files are read and written off the UI thread, in `~/.orbit-pi`. An unreadable
  file runs nothing, and is reported and left in place, not overwritten.
- No new dependencies: `chrono` is already used. Nothing is sent anywhere except
  to the model provider the person chose.
- Auto-fix only prompts existing chats. Starting a **new** chat in the background
  is new work: pi writes the chat's file with the first reply, so a run needs an
  identity before it has a file.
- The six-process limit on background chats still applies. Running ones are
  never closed to make room.

## How we will know it works

- **Schedule tests:** each schedule type, both clock changes, sleep across
  several due times, pause and resume, an edited schedule, a full queue.
- **Store tests:** two processes claiming one due time; an unreadable file.
- **Extension tests with the lock on:** writes, unlisted commands, MCP tools and
  questions are refused in all three access modes. The saved mode cannot lift
  the lock. A deny rule holds in Full access. A subagent pinned to Build is
  locked too.
- **App tests with a scripted pi:** report, nothing to report, failure, timeout,
  the third failure, a missing extension.
- **By hand:** a real run with Orbit in the tray, and one missed during sleep.

## Order of work

1. The lock, in both extensions, with tests. Nothing else is safe without it.
2. Schedule rules and the store.
3. Background runs and their outcomes, started with Run now.
4. The page, sidebar row and palette command.
5. The scheduler, catch-up, notifications and archiving.
6. Translations, `INTENT.md` (a new decision), `README.md`, `CHANGELOG.md`.

## Left to the builder

File names and formats, the exact wording of the run's note, how a run left by a
crashed Orbit is recognised, and layout details within the design system.
