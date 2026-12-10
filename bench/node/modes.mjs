import { appendFile, mkdir, mkdtemp, rm, stat } from 'node:fs/promises';
import { basename, delimiter, dirname, resolve } from 'node:path';
import { createClient, runGit } from '../../clients/node/gitd-client.mjs';
import { connectSocket } from '../../clients/node/socket.mjs';
import { connectStdio } from '../../clients/node/stdio.mjs';
import { connectUnverifiedPipe } from './unverified-pipe.mjs';
import { snapshotDaemon } from './profile.mjs';

export function modes(gits, { allowUnverifiedPipe = false } = {}) {
  return [
    ...gits.map((git, i) => ({
      id: i === 0 ? 'C0' : i === 1 ? 'C0w' : `C0w${i}`, git,
    })),
    ...(process.platform !== 'win32' ? [
      { id: 'C1', git: gits[0], connect: connectSocket },
    ] : allowUnverifiedPipe ? [
      { id: 'C1u', git: gits[0], connect: connectUnverifiedPipe },
    ] : []),
    { id: 'C2', git: gits[0], connect: connectStdio },
  ];
}

export async function withMode(mode, options, replay) {
  await mode.prepare?.();
  return auditMode(mode, options.env, () => measureMode(mode, options, replay));
}

export async function auditMode(mode, env, run) {
  const audit = env.GITD_BENCH_MODE_LOG;
  if (!audit) return run();
  const size = async () => env.SPAWN_TAX_LOG
    ? await stat(env.SPAWN_TAX_LOG).then(info => info.size, error => {
        if (error.code !== 'ENOENT') throw error;
        return 0;
      }) : 0;
  const from = await size();
  const start = Date.now();
  try {
    return await run();
  } finally {
    const end = Date.now();
    await appendFile(audit, JSON.stringify({
      mode: mode.id, subject: mode.subject, pid: process.pid, start, end, from, to: await size(),
    }) + '\n');
  }
}

async function measureMode({ git, connect }, { gitd, env, profile, maxConnections }, replay) {
  if (!connect) return replay((args, cwd, input) => runGit(args, { cwd, env, git, input }));

  // The client runs a git other than `git` itself and never sends it to the
  // daemon; so `git` is found first in PATH instead, by the fallback, the
  // daemon and the helper alike.
  env = gitFirst(env, git);
  const socket = connect === connectSocket;
  let endpoint, client;
  const children = [];
  function onLaunch(child) {
    const closed = new Promise(done => child.once('close', done));
    children.push({ child, closed });
  }
  try {
    if (socket) {
      await mkdir('.scratch', { recursive: true });
      endpoint = await mkdtemp(resolve('.scratch/n-'));
      env = { ...env, GITD_IDLE_MS: profile ? '2400000' : '10000', GITD_SOCKET: resolve(endpoint, 's') };
    }
    const unsafeBenchUnverifiedPipe = connect === connectUnverifiedPipe;
    // The bench-only pipe transport launches a private daemon for each
    // connection. Keep its existing single-daemon comparison.
    client = createClient({ env, gitd, maxConnections: unsafeBenchUnverifiedPipe ? 1 : maxConnections,
      connect: options => connect({ ...options, onLaunch, unsafeBenchUnverifiedPipe }) });
    return await replay((args, cwd, input) => client.run(args, { cwd, input }));
  } finally {
    client?.close();
    try {
      for (const { child, closed } of children) {
        child.ref();
        try {
          if (socket && profile) await snapshotDaemon(child, env.SPAWN_TAX_LOG);
        } finally {
          if (connect !== connectStdio) child.kill();
          await closed;
        }
      }
    } finally {
      if (endpoint) await rm(endpoint, { recursive: true, force: true });
    }
  }
}

export function gitFirst(env, git) {
  if (basename(git) === git) return env;
  const key = Object.keys(env).find(name => name.toUpperCase() === 'PATH') ?? 'PATH';
  return { ...env, [key]: [dirname(git), env[key]].filter(Boolean).join(delimiter) };
}
