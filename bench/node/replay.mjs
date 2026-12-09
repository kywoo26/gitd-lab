// Usage: node bench/node/replay.mjs --repo . --calls bench/node/calls-agent-loop.json
//   --git /path/to/git --gitd /path/to/gitd --out .scratch/results
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { createClient, runGit } from '../../clients/node/gitd-client.mjs';
import { summarize } from './summary.mjs';

const { values } = parseArgs({ options: Object.fromEntries(
  ['repo', 'calls', 'git', 'gitd', 'out'].map(key => [key, { type: 'string' }]),
) });
const cwd = resolve(values.repo ?? '.');
const gitd = values.gitd ? resolve(values.gitd) : process.env.GITD_EXE;
if (!gitd || !values.calls || !values.out) throw new Error('--gitd (or GITD_EXE), --calls and --out are required');
const git = values.git ? resolve(values.git) : 'git';
const argv = JSON.parse(await readFile(values.calls, 'utf8'));
if (!Array.isArray(argv) || !argv.length || !argv.every(call =>
  Array.isArray(call) && call.length && call.every(arg => typeof arg === 'string'))) {
  throw new Error('Expected a nonempty array of git argument lists');
}

await mkdir('.scratch', { recursive: true });
const endpoint = await mkdtemp(resolve('.scratch/n-'));
const env = { ...process.env, GIT_OPTIONAL_LOCKS: '0', GITD_IDLE_MS: '10000',
  GITD_SOCKET: process.platform === 'win32'
    ? `\\\\.\\pipe\\gitd-replay-${process.pid}-${endpoint.slice(-6)}` : resolve(endpoint, 's') };
const client = createClient({ env, git, gitd });
async function replay(run, captureFailure = false) {
  const start = performance.now();
  const calls = [];
  for (const args of argv) {
    const before = performance.now();
    try {
      const result = await run(args, { cwd, env, git });
      calls.push({ argv: args, ms: performance.now() - before, ...result });
    } catch (error) {
      if (!captureFailure) throw error;
      calls.push({ argv: args, ms: performance.now() - before, error: error.message });
    }
  }
  return { ms: performance.now() - start, calls };
}

const c0 = await replay(runGit);
let c1;
try {
  c1 = await replay(client.run, true);
} finally {
  client.close();
}
for (const [i, call] of c1.calls.entries()) {
  const baseline = c0.calls[i];
  call.equal = !call.error && call.code === baseline.code &&
    call.stdout.equals(baseline.stdout) && call.stderr.equals(baseline.stderr);
}
const { valid, counts, markdown } = summarize(c0, c1);
for (const session of [c0, c1]) {
  for (const call of session.calls) {
    delete call.stdout;
    delete call.stderr;
    if (!valid) delete call.ms;
  }
  if (!valid) delete session.ms;
}
await mkdir(values.out, { recursive: true });
await Promise.all([
  writeFile(resolve(values.out, 'results.json'), JSON.stringify({ cwd, git, gitd, valid, counts, c0, c1 }, null, 2) + '\n'),
  writeFile(resolve(values.out, 'summary.md'), markdown),
]);
process.stdout.write(markdown);
if (!valid) process.exitCode = 1;
