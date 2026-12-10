import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { lstat } from 'node:fs/promises';
import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { isAbsolute, join, normalize } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

export function socketPath(env) {
  return env.GITD_SOCKET || (process.platform === 'win32'
    ? `\\\\.\\pipe\\gitd-${env.USERDOMAIN ?? ''}-${env.USERNAME ?? ''}`
    : join(env.XDG_RUNTIME_DIR || join(env.HOME ?? homedir(), '.cache', 'gitd'), 'gitd.sock'));
}

// Concurrent connections to one endpoint share the in-progress launch.
const starting = new Set();

export async function connectSocket({ env, gitd, onLaunch }) {
  // node:net provides no way to authenticate a named pipe server.
  if (process.platform === 'win32') return;
  if (gitd && !isAbsolute(gitd)) throw new Error('GITD_EXE must be an absolute path');
  const path = socketPath(env);
  if (!isAbsolute(path) || normalize(path) !== path) return;
  if (process.platform === 'linux' && Buffer.byteLength(path) > 107) return;
  const budget = AbortSignal.timeout(10_000);
  let attemptedLaunch = false;
  let started = false;
  try {
    while (!budget.aborted) {
      let socket;
      try {
        if (!await ownedSocket(path)) return;
        if (budget.aborted) return;
        socket = createConnection(path);
        socket.on('error', () => {}); // The connect waiter or response reader receives the error.
        await once(socket, 'connect', { signal: budget });
        return { readable: socket, writable: socket, close: () => socket.destroy() };
      } catch (error) {
        socket?.unref();
        socket?.destroy();
        if (!socket && error.code !== 'ENOENT') break;
        if (budget.aborted) break;
        if (!attemptedLaunch && gitd && error.code !== 'EBUSY') {
          attemptedLaunch = true;
          if (!starting.has(path)) {
            started = true;
            starting.add(path);
            const child = spawn(gitd, [], {
              cwd: '/',
              env: { ...env, GITD_SOCKET: path },
              detached: true, stdio: 'ignore',
            });
            child.on('error', () => {}); // Another client may still start a daemon.
            onLaunch?.(child);
            child.unref();
          }
        } else if (!attemptedLaunch && error.code !== 'EBUSY') {
          break;
        }
        await delay(10, undefined, { signal: budget }).catch(() => {});
      }
    }
  } finally {
    if (started) starting.delete(path);
  }
}

// Walk top-down so an untrusted user cannot replace a checked component.
// A root-owned sticky ancestor (such as /tmp) protects its owned children.
async function ownedSocket(path) {
  const uid = process.geteuid();
  const components = path.slice(1).split('/');
  const endpoint = components.pop();
  let dir = '/';
  for (let i = 0; i <= components.length; i++) {
    const stat = await lstat(dir);
    const parent = i === components.length;
    if (!stat.isDirectory() || (stat.uid !== uid && (parent || stat.uid !== 0))) return false;
    const stickyAncestor = !parent && stat.uid === 0 && (stat.mode & 0o1000) !== 0;
    if ((stat.mode & 0o022) !== 0 && !stickyAncestor) return false;
    if (!parent) dir = join(dir, components[i]);
  }
  const stat = await lstat(join(dir, endpoint));
  return stat.isSocket() && stat.uid === uid && (stat.mode & 0o022) === 0;
}
