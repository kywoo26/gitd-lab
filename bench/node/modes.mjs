import { mkdir, mkdtemp, rm } from 'node:fs/promises';
import { resolve } from 'node:path';
import { createClient, runGit } from '../../clients/node/gitd-client.mjs';
import { connectSocket } from '../../clients/node/socket.mjs';
import { connectStdio } from '../../clients/node/stdio.mjs';
import { connectUnverifiedPipe } from './unverified-pipe.mjs';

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

export async function withMode({ git, connect }, { gitd, env }, replay) {
  if (!connect) return replay((args, cwd) => runGit(args, { cwd, env, git }));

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
      env = { ...env, GITD_IDLE_MS: '10000', GITD_SOCKET: resolve(endpoint, 's') };
    }
    const unsafeBenchUnverifiedPipe = connect === connectUnverifiedPipe;
    client = createClient({ env, gitd, git,
      connect: options => connect({ ...options, onLaunch, unsafeBenchUnverifiedPipe }) });
    return await replay((args, cwd) => client.run(args, { cwd }));
  } finally {
    client?.close();
    for (const { child, closed } of children) {
      child.ref();
      if (connect !== connectStdio) child.kill();
      await closed;
    }
    if (endpoint) await rm(endpoint, { recursive: true, force: true });
  }
}
