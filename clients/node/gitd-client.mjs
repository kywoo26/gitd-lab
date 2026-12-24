import { spawn } from 'node:child_process';
import { realpath } from 'node:fs/promises';
import { constants } from 'node:os';
import { isAbsolute, resolve } from 'node:path';
import { connectionPool } from './connection-pool.mjs';
import { MAX_BYTES } from './frames.mjs';
import { connectSocket } from './socket.mjs';

export function runGit(argv, { cwd, env, git = 'git', input } = {}) {
  return new Promise((resolveResult, reject) => {
    const child = spawn(git, argv, { cwd, env, windowsHide: true,
      stdio: [input === undefined ? 'ignore' : 'pipe', 'pipe', 'pipe'] });
    const stdout = [], stderr = [];
    child.stdout.on('data', bytes => stdout.push(bytes));
    child.stderr.on('data', bytes => stderr.push(bytes));
    child.on('error', reject);
    child.on('close', (code, signal) => resolveResult({
      stdout: Buffer.concat(stdout), stderr: Buffer.concat(stderr),
      code: code ?? 128 + constants.signals[signal], route: 'git',
    }));
    child.stdin?.on('error', error => { if (error.code !== 'EPIPE') reject(error); });
    child.stdin?.end(input);
  });
}

const repoEnv = /^GIT_(?:DIR|WORK_TREE|INDEX_FILE|OBJECT_DIRECTORY|ALTERNATE_OBJECT_DIRECTORIES|COMMON_DIR|NAMESPACE|CEILING_DIRECTORIES)$/i;
// PROTOCOL.md section 3: the variables sent as `env`. Windows names ignore case.
const comparedEnv = /^(?:HOME|XDG_CONFIG_HOME|USERPROFILE|HOMEDRIVE|HOMEPATH|TZ|LANG|LANGUAGE|GIT_.*|LC_.*)$/s;

export function compared(env) {
  const vars = {};
  for (const [name, value] of Object.entries(env)) {
    const key = process.platform === 'win32' ? name.toUpperCase() : name;
    if (value !== undefined && comparedEnv.test(key)) vars[key] = value;
  }
  return vars;
}

// close() releases idle connections and lets already queued exchanges finish.
// A subsequent run can open fresh connections.
export function createClient({ env = process.env, git = 'git', gitd = env.GITD_EXE,
  connect = connectSocket, maxConnections = 4 } = {}) {
  if (!Number.isSafeInteger(maxConnections) || maxConnections < 1) {
    throw new RangeError('maxConnections must be a positive integer');
  }
  const pool = connectionPool(() => connect({ env, gitd }), maxConnections);
  return { close: pool.close, async run(argv, { cwd = process.cwd(), input } = {}) {
    const generation = pool.generation;
    const fallback = async (daemon = false) => ({
      ...await runGit(argv, { cwd, env, git, input }), route: 'fallback', daemon,
    });
    // A git of the caller's choosing is run as it is: the daemon answers as git does.
    if (git !== 'git' ||
        Object.entries(env).some(([k, v]) => k.toUpperCase() === 'GITD_DISABLE' && v === '1') ||
        Object.keys(env).some(k => repoEnv.test(k)) || input !== undefined ||
        argv.includes('--stdin') || ![cwd, ...argv].every(value => value.isWellFormed())) {
      return fallback();
    }
    const vars = compared(env);
    if (!Object.entries(vars).every(pair => pair.every(text => text.isWellFormed()))) {
      return fallback();
    }
    const dir = await directory(cwd);
    if (dir === undefined) return fallback();
    if (env.PWD !== undefined && await anotherName(env.PWD, dir)) {
      if (!env.PWD.isWellFormed()) return fallback();
      vars.PWD = env.PWD;
    }
    const request = JSON.stringify({ v: 2, cwd: dir, argv, env: vars }) + '\n';
    if (Buffer.byteLength(request) > MAX_BYTES) return fallback();
    const result = await pool.request(request, generation);
    return !result || result.fallback ? fallback(Boolean(result)) : result;
  } };
}

// The directory git would run in, as the OS resolves `cwd`: on POSIX a
// symbolic link is followed before `..`, so `link/..` is the link target's
// parent; Windows takes `..` by the name. `undefined` if it cannot be
// resolved, or if its bytes are not UTF-8 (a default decoding would put
// U+FFFD in place of a byte and name another directory); git then runs.
async function directory(cwd) {
  if (process.platform === 'win32') return resolve(cwd);
  try {
    const dir = await realpath(cwd, { encoding: 'buffer' });
    return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(dir);
  } catch {
    return undefined;
  }
}

// Whether `pwd` is another name of `dir`, a real path, or of a directory above
// it. git matches `includeIf "gitdir:…"` with that name too (PROTOCOL.md
// section 3), except on Windows. Most callers' `PWD` is part of `dir` as it
// is, which costs no system call.
async function anotherName(pwd, dir) {
  const within = parent => dir === parent || dir.startsWith(parent === '/' ? '/' : `${parent}/`);
  if (process.platform === 'win32' || within(pwd)) return false;
  try {
    const real = await realpath(isAbsolute(pwd) ? pwd : `${dir}/${pwd}`);
    return real !== pwd && within(real);
  } catch {
    return false;
  }
}
