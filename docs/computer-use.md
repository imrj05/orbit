# Review a Mac app with Orbit

Orbit includes computer use for **local macOS sessions**, but leaves it off by default. It doesn't grant the agent a mouse or keyboard. You select a window for each operation. Nothing happens just because you open the composer menu.

The helper ships inside the Mac app at `Contents/Helpers/Orbit Computer Use.app` and updates with Orbit. Orbit ignores any previous standalone copy and does not remove it. Nothing is compiled at runtime. If you [build Orbit from source](../CONTRIBUTING.md#development-setup), macOS debug builds (including `bacon run` and `cargo check -p orbit-pi`) build the helper when Swift 6 and the macOS 15 SDK or newer are installed. Without them the build warns and skips the helper, and Settings reports it missing. Neither is required to run the packaged app.

## Enable computer use

1. In **Settings → Permissions → Computer use**, turn on **Enable computer use**. It starts off even if you used an older helper. The helper asks macOS for missing permissions needed by unblocked operations: **Screen Recording** for window access, and **Accessibility** for inspecting or pressing buttons. Enable them for **Orbit Computer Use**, not Orbit. The helper runs as its own app, so Orbit, pi and the agent's shell commands never receive these grants; don't grant them to Orbit or your terminal. Builds from source sign the helper ad hoc. macOS keeps the grants while the helper is unchanged, so rebuilding Orbit doesn't ask again; changing the helper's own code does. To keep grants across helper changes too, set `ORBIT_DEV_SIGN_ID` to your Apple Development signing identity before building. Development builds (`bacon run`, `scripts/run-bundled.sh`) name the helper **Orbit Computer Use Alpha** with its own bundle id (`dev.orbit.pi.alpha.computer-use`), so its grants are kept apart from the released helper's: grant each one separately, and changing one never resets the other. Orbit reads back the actual grants; switching on doesn't grant them automatically. If macOS doesn't prompt again, open **System Settings → Privacy & Security**, change the grant there, follow any relaunch instruction and choose **Check again** in Orbit.
2. In a local chat, use Build mode, then **+ → Start a computer-use task…**. This prepares a draft, not an action. Add the flow you want reviewed and send it. You can also enter `/skill:orbit-computer-use Review the layout of my TextEdit window`. A vision-capable model is needed to interpret snapshots.
3. Approve the operation in Orbit, then choose the target in the companion. The access mode's approval bar doesn't ask first: the tool's own confirmation replaces it, in every access mode. A Settings → Permissions rule for *Other* tools still applies, so an Ask or Deny rule there adds a prompt or blocks the tool. A macOS grant does not approve sharing an image or pressing a button. No microphone, Input Monitoring or Full Disk Access is needed.

| Operation | What you approve | What enters chat / model context |
| --- | --- | --- |
| Snapshot (macOS 14+) | Preview the actual JPEG, then share it. | One image, at most 1280 px on its longest edge and 256 KiB. |
| Buttons (macOS 13+) | Review the list of enabled, labeled Accessibility buttons before sharing. | Button labels only. No editable field values. |
| Press (macOS 13+) | Pick a button, then confirm its exact label and window. | A completion message. Inspect the result separately. |
| Record (macOS 15+) | Choose a new MP4 destination and start one silent window recording. Click **Stop Recording**, or let it end at 30 seconds. | The file path, not the video. Choose a non-synced folder to keep your copy on this Mac. |

For a first check, use a blank TextEdit document with no private data. Ask for a snapshot, cancel at the preview, and verify that no image arrives. Repeat and approve; the reply should describe only that window. For motion, ask for a recording, stop it, then play the saved file yourself. Orbit does not analyze the movie; share a separate snapshot if you want visual feedback on a particular state.

## Let the agent use an app (App control)

Separate from the four operations above, **Settings → Permissions → Computer use → App control** lets the agent work in an app for the rest of a chat. It is off by default, also after an upgrade. Turn it on there, or from the chat: when the agent asks for an app while App control (or computer use altogether) is off, a card offers **Turn on** or **Keep off**. **Turn on** changes the setting and asks macOS for the permissions it needs, and the agent's request goes on to the app's own card below, so turning it on grants no app by itself. **Keep off** holds for the rest of the chat: the agent is told not to ask again. A new task asks afresh.

1. Ask the agent to do something in an app (for example, "take a screenshot of TextEdit and click into the document"). It calls `request_access`, and Orbit shows an approval card for that chat and app: **Allow for this session** or **Deny**. The card is keyboard operable: the arrow keys and Tab move between the two, Return answers and Escape denies. The cursor starts on Deny, and Return is ignored for a moment after the card appears, so a keystroke meant for the composer can't grant anything; while you have an unsent draft in the composer, the card waits without taking the keyboard. An app that is installed but not running gets a card too (see below). Apps that can't be found, or that Orbit never controls, are reported to the agent as not available rather than denied, and no card is shown for them.
2. Once allowed, the agent works in that app in the background. `list_granted_applications` and `app_release` show and end grants.
3. What you get depends on the app. Browsers are view-only. Terminals and IDEs are click-only. System Settings, authentication prompts, Keychain, Passwords, Orbit and the helper are never offered. Everything else is full.

| Level | The agent can |
| --- | --- |
| View | Observe: `app_screenshot`, `app_zoom`, `app_list_windows`, `app_ax_find`. |
| Click | Observe, plus left single and double click and scroll (`app_click`, `app_scroll`). |
| Full | Everything above, plus `app_type`, `app_key`, right and modifier clicks, `app_drag`, `app_menu` and `app_focus` (which takes focus; the tool says so). |

`list_apps` (running and installed apps, with no grant) and `open_application` work at any level. `open_application` launches an app without activating it; an app that is installed but not running can be granted, and the card says "Not running — the agent may open it". If the app quits and you relaunch it, the old grant is gone and the agent must ask again.

Tools in this release: `list_apps`, `open_application`, `app_list_windows`, `app_screenshot`, `app_zoom`, `app_ax_find`, `app_click` (button, count, modifiers, or an element from `app_ax_find`), `app_type`, `app_key`, `app_scroll`, `app_drag`, `app_menu`, `app_focus` and `app_batch`.

- Coordinates are always pixels of the latest `app_screenshot` of that window. Scroll: positive `dy` is down, positive `dx` is right.
- `app_type`, `app_key` and `app_focus` need an earlier `app_screenshot` of the app. `app_type` text is at most 2000 UTF-16 units; `app_key` takes at most 16 combos (for example `cmd+shift+s return`) and `repeat` 1 to 50, and an unknown key name refuses the whole call before any key is sent.
- Secure fields are refused with `blocked`: the helper checks the target element and up to five of its ancestors, the app's focused element and up to five of its ancestors, and macOS secure event input. Clicks, typing and keys are checked before anything is sent; when keys or characters are posted as events the focused chain is checked again before every one, after a short pause for focus to settle when the previous key could move focus (Tab, Return, the arrows, Command or Control shortcuts), so `user<Tab>secret` stops at the password field. Typing and keys also wait for focus to settle before their first check, so a batch whose step presses Tab and whose next step types stops there too. The full chain is re-read only when the focused element changes, which keeps long text cheap. `app_menu` is refused while a secure field is focused. Typing, keys and menus are also refused when the app's focused element can't be read.
- Typing and keys go only to the window the call names. Text and key events land on the app's keyboard focus, which may sit in another of its windows (a screenshot of one TextEdit document does not move focus off another), so the focused element (or, with none, the focused window) must belong to that window, before the first character and again whenever focus moves. Otherwise the call is refused and the agent is told to click into the window it means first.
- `app_batch` runs up to 20 steps in order. It stops at the first failure, at a revoked grant or when you press Stop, never replays a finished step, and reports what ran.
- If the helper stops answering three times in a row it is restarted; your grants are kept.
- macOS usually applies a new Screen Recording or Input Monitoring grant only to a new process. When a chat's running helper answers that it lacks Screen Recording or cannot post events, Orbit retires it so the next call starts a fresh helper that sees the grant: your grants, the clipboard grant and screenshots are kept (element ids are not). It never does this while full-screen control is on, nor more than once every 10 seconds, so a permission that is really missing does not restart the helper on every call.
- Element ids from `app_ax_find` belong to that find. The next `app_ax_find`, an id used on a different window, or a helper restart makes them refused (`window_gone`), never applied to a different element. A content change in the window alone does not invalidate them, and an element that has left the window is refused when it is used.

Screenshots go to the model and appear in the chat. The live band's preview (see below) is shown in Orbit only and never sent to the model. In Plan and Ask the agent can use only Orbit's own observation tools, matched by exact tool name and by where the tool was registered, so a look-alike tool from another extension doesn't count.

A grant ends when the app quits or relaunches, when the agent releases it, when you revoke it in **Settings → Permissions → Active grants** (see below), when pi exits or restarts, when the chat closes or is replaced, when the helper exits unexpectedly (a crash), or when Orbit quits. Of these, pi exiting or restarting, the chat closing or being replaced, the helper exiting and Orbit quitting also end the chat's full control and clipboard grant. Turning **App control** off in Settings ends every chat's app grants at once and closes any open app card, while full control and the clipboard stay; turning computer use off ends every grant of every chat and closes every card. There is no per-app block list in Settings: these switches are how you block. While **App control** is off, `request_access` is refused without a card.

A revoke never waits for the helper. An action in progress on that app is cut off: a screenshot or other observation answers `not_granted`, and a click, typing, keys, a scroll, a drag, a menu, focus or a launch answers `cancelled` saying it "may or may not have happened", so the agent must ask for the app again with `request_access` if it still needs it, then take an `app_screenshot` to check before retrying. Only a watchdog restart of a helper that stopped answering keeps app grants (it ends full control, whose tap ran in the old helper). A background chat keeps its grants and keeps working; if it asks for a new app, Orbit shows a toast and the request waits until you open that chat. A second request while a card is open is denied, and the agent can retry. A new, forked, cloned or resumed session starts with no grants: pi ends the old session's relay connection when it switches sessions, and Orbit revokes everything that connection held.

Orbit, not pi or the model, holds the grants. Each chat has its own local socket that accepts only that chat's pi process, and the helper re-checks the policy, the app's identity and that the Mac is unlocked on every command. The helper's `serve` mode (no consent dialog, Orbit owns approval) answers only to the Orbit that ships it: its parent must be that Orbit's own executable (the app bundle it is nested in, or `target/<profile>/orbit-pi` for a development build), and a Developer ID helper also needs that parent signed by the same team. Started any other way, by pi's `bash` for example, it exits before reading a command. A chat's socket is bound off the UI thread; the pi extension connects on its first call. macOS permissions stay with the helper. Not built: `app_bring_to_current_space` (macOS has no public API to move another app's window to the current Space, and a tool that only activated the app would be a fake).

## Watching the agent

While a chat controls an app, a **live band** sits on the tray above the composer, in the chat itself. Nothing about computer use takes the right-hand panels or the top bar.

- **The band.** A small live picture of the window the agent is working in, what it controls ("Zed — README.md", "Controlling Zed" or "Full-screen control"), and the step count with the last action ("Step 3 · Clicked in TextEdit"). Its buttons: **Open app** (↗) brings that app forward so you can look at it yourself (it is not an agent action and needs no grant; hidden in full-screen control), **Stop**, and **Enlarge**. A click on the picture enlarges it too.
- **Enlarged.** The same live picture over the whole window, with the window switcher: it lists the granted windows the agent has taken a screenshot of (hidden while there are none); pick one to pin the picture to it, or choose **Follow the agent** to go back. A window that closed leaves the switcher until the agent acts in it again, and a picture pinned to it goes back to following the agent. **Back to the chat** (or Escape) shrinks it to the band; switching chats does too.
- **The picture.** About 5 frames per second. By default it follows the agent: when the agent acts in another window or app, the picture switches. Typed text in the last action is shortened to 40 characters; these lines are local UI text only, and nothing is logged or sent. The agent's pointer glides to each target and stays there, with a soft disc under it while an action runs. When a click, scroll or drag lands, a ring fades over the spot (600 ms). Both show only when the picture shows the window that action was in. With reduce motion on the pointer jumps instead of gliding and the ring disappears without fading. A click on an element the agent found by name points at the middle of that element. Opening an app that was already running is not counted as a step.
- **The activity badge.** While an action runs, a badge beside the title names it ("Clicking", "Typing", "Looking"). A quick action stays named for about a second so you can read it. It never shows what is being typed.
- **The pointer on your desktop.** App control works in the background and never moves your mouse, so Orbit draws the same pointer, with the action's name, over the real window the agent works in. Your clicks go through it, it never takes focus, and it is left out of screenshots and recordings, the agent's included. It shows only where that window is uncovered, also on its way to the next target, and only on this Space, and goes about 2.5 seconds after the last action. Under full-screen control the real pointer moves, so this one is not shown in any chat.
- **Stop.** **Stop** ends every app grant of this chat at once, without asking. A batch in progress stops before its next step and the agent's remaining calls are refused as not granted. The band then says "Stopped" and offers **Close**; it comes back with the next grant.
- **Streams only while you look.** The helper captures the window only while this chat's band (or its enlarged view) is on screen and Orbit's window can be seen. Switching to another chat or to Settings, closing, minimizing or hiding Orbit's window, or covering it completely with other windows stops the stream; it starts again when the band shows. The preview frames stay in Orbit: they never reach pi, the model or the session history. (Screenshots the agent asks for are separate and still appear in the chat.)
- **When the picture ends.** If the window closes or the app quits, or the picture cannot start (the window was closed, minimized or is on another Space), the band says "The window closed"; it also says why when app control is turned off ("App control was turned off") or the screen is locked ("The screen is locked"). The next action in a window streams again.
- **In the chat and sidebar.** App actions in the transcript read as one sentence with a monitor icon (for example "Clicked in TextEdit") once they have succeeded; a call still running or one that failed shows its plain details. A chat with a grant shows "Controlling TextEdit" under its sidebar row (text only, no picture); a chat in the background whose request is waiting for you shows "Waiting for your approval" there instead. The row's menu has **Stop controlling apps**.

Not built: the app icon in the band.

## Full-screen control

Full-screen control lets the agent use your real mouse and keyboard on the whole display. It is the last resort: the `app_*` tools work in the background and need none of this. It is off by default, also after an upgrade. Turn on **Settings → Permissions → Computer use → Full-screen control**; that asks macOS for **Input Monitoring** for Orbit Computer Use, which the Esc Esc stop and the pause below need.

- **Asking.** The agent calls `request_full_control`. Orbit shows a card for that chat: "Allow full-screen control?" with Allow and Deny. The reply lists your displays and their ids. A second request while a card is open is refused.
- **What it sees.** `screenshot` captures the whole current display, except Orbit's own windows (the main window, the badge and any other Orbit window are left out). It goes to the model provider. Every `left_click`, `scroll` and `mouse_move` coordinate is a pixel of the latest screenshot (longest edge at most 1600 px). The tools are `screenshot`, `left_click` (button, count, modifiers), `type`, `key`, `scroll`, `mouse_move`, `computer_batch` (up to 20 of these, `screenshot` only last), `switch_display` and `release_full_control`.
- **Displays.** `switch_display` makes another display current. Its old screenshot no longer counts: the agent must take a new one before acting.
- **The badge.** While a chat holds full control, a small badge shows "Orbit is controlling your screen" with **Stop**, centred at the top of the main display under the menu bar (and the notch). It shows on every Space and over full-screen apps, never takes keyboard focus from the app being controlled, and is left out of the agent's screenshots and of the dock preview. If you close Orbit's main window, the badge stays; a Dock click reopens the window, and **Usage details** in the menu-bar panel brings it back. The helper refuses an agent click on the badge.
- **Stop.** **Stop** on the badge ends full control and keeps the chat's app grants. **Stop** on the chat's live band ends full control and every app grant of the chat. Pressing **Esc twice** (within half a second) anywhere ends full control and keeps app grants.
- **Pause.** If you move the real mouse (8 points within a quarter second), the agent is paused: the badge reads "Paused — you moved the mouse" and shows **Resume**. New full-control actions are answered `paused` and the agent is told to wait. After Resume, movement within 1 second does not pause again, because your hand is still on the mouse; later movement does. Esc Esc is never held back by that grace. Pausing does not affect `app_*` tools.
- **Levels still apply.** Full control never lifts an app's level. A click or scroll needs both the frontmost app and the app under the pointer to allow it, so a click over Safari (view-only) is blocked, and over Terminal (click-only) a plain left click works. Typing and keys go to the app that owns the keyboard focus as well as the frontmost one, and typing is also refused while the pointer is over a protected app; the agent is told to `mouse_move` over its target first.
- **Orbit in front.** Allowing the card brings Orbit to the front. With Orbit frontmost, a move, click or scroll is decided by the app under the pointer alone (a click into it brings that app forward), so the agent can click into its target first. Typing and keys would land in Orbit and are refused; the agent is told to click into the target app's window first, or to ask you to switch to it.
- **`mouse_move`** is refused when the app under the pointer is one Orbit never controls (Orbit, the helper, System Settings, sign-in UI, Keychain, Passwords), when the point is on the bare desktop, the menu bar or the Dock (none of them belongs to an app full control may use), or when the frontmost app is one Orbit never controls other than Orbit itself. The menu bar and the Dock can't be clicked; use key shortcuts.
- **Refused shortcuts.** cmd+space, cmd+alt+esc, cmd+shift+q, ctrl+cmd+q, cmd+shift+3/4/5, cmd+tab and cmd+f5 (VoiceOver; alt+cmd+f5, the Accessibility shortcuts panel, too) are refused, with any extra modifiers.
- **Secure fields.** The checks for secure fields under App control apply here too: a click (single, double or right) is refused when the element under the point or one of its ancestors, or the focused element of the app that owns it, is a password field, or when that element can't be read.
- **One chat per app, while an action runs.** An app another chat is granted while a full-control action waits in the helper's queue or runs is not on that action's list of held apps. The other chat's first action on that app waits for the full-control action to finish (or answers `in_use` after the helper timeout), so the two never act on it at once.
- **Without Input Monitoring.** Full control still works, but Esc Esc and pausing on mouse movement are unavailable. Settings says so. **Stop** on the badge and the dock still works. Grant it in System Settings → Privacy & Security → Input Monitoring for Orbit Computer Use, then use **Request permissions**.
- **It ends** when the agent releases it, you press Stop or Esc Esc, you turn **Full-screen control** or computer use off in Settings (every chat holding it, on screen or in the background, loses it at once), the grant is revoked, the chat closes or is replaced, pi restarts, or the helper exits or is replaced. An action in progress then says it "may or may not have happened"; the agent must take a screenshot before retrying. App grants stay except with the dock's Stop.
- **Plan and Ask.** Asking for full control, every action under it, `switch_display` and `write_clipboard` need Build. `screenshot`, `read_clipboard` and `release_full_control` stay available but still need an active grant.

## The clipboard

`read_clipboard` and `write_clipboard` handle plain text only; a write is at most 100 000 UTF-16 units. They have their own switch, **Settings → Permissions → Computer use → Clipboard**, off by default. The first clipboard call in a chat shows a card ("Allow clipboard access?") that names where the text goes ("Clipboard text goes to" the model provider); Allow covers the rest of that chat. With the switch (or computer use) off no card is shown and the agent is told it is off. Turning **Clipboard** or computer use off in Settings ends every chat's clipboard grant at once; a write cut off that way "may or may not have happened", and the agent is told to read the clipboard to check. The text a read returns goes to the model provider. A write replaces what is on the clipboard.

On macOS 26 and newer, macOS also asks before another app reads the clipboard. Allow **Orbit Computer Use** under **System Settings → Privacy & Security → Paste from Other Apps**; **Request permissions** in Settings starts that prompt while the setting is still the system default, and the page shows the grant. After you choose Ask or Always Deny there, macOS never prompts again, so the page sends you to System Settings instead of offering **Request permissions** for it. A read the agent starts never raises the prompt itself. Clipboard content that password managers mark as concealed, transient or auto-generated is refused.

## Active grants

**Settings → Permissions → Active grants** lists what every chat holds right now: the chat on screen first, then chats in the background by title, then background chats that have no session file yet ("A background chat"). It appears whenever computer use is on, also while a remote chat is on screen, since local background chats can still hold grants. Under each chat's title:

- one row per app, with its level and "Not running" for an app granted before it was launched, and **Revoke**. Revoke ends that app's grant only, exactly as the agent's `app_release` would; the app is then free for another chat;
- **Full-screen control**, with "Paused" while it is paused, and **Stop**. Stop ends full control and keeps app grants, like the badge's Stop;
- **Clipboard**, with **Revoke**;
- "Waiting for your approval" while one of the chat's cards is open;
- **Stop all** beside the title: every grant of that chat ends, as with the sidebar row menu's Stop.

None of these asks first. The list is read from Orbit's memory, never from the helper, and refreshes within a heartbeat while the page is open. A chat that closes drops out of the list; a button on a row whose chat has already closed does nothing. When no chat holds anything, the section says "No chat is controlling apps right now."

## One chat per app, one chat in full control

An app can be granted to only one chat at a time, and only one chat can hold full control. A second chat asking for the same app, or for full control, is refused. The refusal names the other chat by its title, so that title is sent to this chat's model provider. Release or stop it in the other chat first.

This holds under full control too: an app another chat holds counts as one Orbit never controls, whether it is frontmost, under the pointer or holding keyboard focus. Every full-control action is refused while it is in the way, and the agent is told that another chat is controlling that app.

## Known limits

- Secure input blocks Esc Esc: while a password field has focus, macOS withholds keys from the listener, so use the badge's **Stop**.
- Typing needs a readable focused element. Games and custom-drawn apps may not expose one, so typing there is refused.
- Holding Esc counts: the keyboard's auto-repeat is a second press.
- Orbit's own windows are left out of full-control screenshots, so the agent can't see them.

## Manage computer-use permissions

Open **+ → Manage computer-use permissions…** or **Settings → Permissions → Computer use**. Turn the switch off to block new operations without losing your per-tool choices; it also ends every chat's app, full-control and clipboard grants at once and closes any open card. This does not revoke macOS grants; you can revoke those separately in System Settings. **Request permissions** retries needed grants when the feature is enabled; it stays beside **Check again** and is dimmed when nothing it can ask for is missing. Screen Recording and Accessibility count as needed exactly when the helper needs them: any legacy operation allowed (Accessibility only for buttons and press), App control, or Full-screen control. Opening this page never requests a grant.

macOS files sending clicks and keys under Accessibility, but the two can disagree for a while after you change the Accessibility switch. When Accessibility reads granted and sending events does not, the page says "Orbit Computer Use can't send clicks or keys yet". **Request permissions** then asks for it while App control or Full-screen control is on (in a later press than the one that asks for Accessibility, so one press never raises two dialogs); turning Orbit Computer Use off and on again under Privacy & Security → Accessibility also fixes it.

macOS ties each grant to the helper's code signature, which includes the signing team. After you install a build signed by a different team (switching between two Developer IDs, say), System Settings can still show **Orbit Computer Use** switched on while this page reads Not granted: that row belongs to the old signature. Remove it with **−** under Privacy & Security, then press **Request permissions** here.

Each operation row tells you what the operation does and what it shares. **Needs approval** lets it ask; **Blocked** prevents the operation. Neither choice is an “always allow” grant. This policy is local to this Mac, applies across local sessions, and still applies under Full access.

The extension checks the policy before prompting, before launching the helper and before returning the result. The helper also checks before taking an action and during a recording. A new block cannot undo a button press or retract an image the provider already received. If the permissions file can't be read or is invalid, tools refuse to run instead of guessing.

## Limits

- This is an Orbit pi tool, not Claude’s MCP server. Per-session app grants cover the app tools above; full-screen control and the clipboard are described below. See the [connector parity plan](plans/computer-use-parity.md) for the remaining work.
- Only visible, eligible application windows are offered. System permission dialogs and the companion are not targets. A bundled Orbit window can be captured for visual review but its approval buttons cannot be driven, and the helper itself is never a target. Other apps are not excluded just for having “Orbit” in their name. A press uses the selected Accessibility object, **not** a screen coordinate or the frontmost app. Apps without recognizable, unambiguous native buttons may support visual review only.
- Full-screen control and the clipboard have their own limits, listed under Known limits below.
- Window or button identity changes can cancel a request. Re-select the target rather than falling back to a different window. The four on-demand operations (Snapshot, Buttons, Press, Record) don't type, launch apps, approve system prompts, capture the full desktop, or run continuously; App control's tools are listed above.
- Some apps (Electron apps among them) accept typed text through Accessibility and report success without inserting it. Check the result with a screenshot.
- The tool protects **its own operations**, not the whole machine. Orbit's ordinary coding tools and third-party extensions are not sandboxed by this skill. Only load trusted extensions. Snapshots and labels you share become part of pi session history and are subject to the configured provider's policy.
- If the menu row is missing, check that you're in a local macOS session. No helper or skill is forwarded to a remote SSH session or a delegated child. If Settings reports a missing helper or can't check its permissions, update or reinstall Orbit.

## Maintainer notes: manual smoke checklist (milestone 2)

Automated tests do not prove these macOS interactions. Run them in a local Build-mode chat on a Mac with the helper's Screen Recording and Accessibility grants.

1. Start at **Settings → Permissions → Computer use**: turn on **Enable computer use** and **App control** (the policy file's `autonomous` list must contain `"app"`). Without it nothing below runs.
2. TextEdit, quit first. Ask the agent to open it: the card should say "Not running — the agent may open it". Allow; TextEdit launches without taking focus.
3. Ask it to type a sentence, press `cmd+b`, then use the menu Format → Font → Bold, then drag across the text to select it. Check each result with a screenshot.
4. Safari: grant it. It stays view-only: screenshot and `app_ax_find` work, click and type are refused.
5. Terminal: grant it. It is click-only: `app_click` works, `app_type` is refused.
6. In a test app with a password field, ask the agent to click into it and type: typing is refused and nothing arrives. Then, with focus in the user-name field of a login form, have it type `user<TAB>secret` and press `app_key` `tab a b c`: both are blocked after the Tab, and nothing reaches the password field. Repeat it as one `app_batch` of `app_key tab` then `app_type secret`: the second step is blocked and no character arrives. With the password field focused, `app_menu` Edit → Paste is refused.
7. Take a screenshot of a window with known content, then `app_zoom` a region of it: the zoomed image shows the same area as that region of the screenshot, at higher detail.
8. Start a long `app_batch` and press Stop mid-way: later steps do not run and the reply lists what did.
9. Quit and relaunch a granted app: the agent must request access again.
10. Under Plan or Ask, only Orbit's own observation tools work.

### The live band (milestone 3)

Automated tests do not prove these either. Run them in the same setup as above, with TextEdit.

11. Ask the agent to take a screenshot of TextEdit. On approval the live band appears above the composer and shows the window live. No right-hand panel opens and the top bar gains no button.
12. Grant TextEdit and ask the agent to type a long paragraph. Switch to another app and keep typing there: the band keeps showing TextEdit, not your window. Press **Open app**: TextEdit comes forward.
13. Open Activity Monitor and watch "Orbit Computer Use". Open Settings: the helper's CPU drops to idle. Close it: the picture resumes.
14. With the band showing TextEdit, close the TextEdit window (or quit it): the band says "The window closed", not a frozen last frame, and no error banner appears.
15. Start a long `app_batch` and press **Stop** mid-batch: later steps do not run, the band says "Stopped", the stream ends and the sidebar mark disappears. **Close** removes the band.
16. Grant two apps, press **Enlarge**, and use the window switcher to pin one; the picture stays on it while the agent works in the other. Choose **Follow the agent**: the picture follows again. Escape goes back to the band.
17. Open another chat, then come back: the first chat's stream stops while it is parked and resumes on return. An enlarged view comes back as the band.
18. While a chat is controlling an app, the sidebar row shows "Controlling TextEdit"; during an open approval card it shows "Waiting for your approval". The row menu's **Stop controlling apps** ends the grants.
19. The pointer glides to each click and drag, and a ring fades where it lands. Turn on Settings reduce motion: the pointer jumps, and the ring shows for about 600 ms and disappears without fading.
20. Repeat 11 to 19 in light and dark themes.

### Full-screen control, the clipboard and one chat per app (milestone 4)

Automated tests do not prove these either. Use a Mac with Input Monitoring, Screen Recording and Accessibility granted to Orbit Computer Use, a Build-mode chat, and a blank TextEdit document.

21. Turn on **Full-screen control** in Settings: macOS asks for Input Monitoring. Ask the agent to take over the screen and allow the card. The badge appears.
22. Ask it to click into TextEdit and type: it works. Move the pointer over Safari and have it click: blocked. Over Terminal a click works and typing is blocked.
23. Move the mouse: the badge says paused and the agent's next action is answered `paused`. Press **Resume** and the agent continues.
24. Press Esc twice: full control ends and the badge closes. Repeat with **Stop** on the badge, then with **Stop** in the dock (which also ends app grants).
25. Start a second chat and ask for TextEdit while the first holds it, then for full control: both are refused and name the first chat.
26. Ask the agent to write a sentence to the clipboard: the clipboard card appears once; then it reads it back. On macOS 26, set Paste from Other Apps for Orbit Computer Use to Ask or Deny: the read reports it, and **Request permissions** does not prompt over that choice; change it to Allow in System Settings → Privacy & Security → Paste from Other Apps, then the read works.
27. Deny Input Monitoring in System Settings: Settings notes that Esc Esc and pausing are unavailable, and **Stop** on the badge and the dock still works.
28. Right after allowing the card (Orbit in front), ask for a click into TextEdit: it works and TextEdit comes forward; asking it to type before that click is refused with "click into the target app's window first".
29. While a chat holds full control (on screen, then parked), turn **Full-screen control** off in Settings: the badge closes and the agent's next action is refused. Turn **Clipboard** off: the next clipboard call is refused without a card.
30. With TextEdit granted to a second chat, have the first chat (in full control) click or type into TextEdit: refused, naming that another chat controls it.

Badge checks:

31. The badge appears centred under the menu bar (and the notch), and the frontmost app keeps keyboard focus.
32. **Stop** and **Resume** work on the first click while another app is frontmost, without activating Orbit.
33. It shows on every Space and over full-screen apps.
34. It is absent from agent screenshots and from the dock preview.
35. Its width fits its text, including the paused text, and it stays centred.
36. The helper refuses an agent click on the badge.
37. Press Resume, then move the mouse within about 1 second: it does not pause again. Later movement does. Esc Esc right after Resume stops control.
38. Close the main window during full control: the badge stays, a Dock click reopens the main window, and **Usage details** in the menu-bar panel reveals it.
39. The Desktop background setting changes only the main window, not the badge.
40. The badge closes on release, Stop (badge or dock), Esc Esc and session end.
41. Click **Resume**, then have the agent type: it succeeds.

### Active grants and Settings-off (milestone 5)

Automated tests cover the host and the list; these check the real page. Use two local Build-mode chats with App control, Full-screen control and Clipboard on.

42. Grant TextEdit to one chat, park it, and grant Calculator to a second chat on screen. **Settings → Permissions → Active grants** lists both: the on-screen chat first, then the background one, each under its title with the app and its level.
43. **Revoke** TextEdit in the background chat: only that row goes, the other chat keeps Calculator, the sidebar mark clears, and the agent's next TextEdit action is refused as not granted. Now ask for TextEdit from the second chat: its card appears and the grant works. Revoke an app while the agent is typing a long text into it: the reply says it "may or may not have happened".
44. **Stop all** on a chat holding apps, full control and the clipboard: every row of that chat goes, the badge closes, and the dock says Stopped.
45. With a chat in full control and holding the clipboard, press **Stop** on its Full-screen control row: the badge closes and its app rows stay. Press **Revoke** on its Clipboard row: the next clipboard call asks again.
46. With app grants live in a chat on screen and one in the background, and an app card open, turn **App control** off: every app row goes, the open card closes, the dock and sidebar marks clear, and full control and the clipboard stay. Ask for an app again: the card offers to turn App control on; **Keep off** refuses it, and a second request in that chat is refused without a card.
47. Turn computer use off with app grants, full control, the clipboard and an open card live: everything ends in every chat, the badge and the card close, and the page no longer shows Active grants.
48. Close a chat that holds grants while the page is open: its rows vanish within a moment.
49. Put a remote chat on screen while a local background chat holds a grant: the list still shows the local chat.
50. Give a chat a long title: it ends in "…" without pushing Stop all off the row. Check the titles, rows and buttons in light and dark themes.
51. Turn Orbit Computer Use's Accessibility switch off and on in System Settings, then press **Check again**: if the "can't send clicks or keys yet" note appears, **Request permissions** clears it, and the note never shows while Accessibility itself is off.

### The pointer and turning App control on from the chat

52. With App control off, ask for TextEdit. The card says App control is off: **Turn on** changes the switch in Settings, and TextEdit's own card follows. Double-clicking **Turn on** does not allow the app.
53. While the agent clicks and types in TextEdit, the pointer moves over the real window with "Clicking" and "Typing" beside it. Click and drag through it with your own mouse. Move the window: it follows. Cover the spot with another window, minimize TextEdit or switch Space: it goes.
54. Let one chat take full-screen control while another works in TextEdit: the desktop pointer goes, and comes back when full control ends.
