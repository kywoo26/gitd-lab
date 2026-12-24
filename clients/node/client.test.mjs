import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { chmod, lstat, mkdir, mkdtemp, readFile, rename, rm, symlink, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { resolve } from 'node:path';
import { Readable } from 'node:stream';
import { test } from 'node:test';
import { responseReader } from './frames.mjs';
import { compared, createClient, runGit } from './gitd-client.mjs';
import { connectSocket } from './socket.mjs';

test('real daemon on a protected Unix socket, and unavailable daemon', {
  skip: process.platform === 'win32',
}, async t => {
  await mkdir('.scratch', { recursive: true });
  const endpoint = await mkdtemp(resolve('.scratch/t-'));
  const cwd = resolve(endpoint, 'repo');
  await mkdir(cwd);
  const env = { ...process.env, GITD_IDLE_MS: '1000', GIT_OPTIONAL_LOCKS: '0',
    GITD_SOCKET: resolve(endpoint, 's') };
  for (const key of Object.keys(env)) if (/^git/i.test(key) && ![
    'GITD_SOCKET', 'GITD_IDLE_MS', 'GIT_OPTIONAL_LOCKS',
  ].includes(key)) delete env[key];
  const gitd = resolve('target/debug/gitd');
  const absent = createClient({ env, gitd: '' });
  let launches = 0, connections = 0;
  const client = createClient({ env, gitd, maxConnections: 2, async connect(options) {
    const connection = await connectSocket({ ...options, onLaunch: () => launches++ });
    if (connection) connections++;
    return connection;
  } });
  t.after(async () => {
    client.close();
    absent.close();
    await rm(endpoint, { recursive: true, force: true });
  });
  assert.equal((await runGit(['init', '-q'], { cwd, env })).code, 0);
  for (const argv of [['status', '--porcelain=v2', '-b'], ['rev-parse', '--verify', 'missing']]) {
    const expected = await runGit(argv, { cwd, env });
    assert.deepEqual(await absent.run(argv, { cwd }), { ...expected, route: 'fallback', daemon: false });
  }
  await Promise.all([['status', '--porcelain=v2', '-b'], ['rev-parse', '--verify', 'missing']].map(async argv => {
    const [expected, { route, daemon, ...output }] = await Promise.all([
      runGit(argv, { cwd, env }), client.run(argv, { cwd }),
    ]);
    assert.equal(daemon, true);
    assert.ok(['git', 'native', 'fallback'].includes(route));
    assert.deepEqual(output, { stdout: expected.stdout, stderr: expected.stderr, code: expected.code });
  }));
  assert.equal(launches, 1);
  assert.equal(connections, 2);
  // The daemon started with this env answers a born HEAD in-process.
  const identity = ['-c', 'user.name=T', '-c', 'user.email=t@example.invalid'];
  assert.equal((await runGit([...identity, 'commit', '-q', '--allow-empty', '-m', 'x'], { cwd, env })).code, 0);
  for (const argv of [['rev-parse', 'HEAD'], ['log', '-n', '1', '--format=%H']]) {
    const expected = await runGit(argv, { cwd, env });
    const { route, daemon, ...output } = await client.run(argv, { cwd });
    assert.deepEqual({ route, daemon }, { route: 'native', daemon: true });
    assert.deepEqual(output, { stdout: expected.stdout, stderr: expected.stderr, code: expected.code });
  }
  // `link/..` is the parent of the link's target, another repository, as
  // the OS resolves it, not `cwd` as the string says.
  const other = resolve(endpoint, 'other');
  await mkdir(resolve(other, 'sub'), { recursive: true });
  assert.equal((await runGit(['init', '-q'], { cwd: other, env })).code, 0);
  assert.equal((await runGit([...identity, 'commit', '-q', '--allow-empty', '-m', 'y'], { cwd: other, env })).code, 0);
  await symlink(resolve(other, 'sub'), resolve(cwd, 'link'));
  const viaLink = `${cwd}/link/..`;
  const expected = await runGit(['rev-parse', 'HEAD'], { cwd: viaLink, env });
  assert.deepEqual(expected.stdout, (await runGit(['rev-parse', 'HEAD'], { cwd: other, env })).stdout);
  const linked = await client.run(['rev-parse', 'HEAD'], { cwd: viaLink });
  assert.deepEqual(linked, { stdout: expected.stdout, stderr: expected.stderr, code: 0, route: 'native', daemon: true });
  // What crates/gitc/tests/common/include_conditions.rs checks of `PWD`.
  const extra = resolve(endpoint, 'extra'), entry = ['config', '--get', 'gitd.entered'];
  await symlink('.', resolve(endpoint, 'work'));
  await mkdir(resolve(cwd, 'sub'));
  await writeFile(extra, '[gitd]\n\tentered = yes\n');
  assert.equal((await runGit(['worktree', 'add', '-q', '../linked'], { cwd, env })).code, 0);
  const cases = JSON.parse(await readFile('clients/pwd-cases.json', 'utf8'));
  for (const [condition, dir, PWD, sent, route] of [...cases, ['onbranch:main', 'repo', '\ud800']]) {
    const within = resolve(endpoint, dir), named = PWD.replace('@', endpoint);
    const key = `includeIf.${condition.replace('@', endpoint)}.path`, caller = { ...env, PWD: named };
    assert.equal((await runGit(['config', key, extra], { cwd, env })).code, 0);
    let request;
    const entered = createClient({ env: caller, async connect() {
      const { writable, ...connection } = await connectSocket({ env, gitd });
      const write = (line, done) => { request = JSON.parse(line); writable.write(line, done); };
      return { ...connection, writable: { write } };
    } });
    const expected = await runGit(entry, { cwd: within, env: caller });
    assert.deepEqual(await entered.run(entry, { cwd: within }),
      { ...expected, route: route ?? 'fallback', daemon: route !== undefined }, `${condition} ${dir} ${PWD}`);
    assert.equal(request?.env.PWD, sent ? named : undefined);
    entered.close();
    assert.equal((await runGit(['config', '--unset', key], { cwd, env })).code, 0);
  }
  // A git of the caller's choosing runs as it is, never the daemon.
  const chosen = createClient({ env, gitd, git: 'false' });
  t.after(() => chosen.close());
  const ran = await chosen.run(['rev-parse', 'HEAD'], { cwd });
  assert.deepEqual({ code: ran.code, route: ran.route, daemon: ran.daemon }, { code: 1, route: 'fallback', daemon: false });
  // A link to a directory whose name is not UTF-8 is not sent: decoded with
  // U+FFFD it would name another repository, the one created here.
  const bad = Buffer.concat([Buffer.from(`${endpoint}/repo-`), Buffer.from([0xff])]);
  const replaced = `${endpoint}/repo-\ufffd`;
  for (const [dir, message] of [[bad, 'original'], [replaced, 'replacement']]) {
    const made = resolve(endpoint, message);
    await mkdir(made);
    assert.equal((await runGit(['init', '-q'], { cwd: made, env })).code, 0);
    assert.equal((await runGit([...identity, 'commit', '-q', '--allow-empty', '-m', message],
      { cwd: made, env })).code, 0);
    try {
      await rename(made, dir);
    } catch {
      return t.skip('the file system takes only UTF-8 names');
    }
  }
  await symlink(bad, resolve(endpoint, 'bad'));
  const viaBad = resolve(endpoint, 'bad');
  const original = await runGit(['rev-parse', 'HEAD'], { cwd: viaBad, env });
  assert.notDeepEqual(original.stdout, (await runGit(['rev-parse', 'HEAD'], { cwd: replaced, env })).stdout);
  assert.deepEqual(await client.run(['rev-parse', 'HEAD'], { cwd: viaBad }),
    { ...original, route: 'fallback', daemon: false });
});

test('the compared environment', () => {
  const vars = compared({ PATH: '/bin', TZ: 'UTC', LANG: '', LC_ALL: 'C', GIT_DIR: 'x', GITD_SOCKET: 's', HOMEX: 'h' });
  assert.deepEqual(vars, { TZ: 'UTC', LANG: '', LC_ALL: 'C', GIT_DIR: 'x' });
});

test('an unverified endpoint receives no connection and git runs locally', async t => {
  await mkdir('.scratch', { recursive: true });
  const dir = await mkdtemp(resolve('.scratch/t-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const parent = resolve(dir, 'owned');
  await mkdir(parent, { mode: 0o700 });
  const path = process.platform === 'win32'
    ? `\\\\.\\pipe\\gitd-unverified-${process.pid}` : resolve(parent, 's');
  let connections = 0;
  const server = createServer(socket => {
    connections++;
    socket.end('{"exit":23,"route":"git"}\n');
  }).listen(path);
  await once(server, 'listening');
  t.after(() => new Promise(ok => server.close(ok)));
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^git/i.test(key)));
  const expected = await runGit(['version'], { env });
  async function rejects(endpoint, gitd = '') {
    let launches = 0;
    const client = createClient({ env: { ...env, GITD_SOCKET: endpoint }, gitd,
      connect: options => connectSocket({ ...options, onLaunch: () => launches++ }) });
    try {
      assert.deepEqual(await client.run(['version']), { ...expected, route: 'fallback', daemon: false });
      assert.equal(connections, 0);
      assert.equal(launches, 0);
    } finally {
      client.close();
    }
  }
  if (process.platform === 'win32') {
    await rejects(path);
    return;
  }
  await chmod(path, 0o600);
  await t.test('writable ancestor', async () => {
    await chmod(dir, 0o777);
    try {
      await rejects(path);
    } finally {
      await chmod(dir, 0o700);
    }
  });
  await t.test('symlink directory component', async () => {
    const link = resolve(dir, 'link');
    await symlink(parent, link);
    await rejects(resolve(link, 's'));
  });
  await t.test('socket owned by another UID', { skip: process.platform !== 'linux' }, async t => {
    const changed = spawnSync('sudo', ['-n', 'chown', '--no-dereference', 'nobody', path]);
    if (changed.status !== 0) {
      assert.ok(!process.env.CI, changed.stderr?.toString() || changed.error?.message);
      t.skip('changing the fixture socket owner requires passwordless sudo');
      return;
    }
    assert.notEqual((await lstat(path)).uid, process.geteuid());
    // A connect would hit EACCES and try to launch a daemon if the owner
    // check were missing. The preflight must reject the path immediately.
    await rejects(path, resolve('target/debug/gitd'));
  });
});

function fake(wire, keep = false) {
  return createClient({ connect() {
    const child = spawn(process.execPath, ['-e', `
      const lines = require('node:readline').createInterface({ input: process.stdin });
      lines.on('line', () => {
        const bytes = Buffer.from(process.argv[1], 'base64');
        process.stdout.write(bytes.subarray(0, 2));
        process.stdout.write(bytes.subarray(2), () => {
          if (process.argv[2] === 'end') lines.close(), process.stdin.destroy();
        });
      });
    `, wire.toString('base64'), keep ? 'keep' : 'end'],
    { stdio: ['pipe', 'pipe', 'ignore'] });
    return { readable: child.stdout, writable: child.stdin, close: () => child.kill() };
  } });
}

test('stdio fake: binary output, connection reuse, fallback and unknown error', async t => {
  const binary = Buffer.from([255, 10, 0]);
  const client = fake(Buffer.concat([Buffer.from('{"stream":"stdout","len":3}\n'), binary,
    Buffer.from('{"exit":0,"route":"native"}\n')]), true);
  t.after(client.close);
  for (let i = 0; i < 2; i++) {
    const result = await client.run(['version']);
    assert.deepEqual(result, { stdout: binary, stderr: Buffer.alloc(0), code: 0, route: 'native', daemon: true });
  }
  const expected = await runGit(['version']);
  for (const wire of ['{"fallback":true}\n', '{"error":"future","message":"reason"}\n']) {
    const client = fake(Buffer.from(wire));
    t.after(client.close);
    assert.deepEqual(await client.run(['version']), { ...expected, route: 'fallback', daemon: true });
  }
});

test('an incomplete or invalid response is discarded before falling back', async () => {
  const expected = await runGit(['version']);
  for (const wire of [
    '', '{"fallback":true}', '{"exit":0,"route":"x"}\n',
    '{"stream":"stdout","len":2}\nx', '{"stream":"stdout","len":2}\nxy', '{"stream":"stdout","len":1048577}\n',
    '{"stream":"stdout","len":0}\n{"fallback":true}\n', '{"exit":0.0,"route":"git"}\n',
    '{"exit":0,"route":"git","fallback":true}\n', '{"fallback":true,"len":0}\n',
    '{"fallback":true,"space":"' + ' '.repeat(4096) + '"}\n',
  ]) {
    const bytes = Buffer.from(wire);
    await assert.rejects(responseReader(Readable.from([bytes]))());
    const client = fake(bytes);
    assert.deepEqual(await client.run(['version']), { ...expected, route: 'fallback', daemon: true });
  }
});
