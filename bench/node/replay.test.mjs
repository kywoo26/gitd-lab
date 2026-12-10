import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { delimiter, resolve } from 'node:path';
import { test } from 'node:test';
import { promisify } from 'node:util';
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
  const order = process.platform === 'win32' ? [
    ['C0', 'C2'], ['C2', 'C0'], ['C0', 'C2'],
  ] : [
    ['C0', 'C1', 'C2'], ['C1', 'C2', 'C0'], ['C2', 'C0', 'C1'],
  ];
  assert.deepEqual(rounds.map(runs => runs.map(run => run.id)), order);
  for (const runs of rounds) {
    const { calls: baseline } = runs.find(run => run.id === 'C0');
    assert.deepEqual(baseline.map(call => call.code), [0, 128, 0]);
    for (const { id, calls } of runs) {
      for (const [i, { code, stdout, stderr, daemon, route }] of calls.entries()) {
        assert.deepEqual({ code, stdout, stderr }, {
          code: baseline[i].code, stdout: baseline[i].stdout, stderr: baseline[i].stderr,
        }, `${id}: ${argv[i].join(' ')}`);
        if (id !== 'C0') {
          assert.equal(daemon, true);
          assert.ok(['native', 'fallback', 'git'].includes(route));
        }
      }
    }
  }
  const summary = summarize(rounds, comparisons.map(mode => mode.id));
  assert.equal(summary.valid, true);
  assert.match(summary.markdown, /\| status --porcelain=v2 \|/);
  assert.equal(summary.markdown.includes('C1 제외:'), process.platform === 'win32');
  assert.doesNotMatch(summary.markdown, /C1u/);

  await t.test('explicit Windows-only pipe benchmark', { skip: process.platform !== 'win32' }, async () => {
    const calls = resolve(cwd, 'calls.json');
    await writeFile(calls, JSON.stringify([['rev-parse', '--is-inside-work-tree']]));
    const { stdout } = await promisify(execFile)(process.execPath, [
      resolve('bench/node/replay.mjs'), '--allow-unverified-pipe', '--repo', cwd,
      '--gitd', gitd, '--calls', calls, '--out', cwd, '--sessions', '1',
    ], { env });
    assert.match(stdout, /C1 제외:/);
    assert.match(stdout, /\| C1u: 서버 신원 미확인, 벤치 전용 \|/);
    const result = JSON.parse(await readFile(resolve(cwd, 'results.json'), 'utf8'));
    assert.deepEqual(result.modes.map(mode => mode.id), ['C0', 'C1u', 'C2']);
    assert.equal(result.rounds[0][1].calls[0].daemon, true);
    assert.equal(result.valid, true);
  });
});

// A git given by path, as the bench is run, must still reach the daemon:
// the calls it answers in-process show as native, none bypassing it.
test('calls the daemon answers in-process are native in every connected mode', async t => {
  await mkdir('.scratch', { recursive: true });
  const dir = await mkdtemp(resolve('.scratch/native-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const cwd = resolve(dir, 'repo');
  const home = resolve(dir, 'home');
  await mkdir(cwd);
  await mkdir(home);
  const env = Object.fromEntries(Object.entries(process.env)
    .filter(([key]) => !/^(git|xdg_config_home$)/i.test(key)));
  Object.assign(env, { HOME: home, GIT_CONFIG_NOSYSTEM: '1' });
  const git = gitInPath(env);
  const gitd = resolve('target/debug', process.platform === 'win32' ? 'gitd.exe' : 'gitd');
  assert.equal((await runGit(['init', '-q'], { cwd, env })).code, 0);
  const identity = ['-c', 'user.name=T', '-c', 'user.email=t@example.invalid'];
  assert.equal((await runGit([...identity, 'commit', '-q', '--allow-empty', '-m', 'x'], { cwd, env })).code, 0);
  const argv = [['rev-parse', 'HEAD'], ['log', '-n', '1', '--format=%H'], ['rev-parse', 'HEAD']];
  const comparisons = modes([git]);
  const rounds = await runSessions(comparisons, { argv, cwd, gitd, env, sessions: 1, concurrency: 4, maxConnections: 2 });
  const connected = rounds[0].filter(run => run.id !== 'C0');
  assert.ok(connected.length >= 1);
  for (const { id, calls } of connected) {
    for (const call of calls) {
      assert.deepEqual({ route: call.route, daemon: call.daemon, equal: call.equal },
        { route: 'native', daemon: true, equal: true }, `${id}: ${call.argv.join(' ')}`);
    }
  }
  const summary = summarize(rounds, comparisons.map(mode => mode.id));
  assert.equal(summary.valid, true);
});

function gitInPath(env) {
  const key = Object.keys(env).find(name => name.toUpperCase() === 'PATH');
  const name = process.platform === 'win32' ? 'git.exe' : 'git';
  const found = env[key].split(delimiter).map(dir => resolve(dir, name)).find(path => existsSync(path));
  assert.ok(found, 'git in PATH');
  return found;
}
