import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { basename, dirname, extname, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';

const exec = promisify(execFile);

export function cleanEnv(env) {
  return Object.fromEntries(Object.entries(env).filter(([key]) =>
    key !== 'LD_PRELOAD' && key !== 'LD_AUDIT' && !key.startsWith('SPAWN_TAX_')));
}

export async function withAgent(profile, preload, gitd, env, run) {
  const exe = resolve(dirname(gitd), 'spawn-tax-agent');
  const clean = cleanEnv(env);
  await mkdir('.scratch', { recursive: true });
  const dir = await mkdtemp(resolve('.scratch/ag-'));
  const socket = resolve(dir, 'a'), log = resolve(dir, 'agent.jsonl'), shim = resolve(dir, 'shim.log');
  let child, closed;
  try {
    child = spawn(exe, [socket, resolve(profile), log], { env: clean, stdio: ['ignore', 'pipe', 'inherit'] });
    closed = new Promise(done => child.once('close', done));
    const lines = createInterface({ input: child.stdout });
    try {
      const ready = await Promise.race([
        once(lines, 'line', { signal: AbortSignal.timeout(10_000) }).then(([line]) => line),
        once(child, 'exit').then(() => ''),
      ]);
      if (ready !== `ready ${socket}`) throw new Error('spawn-tax-agent failed before ready');
    } finally {
      lines.close();
    }
    const result = await run({
      ...clean, LD_PRELOAD: preload, SPAWN_TAX_AGENT: socket, SPAWN_TAX_LOG: shim,
    });
    await exec(exe, ['--flush', socket], { env: clean });
    if (await closed !== 0) throw new Error('spawn-tax-agent failed during FLUSH');
    const summary = JSON.parse((await readFile(log, 'utf8')).trimEnd().split('\n').at(-1));
    const counters = (await readFile(shim, 'utf8').catch(error => {
      if (error.code === 'ENOENT') return '';
      throw error;
    })).trimEnd().split('\n');
    const images = counters.filter(line => line.startsWith('P '))
      .map(line => basename(line.replace(/^P \d+ /, '')));
    const starts = images.length;
    const started = Object.create(null);
    for (const image of images) started[image] = (started[image] ?? 0) + 1;
    const counts = { open: 0, stat: 0, agent_unavailable: 0 };
    for (const line of counters.filter(line => line.startsWith('O '))) {
      const fields = line.split(' ');
      if (fields.length !== 11 || fields.slice(2).some(field => !/^\d+$/.test(field))) {
        throw new Error('invalid v2 counters');
      }
      counts.open += Number(fields[2]);
      counts.stat += Number(fields[3]);
      counts.agent_unavailable += Number(fields[10]);
    }
    const missing = Math.max(0, starts - (summary.counts_by_kind.PROC_START?.requests ?? 0));
    return { ...result, agent: {
      profile: basename(profile, extname(profile)), summary, started, ...counts,
      missing_proc_start: missing, valid: starts > 0 && counts.agent_unavailable === 0 && missing === 0,
    } };
  } finally {
    child?.kill();
    await closed;
    await rm(dir, { recursive: true, force: true });
  }
}

// The shared daemon can idle while Node is waiting for an expensive fallback.
export async function snapshotDaemon(child, log) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  if (!child.kill('SIGUSR1')) return;
  const deadline = performance.now() + 5000;
  while (performance.now() < deadline) {
    const counters = await readFile(log, 'utf8');
    if (counters.split('\n').some(line => line.startsWith(`O ${child.pid} `))) return;
    await delay(10);
  }
  throw new Error('missing shim counters for the Node daemon');
}
