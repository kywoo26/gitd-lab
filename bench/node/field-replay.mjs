import assert from 'node:assert/strict';
import { mkdir, open, readFile, realpath, writeFile } from 'node:fs/promises';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { withAppScenarios } from './app-fixture.mjs';
import { modes, withMode } from './modes.mjs';
import { cleanEnv, snapshotDaemon } from './profile.mjs';
import { replay } from './run.mjs';

const { values } = parseArgs({ options: {
  git: { type: 'string' }, out: { type: 'string', default: '.scratch/field-replay.json' },
  'linux-delays': { type: 'boolean' }, 'status-io': { type: 'boolean' }, 'sim-dir': { type: 'string' },
} });
const linuxDelays = values['linux-delays'];
assert.ok(!linuxDelays || process.platform === 'linux', '--linux-delays requires Linux');
assert.ok(!(values['status-io'] || values['sim-dir']) || linuxDelays,
  '--status-io and --sim-dir require --linux-delays');
const windows = process.platform === 'win32';
const bundle = fileURLToPath(new URL('../../', import.meta.url));
const git = values.git ? resolve(values.git) : windows ? await windowsGit() : 'git';
const gitName = basename(git);
assert.equal(windows ? gitName.toLowerCase() : gitName, windows ? 'git.exe' : 'git',
  '--git must name the Git executable');
const sim = values['sim-dir'] ? resolve(values['sim-dir']) : join(bundle, 'sim');
const gitd = await realpath(linuxDelays ? join(sim, 'gitd') : join(bundle, windows ? 'gitd.exe' : 'gitd'));
const [direct, stdio] = modes([git]).filter(({ id }) => id === 'C0' || id === 'C2');

async function windowsGit() {
  const env = Object.fromEntries(Object.entries(cleanEnv(process.env))
    .filter(([name]) => !/^GIT_/i.test(name)));
  const { code, stdout } = await runGit(['--exec-path'], { env });
  assert.equal(code, 0, 'Git for Windows must be on PATH or supplied via --git');
  return resolve(stdout.toString('utf8').trim(), '..', '..', 'bin', 'git.exe');
}

function equal(call, expected) {
  return !call.error && call.code === expected.code &&
    call.stdout.equals(expected.stdout) && call.stderr.equals(expected.stderr);
}

function starts(log) {
  return [...log.matchAll(/^P (\d+) (.+)$/gm)].map(([, pid, path]) => ({ pid: Number(pid), path }));
}

function ioCounts(log, pid) {
  const matches = [...log.matchAll(/^O (\d+) (\d+) (\d+)$/gm)]
    .filter(([, id]) => Number(id) === pid);
  if (matches.length !== 1) return null;
  const [[, , open, stat]] = matches;
  return { open: Number(open), stat: Number(stat) };
}

const report = { gitVersion: '', processScope: linuxDelays ? 'shim images' : 'Node children', rows: [] };
if (values['status-io']) report.status = [];
const shim = linuxDelays ? await open(join(sim, 'libspawn_tax.so')) : undefined;
function shimEnv(env, log, delayMs, openUs = 0, statUs = 0) {
  // The loader splits LD_PRELOAD on spaces and colons.
  return { ...env, LD_PRELOAD: `/proc/${process.pid}/fd/${shim.fd}`,
    SPAWN_TAX_PROC_MS: String(delayMs), SPAWN_TAX_JITTER_PCT: '0', SPAWN_TAX_LOG: log,
    SPAWN_TAX_OPEN_US: String(openUs), SPAWN_TAX_STAT_US: String(statUs) };
}

