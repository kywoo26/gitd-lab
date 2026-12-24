import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { parseArgs, promisify } from 'node:util';
import { runGit } from '../../clients/node/gitd-client.mjs';
import { withAppScenarios } from './app-fixture.mjs';
import { bundles, excluded, rewrite } from './fallback-pieces.mjs';
import { modes, withMode } from './modes.mjs';

const { values } = parseArgs({ options: Object.fromEntries(['git', 'gitd', 'out', 'against'].map(key => [key, { type: 'string' }])) });
assert.ok(values.git && values.gitd && values.out, '--git, --gitd and --out are required');
const git = resolve(values.git);
const gitd = resolve(values.gitd);
const read = async name => JSON.parse(await readFile(new URL(name, import.meta.url), 'utf8'));

async function loadCalls() {
  const best = await read('calls-app-best.json');
  const old = {
    '기존 48': (await read('calls-agent-loop.json')).map(argv => ({ argv })),
    '독립 24': await read('calls-r8-holdout.json'),
    'best 22': best.map(argv => ({ argv })),
    'typical 28': best.concat(await read('calls-app-typical-extra.json')).map(argv => ({ argv })),
  };
  const calls = Object.entries(old).flatMap(([suite, rows]) => rows.map(({ argv, input }) => ({ suite, argv, input })));
  for (const { app, prefix, blockedBy, calls: rows } of await read('calls-apps.json')) {
    for (const { argv, input, at, when, prefix: own } of rows) {
      calls.push({ suite: '앱', app, at, when, blockedBy, argv: [...(own ?? prefix), ...argv], input });
    }
  }
  return calls;
}

// Run `work` over `rows` with a few processes at a time.
async function each(rows, work) {
  const queue = rows.entries();
  await Promise.all(Array.from({ length: 8 }, async () => { for (const [i, row] of queue) await work(row, i); }));
}

async function measure({ cwd, env, version }) {
  const id = async rev => (await runGit(['rev-parse', '--verify', rev], { cwd, env, git })).stdout.toString().trim();
  const vars = { HEAD: await id('HEAD'), BASE: await id('main'), STASH: await id('refs/stash'),
    BLOB: await id('HEAD:docs/readme.txt'), CWD: cwd };
  const fill = text => text?.replace(/\{([A-Z]+)\}/g, (all, name) => vars[name] ?? all);
  const calls = (await loadCalls()).map(call => ({ ...call, shown: call.argv, argv: call.argv.map(fill), input: fill(call.input) }));
  const explain = async (argv, extra) =>
    JSON.parse((await promisify(execFile)(gitd, ['explain', ...argv], { cwd, env: { ...env, ...extra } })).stdout);

  const wrong = [];
  await each(calls, async call => {
    // The variable the app always sets keeps the call with git whatever its arguments are.
    if (call.blockedBy) {
      const { stage, names } = await explain(call.argv, { [call.blockedBy]: 'true' });
      if (stage !== 'environment' || !names.includes(call.blockedBy)) wrong.push(`not blocked by ${call.blockedBy}: ${call.argv.join(' ')}`);
    }
    const { route, ...reason } = await explain(call.argv);
    call.reason = call.input !== undefined ? { stage: 'client', condition: 'stdin' } : route === 'native' ? undefined : reason;
    if (!call.reason) return;
    // Every argument is known and only the answer is missing.
    const { argv, pieces } = reason.stage === 'command'
      ? { argv: ['rev-parse', 'HEAD'], pieces: ['없는 경로나 객체'] } : rewrite(call.argv, call.input);
    call.pieces = pieces;
    const label = `${call.argv.join(' ')}\n  -> ${argv.join(' ')}\n  [${pieces}]`;
    // All pieces together make the call native. One that gitd has learned since is not needed.
    if ((await explain(argv)).route !== 'native') wrong.push(`still a fallback: ${label}`);
    for (const piece of pieces) {
      // explain never sees stdin or the output of a call.
      if (piece === 'stdin 입력' || piece === '없는 경로나 객체') continue;
      const partial = rewrite(call.argv, call.input, piece).argv;
      if ((await explain(partial)).route === 'native') call.pieces = call.pieces.filter(name => name !== piece);
    }
    if (!call.pieces.length) wrong.push(`no piece: ${label}`);
  });
  assert.equal(wrong.length, 0, wrong.join('\n'));

  // The same calls through git and through the helper must answer alike.
  const outputs = [];
  for (const mode of modes([git]).filter(({ id }) => id === 'C0' || id === 'C2')) {
    outputs.push(await withMode(mode, { cwd, gitd, env, maxConnections: 1 }, async run => {
      const results = [];
      for (const { argv, input } of calls) results.push(await run(argv, cwd, input === undefined ? undefined : Buffer.from(input)));
      return results;
    }));
  }
  calls.forEach((call, i) => {
    const [a, b] = outputs.map(results => results[i]);
    call.exit = a.code;
    if (call.pieces?.includes('없는 경로나 객체')) assert.equal(a.code, 128, call.argv.join(' '));
    call.output = [a.stdout, a.stderr].map(bytes => bytes.toString('latin1').replaceAll(cwd, '{CWD}'));
    call.same = a.code === b.code && a.stdout.equals(b.stdout) && a.stderr.equals(b.stderr);
    assert.equal(b.route, call.reason ? 'fallback' : 'native', call.argv.join(' '));
  });
  return { version, calls };
}

