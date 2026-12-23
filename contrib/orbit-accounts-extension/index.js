// Orbit's provider-accounts extension, loaded with `pi --extension`.
//
// Registers every extra account in ~/.orbit-pi/accounts.json as its
// own provider (`<provider>~<slug>`, named "<Provider> · <label>"). pi keys
// credentials by provider id, so each account signs in and refreshes on its
// own, and all of them are usable in the same session at once. The Default
// account is the provider itself (built in, or an entry in pi's models.json)
// and is left untouched.
//
// Read once at startup: Orbit restarts pi after an account is added, renamed
// or removed, the same way it loads a changed credential.
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { builtinProviders } from "@earendil-works/pi-ai/providers/all";

import {
  aliasProvider,
  customAccountConfig,
  parseAccounts,
  parseCustomProviders,
} from "./aliases.js";

/// Register the accounts of `models.json` providers. pi itself composes each
/// provider, so an account has exactly the models the Default one has.
async function registerCustomAccounts(pi, accounts) {
  const { getAgentDir, ModelRuntime } = await import("@earendil-works/pi-coding-agent");
  const modelsPath = join(getAgentDir(), "models.json");
  const configs = parseCustomProviders(readFileSync(modelsPath, "utf8"));
  if (!accounts.some((account) => configs.has(account.provider))) return;
  // Reads models.json only: no credential, no network.
  const runtime = await ModelRuntime.create({ modelsPath, refreshOnCreate: false });
  for (const account of accounts) {
    const config = configs.get(account.provider);
    const composed = config && runtime.getProvider(account.provider);
    // A Radius gateway's models and sign-in come from the gateway, not the file.
    if (!composed || config.oauth) continue;
    try {
      pi.registerProvider(account.alias, customAccountConfig(config, composed, account));
    } catch {
      // As below: skip the unusable one, keep the rest.
    }
  }
}

export default async function orbitAccounts(pi) {
  let text;
  try {
    text = readFileSync(join(homedir(), ".orbit-pi", "accounts.json"), "utf8");
  } catch {
    return;
  }
  const accounts = parseAccounts(text);
  if (accounts.length === 0) return;
  const bases = new Map(builtinProviders().map((provider) => [provider.id, provider]));
  for (const account of accounts) {
    const base = bases.get(account.provider);
    if (!base) continue;
    try {
      pi.registerProvider(aliasProvider(base, account));
    } catch {
      // One unusable account must not take the others (or the session) down.
    }
  }
  const custom = accounts.filter((account) => !bases.has(account.provider));
  if (custom.length === 0) return;
  try {
    await registerCustomAccounts(pi, custom);
  } catch {
    // No models.json, or a pi without ModelRuntime: built-in accounts still work.
  }
}
