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

## Manage computer-use permissions

Open **+ → Manage computer-use permissions…** or **Settings → Permissions → Computer use**. Turn the switch off to block new operations without losing your per-tool choices. This does not revoke macOS grants; you can revoke those separately in System Settings. **Request permissions** retries needed grants when the feature is enabled. Opening this page never requests a grant.

Each operation row tells you what the operation does and what it shares. **Needs approval** lets it ask; **Blocked** prevents the operation. Neither choice is an “always allow” grant. This policy is local to this Mac, applies across local sessions, and still applies under Full access.

The extension checks the policy before prompting, before launching the helper and before returning the result. The helper also checks before taking an action and during a recording. A new block cannot undo a button press or retract an image the provider already received. If the permissions file can't be read or is invalid, tools refuse to run instead of guessing.

## Limits

- This is an Orbit pi tool, not Claude’s MCP server. There are no per-session app grants, clipboard tools, input sequences, or full-desktop control. See the [connector parity plan](plans/computer-use-parity.md) for the remaining work.
- Only visible, eligible application windows are offered. System permission dialogs and the companion are not targets. A bundled Orbit window can be captured for visual review but its approval buttons cannot be driven, and the helper itself is never a target. Other apps are not excluded just for having “Orbit” in their name. A press uses the selected Accessibility object, **not** a screen coordinate or the frontmost app. Apps without recognizable, unambiguous native buttons may support visual review only.
- Window or button identity changes can cancel a request. Re-select the target rather than falling back to a different window. The helper doesn't type, launch apps, approve system prompts, capture the full desktop, or run continuously.
- The tool protects **its own operations**, not the whole machine. Orbit's ordinary coding tools and third-party extensions are not sandboxed by this skill. Only load trusted extensions. Snapshots and labels you share become part of pi session history and are subject to the configured provider's policy.
- If the menu row is missing, check that you're in a local macOS session. No helper or skill is forwarded to a remote SSH session or a delegated child. If Settings reports a missing helper or can't check its permissions, update or reinstall Orbit.
