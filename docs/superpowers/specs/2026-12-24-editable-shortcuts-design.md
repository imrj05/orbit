# Editable shortcuts

Status: approved 2026-12-24. The rules marked † were added while writing this
up, from details found in the code; they were not in the approved message.

**Why.** Orbit's shortcuts are fixed. A person should be able to match habits
from other apps, avoid clashes, and give a key to a command that has none.

## Design

- **Where:** Settings → Shortcuts becomes the editor. Every command in the
  registry is listed, including those that only the palette offers today.
- **Record:** **+** (or **Add shortcut** on a command with no keys) records the
  next key press. Orbit does not run the command that key belongs to. Esc, a
  click elsewhere, leaving the page or losing the window cancels.
- **Several keys or none:** × removes one key. **Reset** restores one command's
  defaults and shows only on a changed command. **Reset all** asks first.
- **Search** by command name, or by pressing keys.
- **Conflicts:** the row names the command that has the key and offers
  **Replace** or **Cancel**. Replace takes the key away from the other command.
  Reset asks the same way when another command now has the default.
  The same key is fine in areas that cannot be active together (Terminal and
  Review). A global shortcut overlaps every area.
- **Safe keys:** a global or Terminal shortcut needs ⌘ or Ctrl, or is a function
  key. † Alt counts only with a key that types nothing (an arrow, Home): Alt
  with a letter types characters on macOS and is Meta in a shell. Single keys
  work only for Review commands.
- **Fixed:** Esc, Quit, ⌘1–⌘9, Tab, sending, and the text-editing keys cannot be
  changed or taken. Fixed rows show their key with no controls.
- † **Shell keys on macOS:** a shortcut the person adds with Ctrl and no ⌘ does
  not fire while the terminal has focus, so ⌃C still reaches the shell.
- **Everywhere at once:** palette, tooltips, sidebar, menu bar and messages show
  the new key without a restart. With no key they show none.
- **Always a way back:** the page is reachable by mouse even with no keys left.

## Storage

`~/.orbit-pi/keybindings.json` holds only the changes, so new defaults still
arrive with updates:

```json
{ "ToggleTerminal": { "add": ["secondary-shift-j"], "remove": ["secondary-j"] } }
```

`secondary` is ⌘ on macOS and Ctrl elsewhere. The file is plain JSON, read at
startup. A bad entry is skipped and named on the page; the rest still apply, and
saving never deletes an entry Orbit does not understand. † A file that is not
JSON at all is left untouched: editing is off until it is fixed or **Reset all**
replaces it, keeping the old one as `keybindings.json.bak`. When an entry
written by hand clashes, the person's key beats a default, and the first command
in registry order beats a later one.

## Not included

Two-step shortcuts (`⌘K S`), import and export, sync between computers, and
reloading a hand edit while Orbit runs.

## Approaches

1. **Save only the changes (chosen).** New defaults keep arriving; needs a merge
   step with conflict rules.
2. Save a full copy of the keymap: simpler to load, but it freezes today's
   defaults for anyone who changes one key.
3. A file with no editor: least work, but conflicts and typos are easy to miss.

## Decision to record

D13 stays: one registry. It gains a layer: the registry owns the defaults, the
person's file changes them, and every surface reads the merged result.
