import { mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { summarize } from './summary.mjs';

export async function writeResults(out, { cwd, gitd, modes, rounds, concurrency, maxConnections }) {
  const { valid, counts, markdown } = summarize(rounds, modes.map(mode => mode.id), concurrency, maxConnections);
  const results = { cwd, gitd, modes, concurrency, maxConnections, valid, counts, rounds: rounds.map(runs =>
    runs.map(({ calls, ms, ...run }) => ({
      ...run, ms: valid ? ms : undefined,
      calls: calls.map(({ stdout, stderr, ms, ...call }) => ({
        ...call, ms: valid ? ms : undefined,
      })),
    }))) };
  await mkdir(out, { recursive: true });
  await Promise.all([
    writeFile(resolve(out, 'results.json'), JSON.stringify(results, null, 2) + '\n'),
    writeFile(resolve(out, 'summary.md'), markdown),
  ]);
  process.stdout.write(markdown);
  return valid;
}
