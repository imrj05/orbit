// This entry runs on the host. Never use forwarded local extension paths,
// credentials, account routes or Settings → Subagents state for delegation.
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import title from './assets/title/index.js';
import quota from './assets/quota/index.js';
import subagents from './assets/subagents/index.js';
import review from './assets/review/index.js';
import ask from './assets/ask/index.js';

export default async function activate(pi) {
  const home = os.homedir();
  const guardrails = ['remote-guard', 'remote-workflow'].map(dir =>
    path.join(home, '.orbit-pi', dir, 'index.js'));
  const entryPath = path.join(home, '.orbit-pi', path.basename(path.dirname(fileURLToPath(import.meta.url))), 'index.js');
  subagents(pi, {
    home,
    entryPath,
    userDir: process.env.PI_CODING_AGENT_DIR
      ? path.join(process.env.PI_CODING_AGENT_DIR, 'agents') : undefined,
    env: {
      ...process.env,
      ORBIT_BUNDLED_EXTENSIONS: JSON.stringify(guardrails),
      ORBIT_SUBAGENT_STATUS_TOKEN: '',
      ORBIT_REVIEW_EXTENSION: '',
      ORBIT_ASK_EXTENSION: '',
    },
  });
  title(pi);
  // pi reports this entry as the source of the review and question tools; the
  // guard and the workflow extension trust them by comparing it with these.
  process.env.ORBIT_REVIEW_EXTENSION = entryPath;
  review(pi);
  process.env.ORBIT_ASK_EXTENSION = entryPath;
  ask(pi);
  await quota(pi);
}
