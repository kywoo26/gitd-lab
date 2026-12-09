import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { modes } from './modes.mjs';
import { runSessions } from './run.mjs';
import { summarize } from './summary.mjs';

test('rotating replay agrees across spawn, socket and real stdio helper', async t => {
  await mkdir('.scratch', { recursive: true });
  const cwd = await mkdtemp(resolve('.scratch/repo-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^git/i.test(key)));
  env.GIT_OPTIONAL_LOCKS = '0';
  const gitd = resolve('target/debug', process.platform === 'win32' ? 'gitd.exe' : 'gitd');
  assert.equal((await runGit(['init', '-q'], { cwd, env })).code, 0);
  await writeFile(resolve(cwd, 'untracked.txt'), 'test\n');
  const argv = [['status', '--porcelain=v2', '-b'], ['rev-parse', '--verify', 'missing'], ['ls-files']];
  const comparisons = modes(['git']);
  const rounds = await runSessions(comparisons, { argv, cwd, gitd, env, sessions: 3 });
  assert.deepEqual(rounds.map(runs => runs.map(run => run.id)), [
    ['C0', 'C1', 'C2'], ['C1', 'C2', 'C0'], ['C2', 'C0', 'C1'],
  ]);
  for (const runs of rounds) {
    const { calls: baseline } = runs.find(run => run.id === 'C0');
    assert.deepEqual(baseline.map(call => call.code), [0, 128, 0]);
    for (const { id, calls } of runs) {
      for (const [i, { code, stdout, stderr, daemon, route }] of calls.entries()) {
        assert.deepEqual({ code, stdout, stderr }, {
          code: baseline[i].code, stdout: baseline[i].stdout, stderr: baseline[i].stderr,
        }, `${id}: ${argv[i].join(' ')}`);
        if (id === 'C1' && process.platform === 'win32') {
          assert.equal(daemon, false);
          assert.equal(route, 'fallback');
        } else if (id !== 'C0') {
          assert.equal(daemon, true);
          assert.ok(['native', 'fallback', 'git'].includes(route));
        }
      }
    }
  }
  const summary = summarize(rounds, comparisons.map(mode => mode.id));
  assert.equal(summary.valid, true);
  assert.match(summary.markdown, /\| status --porcelain=v2 \|/);
});
