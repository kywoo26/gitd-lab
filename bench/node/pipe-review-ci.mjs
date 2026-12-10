import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { connectUnverifiedPipe } from './unverified-pipe.mjs';
import { compared } from '../../clients/node/gitd-client.mjs';
import { responseReader } from '../../clients/node/frames.mjs';

const cwd = mkdtempSync(resolve('.scratch/pipe-bench-'));
const children = [], connections = [];
const env = Object.fromEntries(Object.entries(process.env)
  .filter(([name]) => !/^(git_|gitd_)/i.test(name)));
Object.assign(env, { HOME: cwd, XDG_CONFIG_HOME: cwd, GIT_CONFIG_NOSYSTEM: '1', GITD_RUN_GIT: '1' });
const git = (...args) => execFileSync('git', args, { cwd, env, encoding: 'utf8' });
try {
  git('init', '-q');
  for (const exe of process.argv.slice(2)) {
    const conn = await connectUnverifiedPipe({
      env,
      gitd: resolve(exe), unsafeBenchUnverifiedPipe: true,
      onLaunch: child => children.push(child),
    });
    assert.ok(conn, exe);
    connections.push({ conn, read: responseReader(conn.readable) });
  }
  assert.equal(connections.length, 2);
  const config = resolve(cwd, '.git/config');
  const original = readFileSync(config);
  for (const route of ['native', 'git']) {
    writeFileSync(config, original);
    console.log(`Route: ${route}`);
    console.log('| Payload | main p50 (ms) | PR p50 (ms) | main p95 (ms) | PR p95 (ms) |');
    console.log('| --- | ---: | ---: | ---: | ---: |');
    for (const kiB of [8, 64, 1024]) {
      const payload = Buffer.alloc(kiB * 1024, 65);
      let argv;
      if (route === 'native') {
        payload[payload.length - 1] = 10;
        writeFileSync(config, Buffer.concat([original, Buffer.from('\n[review]\n payload = '), payload]));
        argv = ['config', '--get', 'review.payload'];
      } else {
        writeFileSync(resolve(cwd, 'blob'), payload);
        const oid = git('hash-object', '-w', '--no-filters', 'blob').trim();
        argv = ['cat-file', 'blob', oid];
      }
      assert.ok(Buffer.from(git(...argv)).equals(payload));
      const request = JSON.stringify({ v: 2, cwd, argv, env: compared(env) }) + '\n';
      const times = [[], []];
      for (let trial = -20; trial < 240; trial++) {
        for (const i of trial % 2 === 0 ? [0, 1] : [1, 0]) {
          const { conn, read } = connections[i];
          const start = performance.now();
          await new Promise((ok, fail) => conn.writable.write(request, e => e ? fail(e) : ok()));
          const result = await read();
          const ms = performance.now() - start;
          assert.equal(result.route, route);
          assert.equal(result.code, 0);
          assert.equal(result.stderr.length, 0);
          assert.ok(result.stdout.equals(payload));
          if (trial >= 0) times[i].push(ms);
        }
      }
      for (const samples of times) samples.sort((a, b) => a - b);
      const quantile = p => times.map(samples => samples[Math.ceil(samples.length * p) - 1].toFixed(3));
      console.log(`| ${kiB} KiB | ${[...quantile(.5), ...quantile(.95)].join(' | ')} |`);
    }
  }
} finally {
  for (const { conn } of connections) conn.close();
  for (const child of children) child.kill();
  rmSync(cwd, { recursive: true, force: true });
}
