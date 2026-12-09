import { spawn } from 'node:child_process';
import { constants } from 'node:os';
import { resolve } from 'node:path';
import { MAX_BYTES, responseReader } from './frames.mjs';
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

// Call run sequentially within a burst, then close to release its connection.
export function createClient({ env = process.env, git = 'git', gitd = env.GITD_EXE,
  connect = connectSocket } = {}) {
  let connection, read, busy = false;
  function close() {
    connection?.close();
    connection = undefined;
  }
  return { close, async run(argv, { cwd = process.cwd(), input } = {}) {
    if (busy) throw new Error('gitd requests on one client must be sequential');
    busy = true;
    const fallback = async (daemon = false) => ({
      ...await runGit(argv, { cwd, env, git, input }), route: 'fallback', daemon,
    });
    try {
      if (Object.entries(env).some(([k, v]) => k.toUpperCase() === 'GITD_DISABLE' && v === '1') ||
          Object.keys(env).some(k => repoEnv.test(k)) || input !== undefined ||
          argv.includes('--stdin') || ![cwd, ...argv].every(value => value.isWellFormed())) {
        return await fallback();
      }
      const vars = compared(env);
      if (!Object.entries(vars).every(pair => pair.every(text => text.isWellFormed()))) {
        return await fallback();
      }
      const request = JSON.stringify({ v: 1, cwd: resolve(cwd), argv, env: vars }) + '\n';
      if (Buffer.byteLength(request) > MAX_BYTES) return await fallback();
      if (!connection) {
        connection = await connect({ env, gitd });
        if (!connection) return await fallback();
        read = responseReader(connection.readable);
      }
      await new Promise((ok, fail) => connection.writable.write(request, error => error ? fail(error) : ok()));
      const result = await read();
      if (result.close) close();
      return result.fallback ? await fallback(true) : result;
    } catch (error) {
      close();
      throw error;
    } finally {
      busy = false;
    }
  } };
}
