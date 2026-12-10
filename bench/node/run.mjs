import { runGit } from '../../clients/node/gitd-client.mjs';
import { withMode } from './modes.mjs';
import { cleanEnv, withAgent } from './profile.mjs';

async function replay(argv, cwd, concurrency, mode, run) {
  const calls = [];
  const start = performance.now();
  for (let i = 0; i < argv.length; i += i === 0 ? 1 : concurrency) {
    const batch = argv.slice(i, i + (i === 0 ? 1 : concurrency));
    // A connection has one in-flight request. Queue helper and daemon requests
    // on their existing transport and include the queue in client latency.
    let previous = Promise.resolve();
    calls.push(...await Promise.all(batch.map(async args => {
      const before = performance.now();
      try {
        const pending = mode.connect ? previous.then(() => run(args, cwd)) : run(args, cwd);
        if (mode.connect) previous = pending.catch(() => {});
        const result = await pending;
        return { argv: args, ms: performance.now() - before, ...result,
          route: mode.connect ? result.route : 'spawn' };
      } catch (error) {
        return { argv: args, error: error.message };
      }
    })));
  }
  return { id: mode.id, calls, ms: performance.now() - start };
}

export async function runSessions(modes, {
  argv, cwd, sessions, gitd, env = process.env, profile, preload, concurrency = 1,
}) {
  const rounds = [];
  env = { ...env, GIT_OPTIONAL_LOCKS: '0' };
  const original = [];
  if (profile) {
    for (const args of argv) original.push(await runGit(args, { cwd, env: cleanEnv(env), git: modes[0].git }));
  }
  for (let i = 0; i < sessions; i++) {
    const offset = i % modes.length;
    const order = [...modes.slice(offset), ...modes.slice(0, offset)];
    const runs = [];
    for (const mode of order) {
      const run = measuredEnv => withMode(mode, { gitd, env: measuredEnv, profile },
        call => replay(argv, cwd, concurrency, mode, call));
      runs.push(await (profile ? withAgent(profile, preload, gitd, env, run) : run(env)));
    }
    rounds.push(runs);
  }

  for (const runs of rounds) {
    const baseline = profile ? original : runs.find(run => run.id === 'C0').calls;
    for (const run of runs) {
      for (const [i, call] of run.calls.entries()) {
        const expected = baseline[i];
        call.equal = !call.error && !expected.error && call.code === expected.code &&
          call.stdout.equals(expected.stdout) && call.stderr.equals(expected.stderr);
      }
    }
  }
  return rounds;
}
