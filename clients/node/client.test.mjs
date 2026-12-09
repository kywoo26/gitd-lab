import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { chmod, mkdir, mkdtemp, rm } from 'node:fs/promises';
import { createServer } from 'node:net';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { createClient, runGit } from './gitd-client.mjs';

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
  const client = createClient({ env, gitd });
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
  for (const argv of [['status', '--porcelain=v2', '-b'], ['rev-parse', '--verify', 'missing']]) {
    const expected = await runGit(argv, { cwd, env });
    const { route, daemon, ...output } = await client.run(argv, { cwd });
    assert.equal(daemon, true);
    assert.ok(['git', 'native', 'fallback'].includes(route));
    assert.deepEqual(output, { stdout: expected.stdout, stderr: expected.stderr, code: expected.code });
  }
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
  if (process.platform !== 'win32') {
    await chmod(path, 0o600);
    // Even a protected immediate parent can be moved if an ancestor is writable.
    await chmod(dir, 0o777);
  }
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^git/i.test(key)));
  env.GITD_SOCKET = path;
  const client = createClient({ env, gitd: '' });
  t.after(client.close);
  const expected = await runGit(['version'], { env });
  assert.deepEqual(await client.run(['version']), { ...expected, route: 'fallback', daemon: false });
  assert.equal(connections, 0);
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

test('an incomplete or invalid response never reruns git', async () => {
  for (const wire of [
    '', '{"fallback":true}', '{"exit":0,"route":"x"}\n',
    '{"stream":"stdout","len":2}\nx', '{"stream":"stdout","len":1048577}\n',
    '{"stream":"stdout","len":0}\n{"fallback":true}\n', '{"exit":0.0,"route":"git"}\n',
    '{"exit":0,"route":"git","fallback":true}\n', '{"fallback":true,"len":0}\n',
    '{"fallback":true,"space":"' + ' '.repeat(4096) + '"}\n',
  ]) {
    const client = fake(Buffer.from(wire));
    await assert.rejects(client.run(['version']));
  }
});
