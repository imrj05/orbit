# Review a Mac app with Orbit

Orbit includes computer use for **local macOS sessions**, but leaves it off by default. It doesn't grant the agent a mouse or keyboard. You select a window for each operation. Nothing happens just because you open the composer menu.

The helper ships inside the Mac app at `Contents/Helpers/Orbit Computer Use.app` and updates with Orbit. Orbit ignores any previous standalone copy and does not remove it. Nothing is compiled at runtime. If you [build Orbit from source](../CONTRIBUTING.md#development-setup), macOS debug builds (including `bacon run` and `cargo check -p orbit-pi`) build the helper when Swift 6 and the macOS 15 SDK or newer are installed. Without them the build warns and skips the helper, and Settings reports it missing. Neither is required to run the packaged app.

## Enable computer use

1. In **Settings → Permissions → Computer use**, turn on **Enable computer use**. It starts off even if you used an older helper. The helper asks macOS for missing permissions needed by unblocked operations: **Screen Recording** for window access, and **Accessibility** for inspecting or pressing buttons. Enable them for **Orbit Computer Use**, not Orbit. The helper runs as its own app, so Orbit, pi and the agent's shell commands never receive these grants; don't grant them to Orbit or your terminal. Builds from source sign the helper ad hoc. macOS keeps the grants while the helper is unchanged, so rebuilding Orbit doesn't ask again; changing the helper's own code does. To keep grants across helper changes too, set `ORBIT_DEV_SIGN_ID` to your Apple Development signing identity before building. Orbit reads back the actual grants; switching on doesn't grant them automatically. If macOS doesn't prompt again, open **System Settings → Privacy & Security**, change the grant there, follow any relaunch instruction and choose **Check again** in Orbit.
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

Separate from the four operations above, **Settings → Permissions → Computer use → App control** lets the agent work in an app for the rest of a chat. It is off by default, also after an upgrade; turn it on there.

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
- `app_batch` runs up to 20 steps in order. It stops at the first failure, at a revoked grant or when you press Stop, never replays a finished step, and reports what ran.
- If the helper stops answering three times in a row it is restarted; your grants are kept.
- Element ids from `app_ax_find` belong to that find. The next `app_ax_find`, an id used on a different window, or a helper restart makes them refused (`window_gone`), never applied to a different element. A content change in the window alone does not invalidate them, and an element that has left the window is refused when it is used.

Screenshots go to the model and appear in the chat. The Computer dock's live preview (see below) is shown in Orbit only and never sent to the model. In Plan and Ask the agent can use only Orbit's own observation tools, matched by exact tool name and by where the tool was registered, so a look-alike tool from another extension doesn't count.

A grant ends when the app quits or relaunches, when the agent releases it, when pi exits or restarts, when the chat closes or is replaced, or when Orbit quits. A background chat keeps its grants and keeps working; if it asks for a new app, Orbit shows a toast and the request waits until you open that chat. A second request while a card is open is denied, and the agent can retry. A new, forked, cloned or resumed session starts with no grants: pi ends the old session's relay connection when it switches sessions, and Orbit revokes everything that connection held.

Orbit, not pi or the model, holds the grants. Each chat has its own local socket that accepts only that chat's pi process, and the helper re-checks the policy, the app's identity and that the Mac is unlocked on every command. macOS permissions stay with the helper. Not built: full-screen control, the clipboard, and `app_bring_to_current_space` (macOS has no public API to move another app's window to the current Space, and a tool that only activated the app would be a fake).

## Watching the agent

The first time you approve an app in a chat, the **Computer** dock opens by itself in the right-hand dock slot (it shares the slot with Review, the Explorer, session details and the Subagents dock; opening one closes the others). After that only you open or hide it, from the monitor button in the top bar.

- **The picture.** The dock shows the window the agent is working in, live, at about 5 frames per second. By default it follows the agent: when the agent acts in another window or app, the picture switches. The window switcher above the picture lists the granted windows the agent has taken a screenshot of (it is hidden while there are none); pick one to pin the picture to it, or choose **Follow the agent** to go back. A window that closed leaves the switcher until the agent acts in it again, and a picture pinned to it goes back to following the agent.
- **What it is doing.** The footer under the picture shows the step count ("Step 3") and the last action in plain words ("Clicked in TextEdit", "Typed “hello” in TextEdit"); the header names the window shown. Typed text is shortened to 40 characters. These lines are local UI text only; nothing is logged or sent. A ring fades over the spot of the last click, scroll or drag, only when the picture shows the window that action was in (600 ms; with reduce motion on it shows for 600 ms and disappears without fading). Opening an app that was already running is not counted as a step.
- **Stop.** **Stop** ends every app grant of this chat at once, without asking. A batch in progress stops before its next step and the agent's remaining calls are refused as not granted. The dock then says "Stopped".
- **Streams only while you look.** The helper captures the window only while this chat is on screen, the dock is visible and Orbit's window can be seen. Hiding the dock, switching to another chat, closing, minimizing or hiding Orbit's window, or covering it completely with other windows stops the stream; it starts again when the window shows. The preview frames go to Orbit's dock only: they never reach pi, the model or the session history. (Screenshots the agent asks for are separate and still appear in the chat.)
- **When the picture ends.** If the window closes or the app quits, or the picture cannot start (the window was closed, minimized or is on another Space), the dock says "The window closed"; it also says why when app control is turned off ("App control was turned off") or the screen is locked ("The screen is locked"). The next action in a window streams again.
- **In the chat and sidebar.** App actions in the transcript read as one sentence with a monitor icon (for example "Clicked in TextEdit") once they have succeeded; a call still running or one that failed shows its plain details. A chat with a grant shows "Controlling TextEdit" under its sidebar row; a chat in the background whose request is waiting for you shows "Waiting for your approval" there instead. The row's menu has **Stop controlling apps**.

Not built: full-screen control and its badge, an Escape-twice stop, the clipboard, a Settings list of active grants, and the app icon in the dock header.

## Manage computer-use permissions

Open **+ → Manage computer-use permissions…** or **Settings → Permissions → Computer use**. Turn the switch off to block new operations without losing your per-tool choices. This does not revoke macOS grants; you can revoke those separately in System Settings. **Request permissions** retries needed grants when the feature is enabled. Opening this page never requests a grant.

Each operation row tells you what the operation does and what it shares. **Needs approval** lets it ask; **Blocked** prevents the operation. Neither choice is an “always allow” grant. This policy is local to this Mac, applies across local sessions, and still applies under Full access.

The extension checks the policy before prompting, before launching the helper and before returning the result. The helper also checks before taking an action and during a recording. A new block cannot undo a button press or retract an image the provider already received. If the permissions file can't be read or is invalid, tools refuse to run instead of guessing.

## Limits

- This is an Orbit pi tool, not Claude’s MCP server. Per-session app grants cover the app tools above; there are no clipboard tools or full-desktop control yet. See the [connector parity plan](plans/computer-use-parity.md) for the remaining work.
- Only visible, eligible application windows are offered. System permission dialogs and the companion are not targets. A bundled Orbit window can be captured for visual review but its approval buttons cannot be driven, and the helper itself is never a target. Other apps are not excluded just for having “Orbit” in their name. A press uses the selected Accessibility object, **not** a screen coordinate or the frontmost app. Apps without recognizable, unambiguous native buttons may support visual review only.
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

### The Computer dock (milestone 3)

Automated tests do not prove these either. Run them in the same setup as above, with TextEdit.

11. Ask the agent to take a screenshot of TextEdit. On approval the Computer dock opens by itself and shows the window live. Close the dock and ask for another app: it does not reopen on its own.
12. Open the dock, grant TextEdit, and ask the agent to type a long paragraph. Switch to another app and keep typing there: the dock keeps showing TextEdit, not your window.
13. Open Activity Monitor and watch "Orbit Computer Use". Hide the dock (top-bar monitor button): the helper's CPU drops to idle. Show it again: the picture resumes.
14. With the dock showing TextEdit, close the TextEdit window (or quit it): the dock says "The window closed", not a frozen last frame, and no error banner appears.
15. Start a long `app_batch` and press **Stop** mid-batch: later steps do not run, the dock says "Stopped", the stream ends and the sidebar mark disappears.
16. Grant two apps and use the window switcher to pin one; the picture stays on it while the agent works in the other. Choose **Follow the agent**: the picture follows again.
17. Open another chat, then come back: the first chat's stream stops while it is parked and resumes on return. A dock you hid stays hidden.
18. While a chat is controlling an app, the sidebar row shows "Controlling TextEdit"; during an open approval card it shows "Waiting for your approval". The row menu's **Stop controlling apps** ends the grants.
19. Click and drag actions draw a ring that fades. Turn on Settings reduce motion: the ring shows for about 600 ms and disappears without fading.
20. Repeat 11 to 19 in light and dark themes.
