// Usage: node bench/node/table.mjs <dir> — one overview table from <dir>/*/results.json.
import { readdir, readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { median } from './summary.mjs';

const dir = resolve(process.argv[2] ?? '.');
const fmt = ms => ms === undefined ? '—' : ms.toFixed(1);
const lines = [
  'Times in ms, medians over sessions. First call includes startup for C1 and C2. `—` means the timing was discarded (a call failed or differed from C0).', '',
  '| Condition | Mode | Session | First call | Later call | Spawn | Daemon git | Native | Fallback | Mismatch |',
  '| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |',
];
let unverified = false;
for (const name of (await readdir(dir)).sort((a, b) => a.localeCompare(b, 'en', { numeric: true }))) {
  let results;
  try { results = JSON.parse(await readFile(resolve(dir, name, 'results.json'), 'utf8')); } catch { continue; }
  for (const { id } of results.modes) {
    if (id === 'C1u') unverified = true;
    const runs = results.rounds.flat().filter(run => run.id === id);
    const c = results.counts[id];
    const condition = name === 'files-20us' && (id === 'C1' || id === 'C2')
      ? `${name} (gitd gix stat에 지연 미적용)` : name;
    lines.push(`| ${condition} | ${id} | ${fmt(median(runs.map(run => run.ms).filter(Number.isFinite)))} | ` +
      `${fmt(median(runs.map(run => run.calls[0].ms).filter(Number.isFinite)))} | ` +
      `${fmt(median(runs.flatMap(run => run.calls.slice(1).map(call => call.ms)).filter(Number.isFinite)))} | ` +
      `${c.spawn} | ${c.git} | ${c.native} | ${c.fallback} | ${c.mismatches} |`);
  }
}
if (unverified) {
  lines.push('', 'C1u: shared daemon over a named pipe **without server identity check, bench only**. C1 is excluded on Windows (Node cannot verify the pipe server).');
}
process.stdout.write(lines.join('\n') + '\n');
