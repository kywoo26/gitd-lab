import { withMode } from './modes.mjs';

export async function runSessions(modes, { argv, cwd, sessions, gitd, env = process.env }) {
  const rounds = [];
  env = { ...env, GIT_OPTIONAL_LOCKS: '0' };
  for (let i = 0; i < sessions; i++) {
    const offset = i % modes.length;
    const order = [...modes.slice(offset), ...modes.slice(0, offset)];
    const runs = [];
    for (const mode of order) {
      runs.push(await withMode(mode, { gitd, env }, async run => {
        const calls = [];
        const start = performance.now();
        for (const args of argv) {
          const before = performance.now();
          try {
            const result = await run(args, cwd);
            calls.push({ argv: args, ms: performance.now() - before, ...result,
              route: mode.connect ? result.route : 'spawn' });
          } catch (error) {
            calls.push({ argv: args, error: error.message });
          }
        }
        return { id: mode.id, calls, ms: performance.now() - start };
      }));
    }
    rounds.push(runs);
  }

  // Use the corresponding baseline from the same round, wherever it ran.
  for (const runs of rounds) {
    const baseline = runs.find(run => run.id === 'C0').calls;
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
