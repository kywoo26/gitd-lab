// Windows only. The runner must put the real Git for Windows executable first in PATH.
import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { createConnection } from 'node:net';
import { dirname, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';
import { createClient, runGit } from '../../clients/node/gitd-client.mjs';

const exec = promisify(execFile);
const gitc = resolve('target/release/gitc.exe');
const gitd = resolve('target/release/gitd.exe');
const rustProbe = resolve('target/release/examples/pipe-latency.exe');
const argv = ['--version'];
const cwd = process.cwd();
const baseEnv = { ...process.env, GITC_FORCE_DAEMON: '1', GITD_IDLE_MS: '10000' };
const samples = 40;
const expected = await runGit(argv, { env: baseEnv });
assert.equal(expected.code, 0);

function describe(values) {
  values.sort((a, b) => a - b);
  if (!values.length) return '—';
  return [values[Math.floor(values.length / 2)], values[Math.floor(values.length * 0.95)]]
    .map(value => value.toFixed(3)).join('/');
}

function diagnostics(stderr, skip = 0) {
  const opens = [...stderr.matchAll(/^pipe-open ([\d.]+) (\d+)\r?$/gm)].slice(skip);
  const checks = [...stderr.matchAll(/^pipe-check ([\d.]+)\r?$/gm)].slice(skip);
  console.log(`  open p50/p95 ${describe(opens.map(m => Number(m[1])))} ms, busy retries ${opens.reduce((sum, m) => sum + Number(m[2]), 0)}, identity p50/p95 ${describe(checks.map(m => Number(m[1])))} ms`);
  const calls = [...stderr.matchAll(/^pipe-gitc ([\d.]+) ([\d.]+) ([\d.]+)\r?$/gm)];
  if (calls.length) {
    const stage = n => describe(calls.map(m => Number(m[n])));
    console.log(`  gitc connect p50/p95 ${stage(1)} ms, round trip ${stage(2)} ms, close ${stage(3)} ms`);
  }
  return stderr.replace(/^pipe-(?:open|check|gitc) [^\r\n]*\r?\n/gm, '');
}

for (const mode of ['attached', 'detached', 'gitc-launch']) {
  const path = `\\\\.\\pipe\\gitd-latency-${randomUUID()}`;
  const env = { ...baseEnv, GITD_SOCKET: path };
  const gitcRun = () => exec(gitc, argv, { env, windowsHide: true });
  const daemon = mode === 'gitc-launch' ? null : spawn(gitd, [], {
    cwd: dirname(gitd), env, windowsHide: true, stdio: 'ignore', detached: mode === 'detached',
  });
  const closed = daemon && once(daemon, 'close');
  let ready = false, nodeBusy = 0;
  const connectTimes = [], closeTimes = [];
  let closeDone;
  // This custom connection is only for this benchmark's freshly launched daemon.
  const client = createClient({ env, async connect() {
    const start = performance.now();
    const budget = AbortSignal.timeout(10000);
    while (true) {
      const socket = createConnection(path);
      socket.on('error', () => {});
      try {
        await once(socket, 'connect', { signal: budget });
        if (ready) connectTimes.push(performance.now() - start);
        return { readable: socket, writable: socket, close() {
          const start = performance.now();
          closeDone = new Promise(done => socket.once('close', () => {
            if (ready) closeTimes.push(performance.now() - start);
            done();
          }));
          socket.destroy();
        } };
      } catch (error) {
        socket.destroy();
        if (ready && error.code === 'EBUSY') nodeBusy++;
        if (budget.aborted || !['ENOENT', 'EBUSY'].includes(error.code)) throw error;
        await delay(2);
      }
    }
  } });
  function verify(result) {
    assert.equal(result.code, expected.code);
    assert.deepEqual(result.stdout, expected.stdout);
    assert.deepEqual(result.stderr, expected.stderr);
    assert.equal(result.route, 'git');
  }
  try {
    if (daemon) await once(daemon, 'spawn');
    else await gitcRun();
    verify(await client.run(argv, { cwd }));
    client.close();
    await closeDone;
    ready = true;
    console.log(`=== ${mode}, ${samples} calls per case ===`);
    const gitcMs = [];
    let stderr = '';
    for (let i = 0; i < samples; i++) {
      const start = performance.now();
      const result = await gitcRun();
      gitcMs.push(performance.now() - start);
      assert.equal(result.stdout, expected.stdout.toString());
      stderr += result.stderr;
    }
    console.log(`gitc process p50/p95 ${describe(gitcMs)} ms`);
    assert.equal(diagnostics(stderr), expected.stderr.toString().repeat(samples));
    for (const reuse of ['fresh', 'reuse']) {
      const result = await exec(rustProbe, [reuse], { env, windowsHide: true });
      console.log(result.stdout.trim());
      assert.equal(diagnostics(result.stderr, reuse === 'fresh' ? 1 : 0), '');
    }
    for (const reuse of [false, true]) {
      const times = [];
      nodeBusy = 0;
      connectTimes.length = 0;
      closeTimes.length = 0;
      for (let i = 0; i < samples + Number(reuse); i++) {
        const connectionsBefore = connectTimes.length;
        const start = performance.now();
        const result = await client.run(argv, { cwd });
        const elapsed = performance.now() - start;
        const connect = connectTimes[connectionsBefore] ?? 0;
        if (!reuse || i > 0) times.push(elapsed - connect);
        verify(result);
        if (!reuse) {
          client.close();
          await closeDone;
        }
      }
      client.close();
      await closeDone;
      console.log(`Node reuse=${reuse}: round trip p50/p95 ${describe(times)} ms, connect p50/p95 ${describe(connectTimes)} ms, close p50/p95 ${describe(closeTimes)} ms, EBUSY ${nodeBusy}`);
    }
  } finally {
    client.close();
    daemon?.kill();
    await closed;
  }
}