async function measureStatus({ name, cwd, calls, env, log }) {
  for (const expected of calls.filter(call => call.argv[0] === 'status')) {
    for (const [openUs, statUs] of [[0, 0], [1000, 100]]) {
      const measured = shimEnv(env, log, 0, openUs, statUs);
      await writeFile(log, '');
      await withMode(direct, { env: measured }, async run => {
        const result = await replay([expected.argv], cwd, 1, direct, run);
        const raw = await readFile(log, 'utf8');
        const images = starts(raw);
        const counts = images.length === 1 ? ioCounts(raw, images[0].pid) : null;
        record('git spawn', result, counts, raw);
      });

      let child;
      const helper = { ...stdio, connect: options => stdio.connect({
        ...options, onLaunch(process) {
          options.onLaunch(process);
          child = process;
        },
      }) };
      await writeFile(log, '');
      await withMode(helper, { env: measured, gitd, maxConnections: 1 }, async run => {
        const prime = await run(expected.argv, cwd);
        let beforeLog = await readFile(log, 'utf8');
        let before;
        if (child && starts(beforeLog).some(image => image.pid === child.pid && image.path === gitd)) {
          await snapshotDaemon(child, log);
          beforeLog = await readFile(log, 'utf8');
          before = ioCounts(beforeLog, child.pid);
        }
        await writeFile(log, '');
        const result = await replay([expected.argv], cwd, 1, helper, run);
        if (before) await snapshotDaemon(child, log);
        const raw = await readFile(log, 'utf8');
        const after = before && ioCounts(raw, child.pid);
        const counts = after && starts(raw).length === 0 && after.open >= before.open && after.stat >= before.stat
          ? { open: after.open - before.open, stat: after.stat - before.stat } : null;
        const primed = equal(prime, expected) && prime.daemon === true && prime.route === 'native';
        record('warm', result, counts, raw, beforeLog, primed);
      });

      function record(phase, result, counts, shimLog, beforeLog, primed = true) {
        const [call] = result.calls;
        const parity = equal(call, expected);
        const native = call.daemon === true && call.route === 'native';
        const valid = parity && counts !== null && primed && (phase === 'git spawn' || native);
        if (!valid) process.exitCode = 1;
        report.status.push({ scenario: name, argv: expected.argv, delayMs: 0, openUs, statUs,
          phase, ms: valid ? result.ms : null, code: call.code, route: call.route, equal: parity,
          primed, counts, shimLog, beforeLog });
      }
    }
  }
}
try {
  await withAppScenarios(git, async ({ name, argv, cwd, env, dir, version }) => {
    report.gitVersion = version;
    const reference = await withMode(direct, { env }, run => replay(argv, cwd, 1, direct, run));
    assert.deepEqual(reference.calls.map(call => call.code),
      argv.map((_, i) => i === 5 ? 128 : i === 16 ? 1 : 0), `${name}: Git reference exit codes`);

    for (const delayMs of linuxDelays ? [0, 300, 1000] : [null]) {
      const log = join(dir, 'starts.log');
      const measured = shim ? shimEnv(env, log, delayMs) : env;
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
          if (Object.hasOwn(routes, call.route)) routes[call.route]++;
          return { argv: call.argv, code: call.code, route: call.route, ms: call.ms, equal: equal(call, expected),
            bypass: mode === helper && call.daemon !== true };
        });
        const helperStarts = helpers - before;
        const directStarts = routes.spawn + routes.fallback + helperStarts;
        const shimLog = shim ? await readFile(log, 'utf8') : undefined;
        const images = shim ? starts(shimLog) : undefined;
        const processes = images?.length ?? directStarts;
        const mismatches = details.filter(call => !call.equal).length;
        const bypasses = details.filter(call => call.bypass).length;
        // The fixture's stash list spawns a child git log on the real Git path.
        const stashChild = Number(details.some(call => call.argv[0] === 'stash' && call.route !== 'native'));
        const expectedStarts = directStarts + stashChild;
        const processError = helperStarts !== (phase === 'cold' ? 1 : 0) ||
          (images && (processes < expectedStarts || (phase !== 'cold' && processes !== expectedStarts) ||
            images.filter(image => image.path === gitd).length !== helperStarts));
        if (mismatches || bypasses || processError) {
          process.exitCode = 1;
          for (const call of details) delete call.ms;
        }
        report.rows.push({ scenario: name, delayMs, phase, ms: mismatches || bypasses || processError ? null : ms,
          processes, helperStarts, routes, mismatches, bypasses, processError: Boolean(processError),
          calls: details, shimLog });
      }

      await withMode(direct, { env: measured }, run => record(direct, 'git spawn', run));
      await withMode(helper, { env: measured, gitd, maxConnections: 1 }, async run => {
        await record(helper, 'cold', run);
        await record(helper, 'warm', run);
      });
    }
    if (values['status-io']) await measureStatus({
      name, cwd, calls: reference.calls, env, log: join(dir, 'status-io.log'),
    });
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
if (report.status) {
  lines.push('', '| Scenario | Porcelain | Open (µs) | Stat (µs) | Phase | Time (ms) | Route | Opens | Stats |',
    '| --- | --- | ---: | ---: | --- | ---: | --- | ---: | ---: |');
  for (const { scenario, argv, openUs, statUs, phase, ms, route, counts } of report.status) {
    lines.push(`| ${[scenario, argv[1], openUs, statUs, phase, ms?.toFixed(2) ?? '—', route ?? '—',
      counts?.open ?? '—', counts?.stat ?? '—'].join(' | ')} |`);
  }
}
await mkdir(dirname(resolve(values.out)), { recursive: true });
await writeFile(values.out, JSON.stringify(report, null, 2) + '\n');
process.stdout.write(lines.join('\n') + '\n');
