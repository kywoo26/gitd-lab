import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { connectUnverifiedPipe } from './unverified-pipe.mjs';
import { responseReader } from '../../clients/node/frames.mjs';

const cwd = mkdtempSync(resolve('.scratch/pipe-bench-'));
const children = [], connections = [];
const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8' });
try {
  git('init', '-q');
  for (const exe of process.argv.slice(2)) {
    const conn = await connectUnverifiedPipe({
      env: { ...process.env, GITD_RUN_GIT: '1' },
      gitd: resolve(exe), unsafeBenchUnverifiedPipe: true,
      onLaunch: child => children.push(child),
    });
    assert.ok(conn, exe);
    connections.push({ conn, read: responseReader(conn.readable) });
  }
  assert.equal(connections.length, 2);
  console.log('| Payload | main p50 (ms) | PR p50 (ms) | main p95 (ms) | PR p95 (ms) |');
  console.log('| --- | ---: | ---: | ---: | ---: |');
  for (const kiB of [8, 64, 1024]) {
    const payload = Buffer.alloc(kiB * 1024, 65);
    writeFileSync(resolve(cwd, 'blob'), payload);
    const oid = git('hash-object', '-w', '--no-filters', 'blob').trim();
    const request = JSON.stringify({ v: 2, cwd, argv: ['cat-file', 'blob', oid] }) + '\n';
    const times = [[], []];
    for (let trial = -20; trial < 120; trial++) {
      for (const i of trial % 2 === 0 ? [0, 1] : [1, 0]) {
        const { conn, read } = connections[i];
        const start = performance.now();
        await new Promise((ok, fail) => conn.writable.write(request, e => e ? fail(e) : ok()));
        const result = await read();
        const ms = performance.now() - start;
        assert.equal(result.route, 'git');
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
} finally {
  for (const { conn } of connections) conn.close();
  for (const child of children) child.kill();
  rmSync(cwd, { recursive: true, force: true });
}
