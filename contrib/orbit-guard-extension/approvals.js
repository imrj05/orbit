/**
 * What sandboxed commands were allowed beyond the sandbox's own rules: sites,
 * and folders to write. An answer lasts for its command, for the chat, or
 * until someone removes it in Settings.
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { OPTION_ALLOW_CHAT, OPTION_ALLOW_ONCE, OPTION_ALWAYS } from "./policy.js";

/** Where "Always allow" is kept. Shared with `crate::sandbox`, which lists and
 * removes. No sandboxed command can write there. */
export function savedPath() {
  const home = process.env.HOME || os.homedir() || ".";
  return path.join(home, ".orbit-pi", "sandbox-allow.json");
}

const isList = (value) => Array.isArray(value) && value.every((entry) => typeof entry === "string");

/** `{ sites, folders }` from its JSON, or `null` if any of it is not as written. */
function parse(text) {
  try {
    const { sites = [], folders = [], ...rest } = JSON.parse(text);
    if (Array.isArray(rest) || !isList(sites) || !isList(folders)) return null;
    return { sites, folders };
  } catch {
    return null;
  }
}

/** What is saved now. A file that cannot be understood allows nothing. */
export function readSaved(file = savedPath()) {
  const none = { sites: [], folders: [], damaged: false };
  let text;
  try {
    text = fs.readFileSync(file, "utf8");
  } catch (error) {
    return { ...none, damaged: error?.code !== "ENOENT" };
  }
  const saved = text.trim().startsWith("{") ? parse(text) : null;
  return saved ? { ...saved, damaged: false } : { ...none, damaged: true };
}

/** Add one to the saved ones. A damaged file stays as it is for its owner. */
export function save(kind, value, file = savedPath()) {
  // Read just before writing: another chat may have added its own.
  const { damaged, ...saved } = readSaved(file);
  if (damaged) return false;
  if (saved[kind].includes(value)) return true;
  saved[kind].push(value);
  const temporary = `${file}.${process.pid}.tmp`;
  try {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(temporary, JSON.stringify(saved), { mode: 0o600 });
    fs.renameSync(temporary, file);
    return true;
  } catch {
    fs.rmSync(temporary, { force: true });
    return false;
  }
}

/** Whether `folder` is still the folder that was allowed, not a link put there. */
function stillThere(folder) {
  try {
    return fs.realpathSync.native(folder) === folder && fs.statSync(folder).isDirectory();
  } catch {
    return false;
  }
}

/**
 * One chat's answers. `inherited` is a parent session's `export()`, which a
 * subagent starts from; `onChange` hears of each new one.
 */
export function createApprovals({ inherited = "", file = savedPath(), onChange = () => {} } = {}) {
  const { sites, folders } = parse(inherited) ?? { sites: [], folders: [] };
  const chat = { sites: new Set(sites), folders: new Set(folders) };
  const exported = () => JSON.stringify({ sites: [...chat.sites], folders: [...chat.folders] });
  const allowed = (kind, value) => chat[kind].has(value) || readSaved(file)[kind].includes(value);

  /** Keep an answer as long as it says. */
  function remember(kind, value, choice) {
    if (choice === OPTION_ALLOW_CHAT || (choice === OPTION_ALWAYS && !save(kind, value, file))) {
      chat[kind].add(value);
      onChange(exported());
    }
  }

  return {
    allowed,
    remember,
    /** The folders every command may write now. */
    folders: () => [...new Set([...chat.folders, ...readSaved(file).folders])].filter(stillThere),
    export: exported,
    /**
     * The sites of one command. `askSite(site, signal)` asks the person; the
     * signal says that the command is over and nobody waits for the answer.
     */
    forCommand(askSite) {
      const answers = new Map();
      const over = new AbortController();
      const ended = new Promise((resolve) => over.signal.addEventListener("abort", () => resolve(undefined), { once: true }));
      const ask = async (site) => {
        const choice = await Promise.race([Promise.resolve(askSite(site, over.signal)).catch(() => undefined), ended]);
        if (over.signal.aborted) return false;
        remember("sites", site, choice);
        // Kept elsewhere now, and can be taken back there.
        if (allowed("sites", site)) answers.delete(site);
        return [OPTION_ALLOW_ONCE, OPTION_ALLOW_CHAT, OPTION_ALWAYS].includes(choice);
      };
      return {
        async allow(site) {
          if (over.signal.aborted) return false;
          if (allowed("sites", site)) return true;
          if (!answers.has(site)) answers.set(site, ask(site));
          return answers.get(site);
        },
        end: () => over.abort(),
      };
    },
  };
}
