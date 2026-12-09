export function median(values) {
  if (!values.length) return undefined;
  const sorted = [...values].sort((a, b) => a - b);
  return (sorted[Math.floor((sorted.length - 1) / 2)] + sorted[Math.floor(sorted.length / 2)]) / 2;
}

export function callKind(argv) {
  // Keep the command and first argument. Skip the global options used by the trace.
  let i = 0;
  while (argv[i] === '-c' || argv[i] === '--no-optional-locks') {
    i += argv[i] === '-c' ? 2 : 1;
  }
  return argv.slice(i, i + 2).join(' ') || argv.join(' ');
}

const routeName = { spawn: 'spawn', git: 'daemon git', native: 'native', fallback: 'fallback' };
const escapeCell = text => text.replaceAll('|', '&#124;').replaceAll(/[\r\n]/g, ' ');

export function summarize(rounds, ids) {
  const runs = rounds.flat();
  const valid = runs.every(run => run.calls.every(call =>
    call.equal && (call.route === 'spawn' || call.daemon)));
  const time = ms => valid && ms !== undefined ? ms.toFixed(2) : '—';
  const counts = {};
  const groups = new Map();
  const sessions = [
    `Sessions: ${rounds.length}. Times in ms. First call includes daemon or helper startup where used.`,
    ...(process.platform === 'win32' ? [
      'C1 제외: Node가 파이프 서버 신원을 확인할 수 없음(`docs/PROTOCOL.md` 서버 신원 확인).',
    ] : []),
    '',
    '| Mode | Session median | Session min | Session max | First call median | Later call median |',
    '| --- | ---: | ---: | ---: | ---: | ---: |',
  ];
  for (const id of ids) {
    const selected = runs.filter(run => run.id === id);
    const totals = selected.map(run => run.ms);
    const first = selected.map(run => run.calls[0].ms);
    const later = selected.flatMap(run => run.calls.slice(1).map(call => call.ms));
    const label = id === 'C1u' ? 'C1u: 서버 신원 미확인, 벤치 전용' : id;
    sessions.push(`| ${label} | ${[median(totals), Math.min(...totals), Math.max(...totals),
      median(first), median(later)].map(time).join(' | ')} |`);
    counts[id] = { spawn: 0, native: 0, fallback: 0, git: 0, mismatches: 0, bypasses: 0 };
    for (const call of selected.flatMap(run => run.calls)) {
      if (call.route) counts[id][call.route]++;
      if (!call.equal) counts[id].mismatches++;
      if (call.daemon === false) counts[id].bypasses++;
      const kind = callKind(call.argv);
      if (!groups.has(kind)) groups.set(kind, {});
      (groups.get(kind)[id] ??= []).push(call);
    }
  }
  const lines = [...sessions, '',
    'Per-call median (ms) and route counts across all sessions.', '',
    `| Call | ${ids.join(' | ')} |`,
    `| --- | ${ids.map(() => '---').join(' | ')} |`,
  ];
  for (const [kind, byMode] of groups) {
    const cells = ids.map(id => {
      const calls = byMode[id];
      const routes = Object.entries(routeName).map(([route, label]) => {
        const total = calls.filter(call => call.route === route).length;
        return total ? `${label} ${total}` : '';
      }).filter(Boolean).join(', ');
      return `${time(median(calls.map(call => call.ms)))} (${routes || 'no result'})`;
    });
    lines.push(`| ${escapeCell(kind)} | ${cells.join(' | ')} |`);
  }
  if (!valid) {
    lines.push('', 'Timing discarded because a call failed, differed from C0, or bypassed IPC.');
    for (const id of ids) {
      lines.push(`- ${id}: ${counts[id].mismatches} mismatches, ${counts[id].bypasses} bypasses`);
    }
  }
  return { valid, counts, markdown: lines.join('\n') + '\n' };
}
