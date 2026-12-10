import assert from 'node:assert/strict';
import { mkdir, open, readFile, realpath, writeFile } from 'node:fs/promises';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { withAppScenarios } from './app-fixture.mjs';
import { modes, withMode } from './modes.mjs';
import { cleanEnv } from './profile.mjs';
import { replay } from './run.mjs';

const { values } = parseArgs({ options: {
  git: { type: 'string' }, out: { type: 'string', default: '.scratch/field-replay.json' },
  'linux-delays': { type: 'boolean' },
} });
const linuxDelays = values['linux-delays'];
assert.ok(!linuxDelays || process.platform === 'linux', '--linux-delays requires Linux');
const windows = process.platform === 'win32';
const bundle = fileURLToPath(new URL('../../', import.meta.url));
const git = values.git ? resolve(values.git) : windows ? await windowsGit() : 'git';
const gitName = basename(git);
assert.equal(windows ? gitName.toLowerCase() : gitName, windows ? 'git.exe' : 'git',
  '--git must name the Git executable');
const gitd = await realpath(join(bundle, linuxDelays ? 'sim/gitd' : windows ? 'gitd.exe' : 'gitd'));
const [direct, stdio] = modes([git]).filter(({ id }) => id === 'C0' || id === 'C2');

async function windowsGit() {
  const env = Object.fromEntries(Object.entries(cleanEnv(process.env))
    .filter(([name]) => !/^GIT_/i.test(name)));
  const { code, stdout } = await runGit(['--exec-path'], { env });
  assert.equal(code, 0, 'Git for Windows must be on PATH or supplied via --git');
  return resolve(stdout.toString('utf8').trim(), '..', '..', 'bin', 'git.exe');
}

const report = { gitVersion: '', processScope: linuxDelays ? 'shim images' : 'Node children', rows: [] };
const shim = linuxDelays ? await open(join(bundle, 'sim/libspawn_tax.so')) : undefined;
try {
  await withAppScenarios(git, async ({ name, argv, cwd, env, dir, version }) => {
    report.gitVersion = version;
    const reference = await withMode(direct, { env }, run => replay(argv, cwd, 1, direct, run));
    assert.deepEqual(reference.calls.map(call => call.code),
      argv.map((_, i) => i === 5 ? 128 : i === 16 ? 1 : 0), `${name}: Git reference exit codes`);

    for (const delayMs of linuxDelays ? [0, 300, 1000] : [null]) {
      const log = join(dir, 'starts.log');
      // The loader splits LD_PRELOAD on spaces and colons. A descriptor path
      // also works when the archive lives in a directory with either character.
      const measured = shim ? { ...env, LD_PRELOAD: `/proc/${process.pid}/fd/${shim.fd}`,
        SPAWN_TAX_PROC_MS: String(delayMs), SPAWN_TAX_JITTER_PCT: '0', SPAWN_TAX_LOG: log } : env;
      let helpers = 0;
      const helper = { ...stdio, connect: options => stdio.connect({
        ...options, onLaunch(child) {
          options.onLaunch(child);
          child.once('spawn', () => helpers++);
        },
      }) };

      async function record(mode, phase, run) {
        if (shim) await writeFile(log, '');
        const before = helpers;
        const { ms, calls } = await replay(argv, cwd, 1, mode, run);
        const routes = { spawn: 0, native: 0, fallback: 0 };
        const details = calls.map((call, index) => {
          const expected = reference.calls[index];
          const equal = !call.error && call.code === expected.code &&
            call.stdout.equals(expected.stdout) && call.stderr.equals(expected.stderr);
          if (Object.hasOwn(routes, call.route)) routes[call.route]++;
          return { argv: call.argv, code: call.code, route: call.route, ms: call.ms, equal,
            bypass: mode === helper && call.daemon !== true };
        });
        const helperStarts = helpers - before;
        const directStarts = routes.spawn + routes.fallback + helperStarts;
        const images = shim ? (await readFile(log, 'utf8')).split('\n')
          .filter(line => line.startsWith('P ')).map(line => line.replace(/^P \d+ /, '')) : undefined;
        const processes = images?.length ?? directStarts;
        const mismatches = details.filter(call => !call.equal).length;
        const bypasses = details.filter(call => call.bypass).length;
        const processError = helperStarts !== (phase === 'cold' ? 1 : 0) ||
          (images && (processes < directStarts || images.filter(path => path === gitd).length !== helperStarts));
        if (mismatches || bypasses || processError) {
          process.exitCode = 1;
          for (const call of details) delete call.ms;
        }
        report.rows.push({ scenario: name, delayMs, phase, ms: mismatches || bypasses || processError ? null : ms,
          processes, helperStarts, routes, mismatches, bypasses, processError: Boolean(processError), calls: details });
      }

      await withMode(direct, { env: measured }, run => record(direct, 'git spawn', run));
      await withMode(helper, { env: measured, gitd, maxConnections: 1 }, async run => {
        await record(helper, 'cold', run);
        await record(helper, 'warm', run);
      });
    }
  });
} finally {
  await shim?.close();
}

const lines = [
  `${report.gitVersion} | Process counts: ${report.processScope}. Times in ms.`, '',
  '| Scenario | Delay (ms) | Phase | Time | Processes | Spawn | Native | Fallback | Mismatch | IPC bypass | Count error |',
  '| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |',
];
for (const row of report.rows) {
  const { scenario, delayMs, phase, ms, processes, routes, mismatches, bypasses, processError } = row;
  lines.push(`| ${[scenario, delayMs ?? '—', phase, ms?.toFixed(2) ?? '—', processes,
    routes.spawn, routes.native, routes.fallback, mismatches, bypasses, Number(processError)].join(' | ')} |`);
}
await mkdir(dirname(resolve(values.out)), { recursive: true });
await writeFile(values.out, JSON.stringify(report, null, 2) + '\n');
process.stdout.write(lines.join('\n') + '\n');
