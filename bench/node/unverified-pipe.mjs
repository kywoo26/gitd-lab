import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { createConnection } from 'node:net';
import { dirname, isAbsolute } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

// This transport belongs to the replay benchmark. Production socket clients
// never open a Windows pipe. Use a fresh local name for each benchmark session.
export async function connectUnverifiedPipe({ env, gitd, onLaunch, unsafeBenchUnverifiedPipe }) {
  if (process.platform !== 'win32' || unsafeBenchUnverifiedPipe !== true) return;
  if (!gitd || !isAbsolute(gitd)) throw new Error('C1u requires an absolute GITD_EXE path');
  const path = `\\\\.\\pipe\\gitd-replay-${randomUUID()}`;
  const budget = AbortSignal.timeout(10_000);
  const child = spawn(gitd, [], {
    cwd: dirname(gitd), env: { ...env, GITD_SOCKET: path },
    stdio: 'ignore', windowsHide: true,
  });
  onLaunch(child);
  await once(child, 'spawn');
  while (!budget.aborted && child.exitCode === null) {
    const socket = createConnection(path);
    socket.on('error', () => {}); // The connect waiter or response reader handles it.
    try {
      await once(socket, 'connect', { signal: budget });
      return { readable: socket, writable: socket, close: () => socket.destroy() };
    } catch (error) {
      socket.destroy();
      if (!['ENOENT', 'EBUSY'].includes(error.code) || budget.aborted) return;
      await delay(10, undefined, { signal: budget }).catch(() => {});
    }
  }
}
