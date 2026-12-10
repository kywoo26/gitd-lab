import { readFile, writeFile } from 'node:fs/promises';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { auditMode, modes, withMode } from './modes.mjs';
import { writeResults } from './output.mjs';
import { runSessions } from './run.mjs';

const spec = JSON.parse(await readFile(process.argv[2], 'utf8'));
const { cwd, gitd, gits, out, sessions, concurrency, maxConnections, prepare, forms, calls } = spec;
const env = { ...process.env, GIT_OPTIONAL_LOCKS: '0' };
const comparisons = modes(gits, { allowUnverifiedPipe: process.platform === 'win32' })
  .filter(mode => (concurrency === 1 && maxConnections === 1) || ['C0', 'C2'].includes(mode.id));
const git = args => runGit(args, { cwd, env, git: gits[0] });
async function fixture(commands = []) {
  for (const args of commands) {
    const result = await git(args);
    if (result.code) throw new Error(`git ${args.join(' ')}: ${result.stderr}`);
  }
}

if (forms) {
  const rows = [];
  for (const { name, args, prepare, restore } of forms) {
    const mode = { ...comparisons.at(-1), subject: name };
    const helperEnv = { ...env };
    delete helperEnv.GITD_BENCH_MODE_LOG;
    const samples = await withMode(mode, { gitd, env: helperEnv, maxConnections }, async run => {
      await fixture(prepare);
      const expected = await git(args);
      await fixture(restore);
      const samples = [];
      for (let i = 0; i < sessions; i++) {
        await fixture(prepare);
        try {
          await auditMode(mode, env, async () => {
            const start = performance.now();
            const reply = await run(args, cwd);
            samples.push({ ms: performance.now() - start, route: reply.route, equal: reply.daemon &&
              reply.code === expected.code && reply.stdout.equals(expected.stdout) && reply.stderr.equals(expected.stderr) });
          });
        } finally {
          await fixture(restore);
        }
      }
      return samples;
    });
    rows.push({ name, samples });
  }
  await writeFile(out, JSON.stringify(rows));
} else {
  const measured = comparisons.map(mode => ({ ...mode, prepare: () => fixture(prepare) }));
  let rounds;
  try {
    rounds = await runSessions(measured, { argv: calls, cwd, gitd, env, sessions, concurrency, maxConnections,
      profile: spec.profile, preload: spec.preload });
  } finally {
    await fixture(spec.restore);
  }
  await writeResults(out, { cwd, gitd, modes: comparisons, rounds, concurrency, maxConnections });
}
