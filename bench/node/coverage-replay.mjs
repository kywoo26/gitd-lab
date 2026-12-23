import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { basename, resolve } from 'node:path';
import { parseArgs, promisify } from 'node:util';
import { withAppScenarios } from './app-fixture.mjs';
import { modes, withMode } from './modes.mjs';

const inputs = [
  ['calls-agent-loop.json', 48, 'dd508e501699a86fe8785ab7e44f9bfe75b1bff7927d9fe9f01d0ef203b23522'],
  ['calls-r8-holdout.json', 24, '64077cf5f03a8e71775498c1fa0f909583c5fdc9edffe469cd868e689ea69c44'],
];

async function replay(comparisons, options, rows) {
  const results = [];
  for (const mode of comparisons) {
    results.push(await withMode(mode, options, async run => {
      const calls = [];
      for (const { argv, input } of rows) {
        try {
          calls.push(await run(argv, options.cwd, input === undefined ? undefined : Buffer.from(input)));
        } catch (error) {
          calls.push({ error: error.message });
        }
      }
      return calls;
    }));
  }
  return rows.map(({ argv, input }, i) => {
    const [git, helper] = results.map(calls => calls[i]);
    const comparison = git.error || helper.error ? null : {
      stdout: git.stdout.equals(helper.stdout),
      stderr: git.stderr.equals(helper.stderr),
      exit: git.code === helper.code,
    };
    const expectedBypass = input !== undefined;
    const routeValid = !helper.error && (expectedBypass
      ? helper.route === 'fallback' && helper.daemon === false
      : ['native', 'fallback'].includes(helper.route) && helper.daemon === true);
    return { row: i + 1, argv, input, git: encode(git), helper: encode(helper), comparison, routeValid };
  });
}

// Why a fallback row fell back: `gitd explain` in the helper's directory and
// environment. A call with stdin never left the Node client.
async function explain({ argv, input, helper }, { gitd, cwd, env }) {
  if (helper.route !== 'fallback') return undefined;
  if (input !== undefined) return { stage: 'client', condition: 'stdin' };
  const { stdout } = await promisify(execFile)(gitd, ['explain', ...argv], { cwd, env });
  const { route, ...reason } = JSON.parse(stdout);
  assert.ok(route === 'fallback' && typeof reason.stage === 'string',
    `gitd explain ${argv.join(' ')}: ${stdout}`);
  return reason;
}

function countReasons(calls) {
  const counts = {};
  for (const { reason } of calls) {
    if (!reason) continue;
    const { stage, ...detail } = reason;
    const name = [stage, ...Object.entries(detail).map(([key, value]) => `${key}=${value}`)].join(' ');
    counts[name] = (counts[name] ?? 0) + 1;
  }
  return counts;
}

function encode(result) {
  if (result.error) return { error: result.error };
  const { stdout, stderr, ...rest } = result;
  return { ...rest, stdoutBase64: stdout.toString('base64'), stderrBase64: stderr.toString('base64') };
}

function summarize(calls) {
  return {
    native: calls.filter(call => call.helper.route === 'native').length,
    fallback: calls.filter(call => call.helper.route === 'fallback').length,
    stdinBypass: calls.filter(call => call.input !== undefined && call.routeValid).length,
    mismatches: calls.filter(call => call.comparison && !Object.values(call.comparison).every(Boolean)).length,
    missing: calls.filter(call => call.comparison === null).length,
    invalidRoutes: calls.filter(call => !call.helper.error && !call.routeValid).length,
    gitFailures: calls.filter(call => call.git.code !== undefined && call.git.code !== 0).length,
  };
}

const { values } = parseArgs({ options: Object.fromEntries(
  ['git', 'gitd', 'out'].map(key => [key, { type: 'string' }]),
) });
assert.ok(values.git && values.gitd && values.out, '--git, --gitd and --out are required');
const git = resolve(values.git);
const windows = process.platform === 'win32';
assert.equal(windows ? basename(git).toLowerCase() : basename(git), windows ? 'git.exe' : 'git');
const gitd = resolve(values.gitd);
const out = resolve(values.out);
const comparisons = modes([git]).filter(mode => mode.id === 'C0' || mode.id === 'C2');
const report = { schemaVersion: 1, platform: process.platform, git, gitd, fixture: 'app-typical', suites: [] };

let failure;
try {
  await withAppScenarios(git, async ({ name, cwd, env, version }) => {
    report.gitVersion = version;
    if (name !== 'typical') return;
    for (const [file, denominator, sha256] of inputs) {
      const suite = { file, denominator, sha256 };
      report.suites.push(suite);
      const bytes = await readFile(new URL(file, import.meta.url));
      assert.equal(createHash('sha256').update(bytes).digest('hex'), sha256, file);
      const rows = JSON.parse(bytes).map(row => Array.isArray(row) ? { argv: row } : row);
      assert.equal(rows.length, denominator, file);
      suite.calls = await replay(comparisons, { cwd, gitd, env, maxConnections: 1 }, rows);
      suite.counts = summarize(suite.calls);
      // These three expected Git failures are part of the fixed holdout.
      const expectedFailures = denominator === 24 ? [8, 9, 20] : undefined;
      suite.oracleValid = !expectedFailures || suite.calls.every(call =>
        call.git.code === (expectedFailures.includes(call.row) ? 1 : 0));
      suite.valid = suite.oracleValid && !suite.counts.missing &&
        !suite.counts.mismatches && !suite.counts.invalidRoutes;
      for (const call of suite.calls) call.reason = await explain(call, { gitd, cwd, env });
      suite.reasons = countReasons(suite.calls);
    }
  });
} catch (error) {
  failure = error;
  report.error = error.message;
}
for (const [file, denominator, sha256] of inputs) {
  let suite = report.suites.find(candidate => candidate.file === file);
  if (!suite) report.suites.push(suite = { file, denominator, sha256 });
  if (!suite.calls) {
    suite.valid = false;
    suite.counts = { missing: denominator };
    suite.error = report.error;
  }
}
report.valid = !failure && report.suites.every(suite => suite.valid);
await mkdir(out, { recursive: true });
await writeFile(resolve(out, 'coverage.json'), JSON.stringify(report, null, 2) + '\n');
for (const { file, denominator, counts, reasons = {}, valid } of report.suites) {
  process.stdout.write(`${file} (${denominator}) ${JSON.stringify(counts)} valid=${valid}\n`);
  for (const [name, count] of Object.entries(reasons).sort((a, b) => b[1] - a[1])) {
    process.stdout.write(`  ${count} ${name}\n`);
  }
}
if (failure) throw failure;
if (!report.valid) process.exitCode = 1;
