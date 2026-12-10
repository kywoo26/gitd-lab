import assert from 'node:assert/strict';
import { once } from 'node:events';
import { mkdir, mkdtemp, rm } from 'node:fs/promises';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { createClient, runGit } from './gitd-client.mjs';
import { connectStdio } from './stdio.mjs';

test('overlapping stdio calls reuse bounded helpers and survive losing one', async t => {
  await mkdir('.scratch', { recursive: true });
  const cwd = await mkdtemp(resolve('.scratch/pool-'));
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^git/i.test(name)));
  const gitd = resolve('target/debug', process.platform === 'win32' ? 'gitd.exe' : 'gitd');
  const children = [];
  let victim;
  const client = createClient({ env, gitd, maxConnections: 2, async connect(options) {
    let child, closed;
    const connection = await connectStdio({ ...options, onLaunch(launched) {
      child = launched;
      closed = once(child, 'close');
      children.push({ child, closed });
    } });
    return { ...connection, writable: { write(request, complete) {
      if (victim !== child) return connection.writable.write(request, complete);
      victim = undefined;
      // Kill the busy helper before it can deliver this request's response.
      child.kill();
      closed.then(() => connection.writable.write(request, complete));
    } } };
  } });
  t.after(async () => {
    client.close();
    await Promise.all(children.map(({ closed }) => closed));
    await rm(cwd, { recursive: true, force: true });
  });
  const init = args => runGit(args, { cwd, env });
  assert.equal((await init(['init', '-q'])).code, 0);
  const identity = ['-c', 'user.name=T', '-c', 'user.email=t@example.invalid'];
  assert.equal((await init([...identity, 'commit', '-q', '--allow-empty', '-m', 'base'])).code, 0);
  const commands = Array.from({ length: 8 }, (_, i) => i % 2
    ? ['log', '-n', '1', '--format=%H'] : ['rev-parse', 'HEAD']);
  const expected = await Promise.all(commands.map(init));
  const run = argv => client.run(argv, { cwd });

  assert.equal(children.length, 0);
  assert.equal((await run(commands[0])).route, 'native');
  assert.equal(children.length, 1);
  const burst = async () => {
    const results = await Promise.all(commands.map(run));
    assert.deepEqual(results.map(({ route, daemon, ...output }) => output),
      expected.map(({ route, ...output }) => output));
    assert.ok(results.every(result => result.daemon));
    return results.map(result => result.route);
  };
  const native = Array(commands.length).fill('native');
  assert.deepEqual(await burst(), native);
  assert.equal(children.length, 2);
  // Arm the first helper for its next write, while the other stays available.
  victim = children[0].child;
  const routes = await burst();
  assert.equal(routes.filter(route => route === 'fallback').length, 1);
  assert.equal(routes.filter(route => route === 'native').length, commands.length - 1);
  assert.deepEqual(await burst(), native);
  assert.equal(children.length, 3);
  client.close();
  await Promise.all(children.map(({ closed }) => closed));
  assert.equal((await run(commands[0])).route, 'native');
  assert.equal(children.length, 4);
});