const suites = ['기존 48', '독립 24', 'best 22', 'typical 28', '앱'];
const table = (head, rows) => [head, head.map((_, i) => rows.some(row => typeof row[i] === 'number') ? '--:' : '---'), ...rows]
  .map(row => `| ${row.map(cell => String(cell).replaceAll('|', '\\|')).join(' | ')} |`).join('\n');
// Names like <키> would be read as HTML outside code.
const code = text => `\`${text}\``;
const tally = keys => [...keys.reduce((map, key) => map.set(key, (map.get(key) ?? 0) + 1), new Map())].sort((a, b) => b[1] - a[1]);
const apps = rows => new Set(rows.map(call => call.app)).size;

function report({ version, calls }) {
  const of = (rows, suite) => rows.filter(call => call.suite === suite);
  const bySuite = rows => suites.map(suite => of(rows, suite).length);
  const early = rows => rows.filter(call => call.when === 'background' || call.when === 'open').length;
  // `form` is what the arguments need. `needs` adds the variable the app always sets.
  const form = call => call.pieces ?? [];
  const needs = call => [...form(call), ...(call.blockedBy ? [`환경 변수 ${call.blockedBy}`] : [])];
  const within = (rows, set, key = needs) => rows.filter(call => key(call).every(piece => set.includes(piece)));
  const fallback = calls.filter(call => call.reason);
  const ranked = calls.filter(call => !form(call).some(piece => piece in excluded));
  const app = of(ranked, '앱');
  const name = reason => Object.values(reason).join(' · ');
  const out = [`## ${version}`, `출력 불일치: ${calls.filter(call => !call.same).map(call => call.argv.join(' ')).join('; ') || '없음'}`];

  out.push('### 원인 (gitd explain이 처음 보인 이유)', table(['단계 · 이유', ...suites], [
    ['호출', ...bySuite(calls)], ['직접 처리 (형태만)', ...bySuite(within(calls, [], form))], ['직접 처리 (환경 변수까지)', ...bySuite(within(calls, []))],
    ...tally(fallback.map(call => name(call.reason))).map(([key]) => [key, ...bySuite(fallback.filter(call => name(call.reason) === key))]),
  ]));
  out.push('### 앱별', table(['앱', '늘 넘기는 환경 변수', '호출', '직접 처리 (형태만)', '직접 처리 (환경 변수까지)', '제외', '배경·열기', '남는 이유 1개 (형태만)', '2개', '3개 이상'],
    [...new Set(of(calls, '앱').map(call => call.app))].map(app => {
      const rows = calls.filter(call => call.app === app);
      const left = ranked.filter(call => call.app === app);
      return [app, rows[0].blockedBy ? code(rows[0].blockedBy) : '', rows.length, within(rows, [], form).length, within(rows, []).length, rows.length - left.length, early(rows),
        ...[n => n === 1, n => n === 2, n => n > 2].map(test => left.filter(call => test(form(call).length)).length)];
    })));
  out.push('### 제외', table(['이유', ...suites, '까닭'], Object.entries(excluded).map(([piece, why]) =>
    [piece, ...bySuite(fallback.filter(call => call.pieces.includes(piece))), why])));

  const lead = '앞의 -c <키>=<값>';
  const pieces = [...new Set(ranked.flatMap(needs))].map(piece => {
    const used = app.filter(call => needs(call).includes(piece));
    return { piece, used, solo: within(used, [piece], form), led: within(used, [piece, lead], form) };
  }).sort((a, b) => b.led.length - a.led.length || b.used.length - a.used.length);
  const bundleOf = piece => Object.values(bundles).flatMap((set, i) => set.includes(piece) ? i + 1 : []).join(', ');
  const old = (suite, piece) => within(of(ranked, suite), [piece]).filter(call => call.reason).length;
  out.push('### 조각', table(['조각', '묶음', '하나만: 앱 호출 (형태만)', '앱 수', '하나만: 앱 호출 (환경 변수까지)', '앞의 -c와 함께: 앱 호출 (형태만)', '앱 수', '필요한 앱 호출', '앱 수', '하나만: 독립 24', '하나만: typical 28'],
    pieces.map(({ piece, used, solo, led }) => [code(piece), bundleOf(piece), solo.length, apps(solo), within(used, [piece]).length, led.length, apps(led), used.length, apps(used),
      old('독립 24', piece), old('typical 28', piece)])));
  const settings = {};
  for (const { app: from, argv, pieces } of app) {
    if (!pieces?.includes(lead)) continue;
    argv.forEach((arg, i) => {
      // The value of core.editor is the app's own path.
      if (argv[i - 1] === '-c') (settings[arg.replace(/^(core\.editor)=.*/, '$1=…')] ??= []).push(from);
    });
  }
  out.push('### -c 설정 (앞의 -c가 필요한 호출)', table(['키=값', '앱 호출', '앱'], Object.entries(settings)
    .sort((a, b) => b[1].length - a[1].length).map(([setting, from]) => [code(setting), from.length, [...new Set(from)].join(', ')])));

  const steps = [];
  const done = [];
  const free = app.filter(call => !call.blockedBy);
  for (const [bundle, set] of Object.entries(bundles)) {
    const before = new Set(within(ranked, done));
    done.push(...set);
    const fresh = within(ranked, done).filter(call => !before.has(call));
    const ours = of(fresh, '앱');
    steps.push([steps.length + 1, bundle, ours.length, apps(ours), early(ours), of(fresh, '독립 24').length, of(fresh, 'typical 28').length,
      within(app, done, form).length, within(free, done).length, within(app, set).length - within(app, []).length]);
  }
  out.push('### 묶음 (권하는 순서대로 쌓을 때, 환경 변수까지)', table(['순서', '묶음', '새로: 앱 호출', '앱 수', '그중 배경·열기', '새로: 독립 24', '새로: typical 28',
    '누적 앱 직접 처리 (형태만)', '누적 (환경 변수 조건을 안 풀면)', '이것만: 앱 호출'], steps));
  assert.deepEqual(ranked.flatMap(needs).filter(piece => !done.includes(piece)), [], 'pieces in no bundle');
  const each = ['### 호출별', table(['앱', '출처', '언제', '호출', '필요한 조각'], of(calls, '앱').map(call =>
    [call.app, call.at, call.when, code(call.shown.join(' ').replaceAll('\t', '\\t')), needs(call).map(code).join(' + ') || '직접 처리']))];
  return [out, each].map(parts => parts.join('\n\n') + '\n');
}

let result;
// Outside this repository: `--show-superproject-working-tree` depends on what is around the fixture.
await withAppScenarios(git, async scenario => { if (scenario.name === 'typical') result = await measure(scenario); }, tmpdir());
await mkdir(values.out, { recursive: true });
await writeFile(resolve(values.out, 'calls.json'), JSON.stringify(result, null, 1) + '\n');
let [summary, perCall] = report(result);
if (values.against) {
  const other = JSON.parse(await readFile(values.against, 'utf8'));
  const differ = key => result.calls.filter((call, i) => JSON.stringify(call[key]) !== JSON.stringify(other.calls[i][key]))
    .map(call => `\n- ${code(call.shown.join(' '))}`).join('') || ' 없음';
  summary += `\n### ${other.version}과 다른 호출\n\n조각:${differ('pieces')}\n\ngit의 출력:${differ('output')}\n`;
}
await writeFile(resolve(values.out, 'tables.md'), `${summary}\n${perCall}`);
process.stdout.write(summary);
