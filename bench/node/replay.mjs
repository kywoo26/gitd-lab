// Usage: node bench/node/replay.mjs --repo . --calls bench/node/calls-agent-loop.json
//   --git /path/to/git [--git /path/to/wrapper] --gitd /path/to/gitd --out .scratch/results
//   [--sessions 5] [--allow-unverified-pipe]; the daemon, the helper and their fallback
//   find the first --git through PATH, its directory put first.
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { modes } from './modes.mjs';
import { writeResults } from './output.mjs';
import { runSessions } from './run.mjs';

const { values } = parseArgs({ options: {
  ...Object.fromEntries(['repo', 'calls', 'gitd', 'out', 'sessions'].map(key => [key, { type: 'string' }])),
  git: { type: 'string', multiple: true },
  'allow-unverified-pipe': { type: 'boolean', default: false },
} });
const cwd = resolve(values.repo ?? '.');
const gitd = values.gitd ? resolve(values.gitd) : process.env.GITD_EXE;
if (!gitd || !values.calls || !values.out) throw new Error('--gitd (or GITD_EXE), --calls and --out are required');
const comparisons = modes(values.git?.map(path => resolve(path)) ?? ['git'], {
  allowUnverifiedPipe: values['allow-unverified-pipe'],
});
const sessions = Number(values.sessions ?? comparisons.length);
if (!Number.isSafeInteger(sessions) || sessions < 1) throw new Error('--sessions must be a positive integer');
const argv = JSON.parse(await readFile(values.calls, 'utf8'));
if (!Array.isArray(argv) || !argv.length || !argv.every(call =>
  Array.isArray(call) && call.length && call.every(arg => typeof arg === 'string'))) {
  throw new Error('Expected a nonempty array of git argument lists');
}

const rounds = await runSessions(comparisons, { argv, cwd, gitd, sessions });
if (!await writeResults(values.out, { cwd, gitd, modes: comparisons, rounds })) process.exitCode = 1;
