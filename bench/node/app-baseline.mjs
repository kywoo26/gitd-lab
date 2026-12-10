import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { basename, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { appFixture } from './app-fixture.mjs';
import { gitFirst, modes } from './modes.mjs';
import { writeResults } from './output.mjs';
import { cleanEnv } from './profile.mjs';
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
const readCalls = async name => JSON.parse(await readFile(new URL(name, import.meta.url), 'utf8'));
const best = await readCalls('calls-app-best.json');
const typical = best.concat(await readCalls('calls-app-typical-extra.json'));
assert.equal(best.length, 22);
assert.equal(typical.length, 28);

const scratch = resolve('.scratch');
await mkdir(scratch, { recursive: true });
const dir = await mkdtemp(join(scratch, 'app-'));
try {
  const home = join(dir, 'home');
  await mkdir(home);
  const isolated = /^(?:GIT_|GITD_|LC_|LANG$|LANGUAGE$|HOME$|XDG_CONFIG_HOME$|TMPDIR$|TMP$|TEMP$)/i;
  const env = gitFirst(Object.fromEntries(Object.entries(cleanEnv(process.env))
    .filter(([name]) => !isolated.test(name))), git);
  Object.assign(env, { HOME: home, XDG_CONFIG_HOME: home, GIT_CONFIG_NOSYSTEM: '1',
    GIT_CONFIG_GLOBAL: join(home, '.gitconfig'), LC_ALL: 'C', TZ: 'UTC',
    TMPDIR: dir, TMP: dir, TEMP: dir });
  const version = await runGit(['--version'], { cwd: dir, env, git });
  assert.equal(version.code, 0, version.stderr.toString('utf8'));
  process.stdout.write(version.stdout);

  for (const [name, argv] of [['best', best], ['typical', typical]]) {
    const cwd = join(dir, name);
    await appFixture(cwd, git, env, name === 'typical');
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
  }
} finally {
  await rm(dir, { recursive: true, force: true });
}
