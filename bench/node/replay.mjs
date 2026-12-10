// Usage: node bench/node/replay.mjs --repo . --calls bench/node/calls-agent-loop.json
//   --git /path/to/git [--git /path/to/wrapper] --gitd /path/to/gitd --out .scratch/results
//   [--sessions 5] [--max-connections N] [--allow-unverified-pipe]; the daemon, the helper and their fallback
//   find the first --git through PATH, its directory put first.
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { modes } from './modes.mjs';
import { writeResults } from './output.mjs';
import { runSessions } from './run.mjs';

const { values } = parseArgs({ options: {
  ...Object.fromEntries(['repo', 'calls', 'gitd', 'out', 'sessions', 'profile', 'preload', 'concurrency',
    'max-connections'].map(key => [key, { type: 'string' }])),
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

const { profile } = values;
const concurrency = Number(values.concurrency ?? 1);
if (![1, 4, 8].includes(concurrency)) throw new Error('--concurrency must be 1, 4 or 8');
if (profile && (process.platform !== 'linux' || !values.preload)) {
  throw new Error('--profile requires Linux and --preload');
}
const maxConnections = values['max-connections'] === undefined ? undefined : Number(values['max-connections']);
if (maxConnections !== undefined && (!Number.isSafeInteger(maxConnections) || maxConnections < 1)) {
  throw new Error('--max-connections must be a positive integer');
}
const preload = values.preload && resolve(values.preload);
const rounds = await runSessions(comparisons, { argv, cwd, gitd, sessions, profile, preload, concurrency, maxConnections });
if (!await writeResults(values.out, { cwd, gitd, modes: comparisons, rounds, concurrency, maxConnections })) process.exitCode = 1;
