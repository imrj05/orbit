/**
 * The git commands that may leave the sandbox without a question, because the
 * person said that everyday git should not ask.
 *
 * They run with everything the person can do, so this lists what is known to be
 * harmless and refuses all else: an option it does not know, a remote that is
 * not in git's config, a second program. Refused only means asked about, as any
 * command outside the sandbox is. What git runs or obeys by itself, its hooks and
 * config, no sandboxed command can change (`sandbox.js`).
 */
import { execFileSync } from "node:child_process";

const words = (text) => new Set(text.split(" "));

/**
 * Per command: the options without a value, those with one, and what else may
 * stand there. Nothing that forces, deletes, starts a program, reads a file for
 * its text or skips a hook.
 */
const COMMANDS = {
  push: { flags: words("-u --set-upstream --tags --follow-tags --all -q --quiet -v --verbose -n --dry-run --porcelain --progress --no-progress --atomic"), network: true },
  pull: { flags: words("--rebase --no-rebase --ff --ff-only --no-ff --autostash --no-edit --tags --no-tags -p --prune -q --quiet -v --verbose"), network: true },
  fetch: { flags: words("--all --tags -t --no-tags -p --prune --unshallow -q --quiet -v --verbose --dry-run --progress"), values: words("--depth"), network: true },
  "ls-remote": { flags: words("--heads --branches --tags --refs -q --quiet"), network: true },
  commit: {
    flags: words("-a --all --amend --no-edit --allow-empty -s --signoff -S --gpg-sign -q --quiet -v --verbose"),
    values: words("-m --message -am -qm -sm"),
  },
  tag: { flags: words("-a --annotate -s --sign"), values: words("-m --message -am -sm") },
  add: { flags: words("-A --all -u --update -v --verbose") },
  status: { flags: words("-s --short -b --branch -sb --porcelain") },
};

/** A remote's name. A path or an address has a slash, a colon or a dot first. */
const REMOTE = /^\w[\w.-]*$/;
/** A branch, or `from:to`. An empty side deletes, and a `+` forces. */
const REF = /^\w[\w./-]*(:\w[\w./-]*)?$/;
/** Addresses git reaches over the network, not a folder or a helper program. */
const NETWORK_URL = /^((https?|ssh):\/\/|[^/:]+:(?!:|\/\/))/;

/**
 * One word at the start of the rest. Only characters that mean themselves in any
 * shell, unless quoted, and nothing a quoted word would have a shell work out.
 */
const WORD = /[ \t]*((?:[\w./:@%+=,-]|'[^'\\\0]*'|"[^"$`\\\0]*")+)(?=[ \t]|$|&&)/y;
const AND = /[ \t]*&&/y;

/** The words of each command in `git … && git …`, or `null`. */
function split(text) {
  const commands = [[]];
  let at = 0;
  const take = (pattern) => {
    pattern.lastIndex = at;
    const match = pattern.exec(text);
    if (match) at = pattern.lastIndex;
    return match;
  };
  while (at < text.length) {
    const word = take(WORD);
    // zsh replaces `=ls` with the program's path.
    if (word?.[1].startsWith("=")) return null;
    if (word) commands.at(-1).push(word[1].replace(/'([^']*)'|"([^"]*)"/g, (_, single, double) => single ?? double));
    else if (take(AND)) commands.push([]);
    else return null;
  }
  return commands;
}

/** `{ network, remote }` for one git command that is plain, or `null`. */
function parseOne([program, name, ...rest]) {
  const command = Object.hasOwn(COMMANDS, name ?? "") ? COMMANDS[name] : null;
  if (program !== "git" || !command) return null;
  const found = [];
  while (rest.length > 0) {
    const word = rest.shift();
    if (word === "--" && !command.network) {
      found.push(...rest.splice(0));
    } else if (!word.startsWith("-")) {
      found.push(word);
    } else if (command.values?.has(word)) {
      if (rest.shift() === undefined) return null;
    } else if (!command.flags.has(word)) {
      const [option, value] = word.split(/=(.*)/s);
      if (!option.startsWith("--") || value === undefined || !command.values?.has(option)) return null;
    }
  }
  if (!command.network) return { network: false, remote: null };
  const [remote = null, ...refs] = found;
  if ((remote !== null && !REMOTE.test(remote)) || !refs.every((ref) => REF.test(ref))) return null;
  return { network: true, remote };
}

/**
 * What `command` is when it is only everyday git: whether it uses the network,
 * and the remotes it names (`null` for git's default). Otherwise `null`.
 */
export function parseGit(command) {
  if (typeof command !== "string") return null;
  const parsed = split(command.trim())?.map(parseOne);
  if (!parsed || parsed.includes(null)) return null;
  const connecting = parsed.filter((one) => one.network);
  return { network: connecting.length > 0, remotes: connecting.map((one) => one.remote) };
}

/** Every remote in git's config, with all its addresses. */
function configuredRemotes(cwd, env) {
  const found = new Map();
  const list = execFileSync("git", ["config", "--null", "--get-regexp", "^remote\\..*\\.(url|pushurl)$"], {
    cwd, env: gitEnv(env), encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 5000,
  });
  for (const entry of list.split("\0").filter(Boolean)) {
    const [key, url = ""] = entry.split(/\n(.*)/s);
    const name = key.slice("remote.".length, key.lastIndexOf("."));
    found.set(name, [...(found.get(name) ?? []), url]);
  }
  return found;
}

/**
 * Whether `command`, run in `cwd`, may leave the sandbox without a question. Its
 * remotes have to be in git's config: git also takes one from `.git/remotes`,
 * where a sandboxed command can put any address.
 */
export function isPlainGit(command, cwd, env = process.env) {
  const parsed = parseGit(command);
  if (!parsed) return false;
  if (!parsed.network) return true;
  try {
    const known = configuredRemotes(cwd, env);
    return parsed.remotes.every((name) => known.has(name ?? "origin"))
      && [...known.values()].flat().every((url) => NETWORK_URL.test(url));
  } catch {
    // No remote, no repository or no git.
    return false;
  }
}

/**
 * `env` for running one: git then refuses folders and helper programs as remotes,
 * and a folder that was made to look like a repository.
 */
export function gitEnv(env) {
  const count = Number.parseInt(env.GIT_CONFIG_COUNT, 10) || 0;
  return {
    ...env,
    GIT_ALLOW_PROTOCOL: "http:https:ssh",
    GIT_CONFIG_COUNT: String(count + 1),
    [`GIT_CONFIG_KEY_${count}`]: "safe.bareRepository",
    [`GIT_CONFIG_VALUE_${count}`]: "explicit",
  };
}
