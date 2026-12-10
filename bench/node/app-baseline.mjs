import assert from 'node:assert/strict';
import { basename, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { withAppScenarios } from './app-fixture.mjs';
import { modes } from './modes.mjs';
import { writeResults } from './output.mjs';
import { runSessions } from './run.mjs';

const { values } = parseArgs({ options: Object.fromEntries(
  ['git', 'gitd', 'out', 'sessions', 'profile', 'preload'].map(key => [key, { type: 'string' }]),
) });
const sessions = Number(values.sessions ?? 3);
assert.ok(Number.isSafeInteger(sessions) && sessions > 0, '--sessions must be a positive integer');
assert.ok(values.gitd && values.out, '--gitd and --out are required');
assert.ok(Boolean(values.profile) === Boolean(values.preload) &&
  (!values.profile || process.platform === 'linux'), '--profile and --preload require each other and Linux');

const git = values.git ? resolve(values.git) : 'git';
const windows = process.platform === 'win32';
const gitName = windows ? 'git.exe' : 'git';
assert.ok(!values.git || (windows ? basename(git).toLowerCase() : basename(git)) === gitName,
  `--git must point to a ${gitName} executable that the helper can find through PATH`);
const gitd = resolve(values.gitd);
const comparisons = modes([git]).filter(mode => mode.id === 'C0' || mode.id === 'C2');
await withAppScenarios(git, async ({ name, argv, cwd, env, version }) => {
  if (name === 'best') process.stdout.write(`${version}\n`);
  const rounds = await runSessions(comparisons, { argv, cwd, gitd, env, sessions,
    profile: values.profile, preload: values.preload && resolve(values.preload) });
  for (const runs of rounds) {
    const { calls } = runs.find(run => run.id === 'C0');
    assert.deepEqual(calls.map(call => call.code),
      argv.map((_, i) => i === 5 ? 128 : i === 16 ? 1 : 0), `${name}: git exit codes`);
  }
  process.stdout.write(`\n${name}\n`);
  const valid = await writeResults(resolve(values.out, name), { cwd, gitd,
    modes: comparisons, rounds, concurrency: 1 });
  if (!valid) process.exitCode = 1;
});
