import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { dirname, isAbsolute, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

export function socketPath(env) {
  return env.GITD_SOCKET || (process.platform === 'win32'
    ? `\\\\.\\pipe\\gitd-${env.USERDOMAIN ?? ''}-${env.USERNAME ?? ''}`
    : join(env.XDG_RUNTIME_DIR || join(env.HOME ?? homedir(), '.cache', 'gitd'), 'gitd.sock'));
}

export async function connectSocket({ env, gitd, onLaunch }) {
  if (gitd && !isAbsolute(gitd)) throw new Error('GITD_EXE must be an absolute path');
  const path = socketPath(env);
  if (process.platform === 'linux' && Buffer.byteLength(path) > 107) return;
  const budget = AbortSignal.timeout(10_000);
  let attemptedLaunch = false;
  while (!budget.aborted) {
    const socket = createConnection(path);
    socket.on('error', () => {}); // The connect waiter or response reader receives the error.
    try {
      await once(socket, 'connect', { signal: budget });
      return { readable: socket, writable: socket, close: () => socket.destroy() };
    } catch (error) {
      socket.unref();
      socket.destroy();
      if (budget.aborted) break;
      if (!attemptedLaunch && gitd && error.code !== 'EBUSY') {
        attemptedLaunch = true;
        const child = spawn(gitd, [], {
          cwd: process.platform === 'win32' ? dirname(gitd) : '/',
          env: { ...env, GITD_SOCKET: path },
          detached: true, stdio: 'ignore', windowsHide: true,
        });
        child.on('error', () => {}); // Another client may still start a daemon.
        onLaunch?.(child);
        child.unref();
      } else if (!attemptedLaunch && error.code !== 'EBUSY') {
        break;
      }
      await delay(10, undefined, { signal: budget }).catch(() => {});
    }
  }
}
