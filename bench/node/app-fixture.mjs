import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, readdir, rename, rm, utimes, writeFile } from 'node:fs/promises';
import { join, relative, resolve, sep } from 'node:path';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { gitFirst } from './modes.mjs';
import { cleanEnv } from './profile.mjs';

const readme = 'docs/readme.txt';
const staged = 'd00/s00/file.txt';
const unstaged = 'd00/s01/file.txt';
const missing = 'd00/s02/file.txt';
const untracked = 'd00/s02/new.txt';

export async function withAppScenarios(git, run) {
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
      GIT_OPTIONAL_LOCKS: '0', TMPDIR: dir, TMP: dir, TEMP: dir });
    const version = await runGit(['--version'], { cwd: dir, env, git });
    assert.equal(version.code, 0, version.stderr.toString('utf8'));

    for (const [name, argv] of [['best', best], ['typical', typical]]) {
      const cwd = join(dir, name);
      await appFixture(cwd, git, env, name === 'typical');
      await run({ name, argv, cwd, env, version: version.stdout.toString('utf8').trim(), dir });
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

export async function appFixture(cwd, git, env, dirty) {
  await mkdir(cwd);
  const date = '2024-01-01T00:00:00Z';
  const fixtureEnv = { ...env, GIT_OPTIONAL_LOCKS: '1',
    GIT_AUTHOR_NAME: 'Fixture', GIT_AUTHOR_EMAIL: 'fixture@example.invalid', GIT_AUTHOR_DATE: date,
    GIT_COMMITTER_NAME: 'Fixture', GIT_COMMITTER_EMAIL: 'fixture@example.invalid', GIT_COMMITTER_DATE: date,
  };
  async function run(...args) {
    const { code, stdout, stderr } = await runGit(args, { cwd, env: fixtureEnv, git });
    assert.equal(code, 0, `git ${args.join(' ')}: ${stderr}`);
    return stdout.toString('utf8');
  }
  async function write(path, content) {
    const file = join(cwd, path);
    await writeFile(file, content);
    // Keep worktree mtimes older than the index even on coarse filesystems.
    await utimes(file, new Date(date), new Date(date));
  }

  await run('init', '-q', '--initial-branch=main', '--object-format=sha1', '--template=');
  await run('config', 'core.autocrlf', 'false');
  await run('config', 'status.renames', 'false');
  await mkdir(join(cwd, 'docs'));
  await write(readme, 'base\n');
  for (let group = 0; group < 16; group++) {
    const parent = `d${String(group).padStart(2, '0')}`;
    await mkdir(join(cwd, parent));
    for (let i = 0; i < 100; i++) {
      const directory = `${parent}/s${String(i).padStart(2, '0')}`;
      await mkdir(join(cwd, directory));
      if (group * 100 + i < 199) await write(`${directory}/file.txt`, `file ${group}/${i}\n`);
    }
  }
  await run('add', '--all');
  await run('commit', '-qm', 'Base');
  await run('switch', '-qc', 'topic');
  await write(readme, 'topic\n');
  await run('commit', '-qam', 'Topic');
  await run('remote', 'add', 'origin', 'https://example.invalid/repo.git');
  await run('update-ref', 'refs/remotes/origin/main', 'main');
  await run('update-ref', 'refs/remotes/origin/topic', 'topic');
  await run('symbolic-ref', 'refs/remotes/origin/HEAD', 'refs/remotes/origin/main');
  await run('branch', '--set-upstream-to=origin/topic', 'topic');
  await write(readme, 'stashed\n');
  await run('stash', 'push', '-qm', 'Fixture stash');
  await write(readme, 'topic\n');
  await run('update-index', '--refresh', '--force-write-index');

  if (dirty) {
    await write(staged, 'staged edit\n');
    await run('add', '--', staged);
    await write(unstaged, 'unstaged edit\n');
    await rename(join(cwd, missing), join(cwd, untracked));
  }

  const entries = (await readdir(cwd, { recursive: true, withFileTypes: true }))
    .filter(entry => relative(cwd, join(entry.parentPath, entry.name)).split(sep)[0] !== '.git');
  assert.equal(entries.filter(entry => entry.isDirectory()).length, 1617, 'worktree directories');
  assert.equal(entries.filter(entry => entry.isFile()).length, 200, 'worktree files');
  assert.equal((await run('ls-files', '-z')).split('\0').length - 1, 200, 'index entries');

  assert.equal(await run('symbolic-ref', 'HEAD'), 'refs/heads/topic\n');
  assert.equal(await run('rev-list', '--count', 'main..topic'), '1\n');
  for (const branch of ['main', 'topic']) {
    assert.equal(await run('rev-parse', `refs/remotes/origin/${branch}`), await run('rev-parse', branch));
  }
  assert.equal(await run('symbolic-ref', 'refs/remotes/origin/HEAD'), 'refs/remotes/origin/main\n');
  assert.equal(await run('rev-parse', '--symbolic-full-name', '@{upstream}'), 'refs/remotes/origin/topic\n');
  assert.equal(await run('for-each-ref', '--format=%(upstream:remotename)%00%(upstream:remoteref)',
    'refs/heads/topic'), 'origin\0refs/heads/topic\n');
  assert.equal(await run('stash', 'list', '--format=%gs'), 'On topic: Fixture stash\n');
  assert.equal(await run('show', `stash@{0}:${readme}`), 'stashed\n');
  assert.equal(await run('status', '--porcelain=v1', '-z', '-uall'), dirty
    ? `M  ${staged}\0 M ${unstaged}\0 D ${missing}\0?? ${untracked}\0` : '');
}
