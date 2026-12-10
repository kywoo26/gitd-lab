import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { isAbsolute } from 'node:path';

export async function connectStdio({ env, gitd, onLaunch }) {
  if (!gitd) return;
  if (!isAbsolute(gitd)) throw new Error('GITD_EXE must be an absolute path');
  const child = spawn(gitd, ['--stdio'], {
    env, stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true,
  });
  child.stdin.on('error', () => {}); // The request write callback receives write errors.
  onLaunch?.(child);
  try {
    await once(child, 'spawn');
  } catch {
    return;
  }
  return { readable: child.stdout, writable: child.stdin, close: () => child.stdin.end() };
}
