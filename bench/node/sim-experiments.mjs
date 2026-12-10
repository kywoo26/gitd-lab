// Supplementary measurements for R11 §5.10 and R11b E3/E5.
import { randomBytes } from 'node:crypto';
import { appendFile, copyFile, mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { cleanEnv, withAgent } from './profile.mjs';

const [source, condition, dest] = process.argv.slice(2);
const root = resolve('target/release');
const shim = resolve(root, 'libspawn_tax.so');
const env = {
  ...cleanEnv(process.env), GIT_OPTIONAL_LOCKS: '0', GIT_CONFIG_NOSYSTEM: '1',
  GIT_CONFIG_GLOBAL: '/dev/null', GIT_AUTHOR_DATE: '2026-01-01T00:00:00Z',
  GIT_COMMITTER_DATE: '2026-01-01T00:00:00Z',
};
const temp = await mkdtemp(resolve('.scratch/sim-'));
const repo = resolve(temp, 'repo');

async function execute(argv, git, cwd, measuredEnv) {
  const start = performance.now();
  const result = await runGit(argv, { git, cwd, env: measuredEnv });
  return { ...result, ms: performance.now() - start };
}
async function checked(argv, git, cwd, measuredEnv) {
  const result = await execute(argv, git, cwd, measuredEnv);
  if (result.code !== 0) throw new Error(`${git} ${argv.join(' ')}: ${result.stderr}`);
  return result;
}
async function git(...args) {
  return checked(args, 'git', repo, env);
}
function equal(a, b) {
  if (a.code !== b.code || !a.stdout.equals(b.stdout) || !a.stderr.equals(b.stderr)) {
    throw new Error('output mismatch');
  }
}
async function sample(run) {
  if (condition === 'p0') return run(env);
  const result = await withAgent(
    `bench/profiles/${condition}.toml`, shim, resolve(root, 'gitd'), env, run);
  if (!result.agent.valid) {
    const invalid = { agent: result.agent };
    await mkdir(dest, { recursive: true });
    await writeFile(resolve(dest, 'invalid.json'), JSON.stringify(invalid, null, 2));
    throw new Error('invalid agent run');
  }
  return result;
}

try {
  await checked(['clone', '--quiet', '--local', '--no-hardlinks', resolve(source), repo], 'git', temp, env);
  await git('remote', 'set-url', '--push', 'origin', 'DISABLED_no_push');
  await checked(['bench/prepare-repo.py', repo, resolve(dest, 'repo-preparation.json')], 'python3', process.cwd(), env);
  const base = (await git('rev-parse', 'HEAD')).stdout.toString().trim();
  const write = {};
  for (const command of ['add', 'commit']) {
    const args = command === 'add' ? ['add', '--', 'sim-fixture'] :
      ['-c', 'user.name=Simulator', '-c', 'user.email=sim@example.invalid', 'commit', '-qm', 'fixture'];
    async function prepare(round) {
      await git('reset', '-q', '--mixed', base);
      await writeFile(resolve(repo, 'sim-fixture'), `fixture ${round}\n`);
      if (command === 'commit') await git('add', '--', 'sim-fixture');
    }
    await prepare('reference');
    const reference = await git(...args);
    write[command] = await sample(async measuredEnv => {
      const ms = [], object = [];
      for (let round = 0; round < 16; round++) {
        await prepare(round);
        const result = await checked(args, 'git', repo, measuredEnv);
        equal(reference, result);
        ms.push(result.ms);
        object.push((await git('rev-parse', command === 'commit' ? 'HEAD' : ':sim-fixture')).stdout.toString().trim());
      }
      return { ms, object };
    });
  }
  await git('reset', '-q', '--mixed', base);
  await rm(resolve(repo, 'sim-fixture'));
  const args = ['status', '--porcelain=v2', '-b', '-uno'];
  const paths = (await git('ls-files', '-z')).stdout;
  const reference = await git(...args);
  const status = {};
  // Both modes suppress tracked-file content checks. Adding skip-worktree
  // also removes the existence checks while keeping the output identical.
  for (const kind of ['assume-unchanged', 'skip-worktree']) {
    const update = await runGit(['update-index', `--${kind}`, '-z', '--stdin'],
      { cwd: repo, env, input: paths });
    if (update.code !== 0) throw new Error(update.stderr.toString());
    status[kind] = await sample(async measuredEnv => {
      const ms = [];
      for (let round = 0; round < 16; round++) {
        const result = await checked(args, 'git', repo, measuredEnv);
        equal(reference, result);
        ms.push(result.ms);
      }
      return { ms };
    });
  }

  const images = {};
  for (const [exe, args] of [['gitd-probe', ['--noop']], ['gitd', ['--stdio']], ['gitc', ['--version']]]) {
    if (exe === 'gitd-probe' && condition !== 'p0' && condition !== 'p1') continue;
    const original = resolve(root, exe);
    const ref = await checked(args, original, repo, env);
    images[exe] = await sample(async measuredEnv => {
      await checked(args, original, repo, measuredEnv);
      const first_ms = [], repeats_ms = [];
      for (let i = 0; i < (exe === 'gitd-probe' ? 16 : 3); i++) {
        const copy = resolve(temp, `${exe}-${i}`);
        await copyFile(original, copy);
        await appendFile(copy, randomBytes(8));
        for (let run = 0; run < 5; run++) {
          const result = await checked(args, copy, repo, measuredEnv);
          equal(ref, result);
          (run === 0 ? first_ms : repeats_ms).push(result.ms);
        }
        await rm(copy);
      }
      return { first_ms, repeats_ms };
    });
  }

  const e5 = {};
  if (condition === 'p0' || condition === 'p1') {
    const files = resolve(temp, 'files');
    await mkdir(files);
    for (let i = 0; i < 64; i++) await writeFile(resolve(files, `${i}.pack`), randomBytes(256 * 1024));
    for (const threads of [1, 2, 4, 8, 16]) {
      e5[threads] = [];
      for (let rep = 0; rep < 3; rep++) {
        e5[threads].push(await sample(async measuredEnv => {
          const result = await checked(['bench/open-many.py', files, String(threads)], 'python3', process.cwd(), measuredEnv);
          const measured = JSON.parse(result.stdout);
          if (measured.open_ms.length !== 64) throw new Error('E5 expected 64 successful opens');
          return measured;
        }));
      }
    }
  }
  await mkdir(dest, { recursive: true });
  await writeFile(resolve(dest, 'experiments.json'), JSON.stringify({ condition, write, status, images, e5 }, null, 2));
} finally {
  await rm(temp, { recursive: true, force: true });
}
