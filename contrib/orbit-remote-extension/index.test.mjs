import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { pathToFileURL } from 'node:url';

const install = fs.readFileSync(new URL('./install.cjs', import.meta.url), 'utf8');
const files = ['title', 'quota', 'subagents', 'review', 'ask'].map(extension => {
  const dir = new URL(`../orbit-${extension}-extension/`, import.meta.url);
  return [extension, fs.readdirSync(dir).filter(name => name.endsWith('.js') || name === 'builtins.json')
    .map(name => [name, fs.readFileSync(new URL(name, dir), 'utf8')])];
});
const payload = Buffer.from(JSON.stringify(files));
const request = '{"type":"get_state"}\n';

function fixture(t) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'Orbit host '));
  t.after(() => fs.rmSync(home, { recursive: true, force: true }));
  return path.join(home, '.orbit-pi', 'remote-bundle-v1-test');
}

function run(dir, input = Buffer.concat([payload, Buffer.from(request)])) {
  return spawnSync(process.execPath, ['-e', `${install}\nprocess.stdout.write(fs.readFileSync(0));`, dir, String(payload.length)], { input, encoding: 'utf8' });
}

test('a truncated upload never publishes assets; retries leave the first RPC untouched', t => {
  const dir = fixture(t);
  assert.notEqual(run(dir, payload.subarray(0, -1)).status, 0);
  assert.equal(fs.existsSync(path.join(dir, 'assets')), false);
  for (let i = 0; i < 2; i++) {
    const result = run(dir);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout, request);
  }
  fs.writeFileSync(path.join(dir, 'assets/title/title.js'), 'stale');
  assert.notEqual(run(dir).status, 0);
});

test('the installed entry registers all bridges and discovers only host agents across sessions', async t => {
  const dir = fixture(t);
  const result = run(dir);
  assert.equal(result.status, 0, result.stderr);
  const entry = path.join(dir, 'index.js');
  fs.copyFileSync(new URL('./index.mjs', import.meta.url), entry);
  fs.writeFileSync(path.join(dir, 'package.json'), '{"type":"module"}');
  const home = path.dirname(path.dirname(dir));
  const agentDir = path.join(home, 'custom pi');
  for (const [key, value] of Object.entries({ HOME: home, USERPROFILE: home, PI_CODING_AGENT_DIR: agentDir, ORBIT_REVIEW_EXTENSION: '/inherited/review/index.js', ORBIT_ASK_EXTENSION: '/inherited/ask/index.js' })) {
    const previous = process.env[key];
    t.after(() => { if (previous === undefined) delete process.env[key]; else process.env[key] = previous; });
    process.env[key] = value;
  }
  for (const [base, name] of [[agentDir, 'host-only'], [path.join(home, '.pi/agent'), 'wrong-home']]) {
    fs.mkdirSync(path.join(base, 'agents'), { recursive: true });
    fs.writeFileSync(path.join(base, 'agents', `${name}.md`), `---\nname: ${name}\ndescription: Test agent\ntools: read\n---\nRead files.`);
  }
  const hooks = new Map();
  const tools = [];
  const commands = [];
  // Record the options the entry hands to subagents; a child gets exactly `env`.
  const bridge = path.join(dir, 'assets/subagents/index.js');
  fs.renameSync(bridge, path.join(dir, 'assets/subagents/real.js'));
  fs.writeFileSync(bridge, `import real from './real.js';
export default (pi, options) => { globalThis.orbitSubagentOptions = options; return real(pi, options); };`);
  t.after(() => { delete globalThis.orbitSubagentOptions; });
  const { default: activate } = await import(pathToFileURL(entry));
  await activate({
    on(name, handler) { if (!hooks.has(name)) hooks.set(name, []); hooks.get(name).push(handler); },
    registerTool(tool) { tools.push({ ...tool, sourceInfo: { path: entry } }); },
    getAllTools: () => tools,
    registerCommand(name) { commands.push(name); },
  });
  assert.equal(process.env.ORBIT_REVIEW_EXTENSION, entry);
  assert.equal(process.env.ORBIT_ASK_EXTENSION, entry);
  assert.equal(globalThis.orbitSubagentOptions.env.ORBIT_REVIEW_EXTENSION, '');
  assert.equal(globalThis.orbitSubagentOptions.env.ORBIT_ASK_EXTENSION, '');
  assert.ok(commands.includes('generate-title'));
  assert.ok(commands.includes('orbit-review-state'));
  const review = ['review_comments', 'review_comment', 'review_reply', 'review_resolve'];
  assert.deepEqual(tools.map(tool => tool.name).filter(name => name.startsWith('review_')), review);
  assert.ok(hooks.has('turn_end'));
  // Run the subagent and question listeners only; quota must not make live
  // network calls.
  const ctx = { ui: { notify: message => assert.fail(message) } };
  const starts = hooks.get('session_start').filter(hook => hook === hooks.get('session_start')[0] || /QUESTION_TOOLS/.test(hook));
  assert.equal(starts.length, 2);
  for (let i = 0; i < 2; i++) for (const start of starts) start({}, ctx);
  assert.deepEqual(tools.map(tool => tool.name).sort(), [...review, 'ask_user_question', 'subagent'].sort());
  const subagent = tools.find(tool => tool.name === 'subagent');
  assert.match(subagent.description, /host-only/);
  assert.doesNotMatch(subagent.description, /wrong-home/);
});
