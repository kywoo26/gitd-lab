// Usage: node bench/node/shim-log.mjs <spawn-tax log> <results.json>
// Shows which executables started under the delay shim and compares the git starts
// with the git processes the replay launched itself (spawned, or run by the daemon or helper).
import { readFile } from 'node:fs/promises';
import { basename } from 'node:path';

const [logPath, resultsPath] = process.argv.slice(2);
const started = {};
for (const line of (await readFile(logPath, 'utf8')).split('\n')) {
  if (!line.startsWith('P ')) continue;
  const name = basename(line.split(' ').slice(2).join(' '));
  started[name] = (started[name] ?? 0) + 1;
}
const { counts } = JSON.parse(await readFile(resultsPath, 'utf8'));
const expected = Object.values(counts).reduce((sum, c) => sum + c.spawn + c.git + c.fallback, 0);
const git = started.git ?? 0;
const list = Object.entries(started).sort((a, b) => b[1] - a[1]).map(([k, v]) => `${k} ${v}`).join(', ');
process.stdout.write(`Shim saw starts: ${list || 'none'}. ` +
  `git starts ${git} vs git calls launched by the replay ${expected}: ` +
  `${git >= expected ? 'inherited by Node children and by daemon/helper children' : '**some git children missed the shim**'}.\n`);
