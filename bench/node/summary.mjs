export function median(values) {
  if (!values.length) return undefined;
  const sorted = [...values].sort((a, b) => a - b);
  return (sorted[Math.floor((sorted.length - 1) / 2)] + sorted[Math.floor(sorted.length / 2)]) / 2;
}

function p90(values) {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.ceil(sorted.length * 0.9) - 1];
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

export function summarize(rounds, ids, concurrency = 1, maxConnections) {
  const runs = rounds.flat();
  const valid = runs.every(run => (run.agent?.valid ?? true) && run.calls.every(call =>
    call.equal && (call.route === 'spawn' || call.daemon)));
  const agent = runs.find(run => run.agent)?.agent;
  const time = ms => valid && ms !== undefined ? ms.toFixed(2) : '—';
  const counts = {};
  const groups = new Map();
  const sessions = [
    `Sessions: ${rounds.length}. Times in ms. First call includes daemon or helper startup where used.`,
    `Concurrency ${concurrency}. First call is serial and cold. Later calls run in batches and include client-side connection wait.`,
    ...(maxConnections === undefined ? [] : [`Connection limit ${maxConnections} (C1u uses one).`]),
    ...(agent ? [
      `Profile ${agent.profile}. Fresh agent and daemon/helpers per mode/session.`,
      ...(agent.profile === 'p2' ? ['P2는 사내 측정 전까지 민감도 분석용입니다.'] : []),
    ] : []),
    ...(process.platform === 'win32' ? [
      'C1 제외: Node가 파이프 서버 신원을 확인할 수 없음(`docs/PROTOCOL.md` 서버 신원 확인).',
    ] : []),
    '',
    '| Mode | Session median | Session min | Session max | First call median | Later call median | Later call p90 |',
    '| --- | ---: | ---: | ---: | ---: | ---: | ---: |',
  ];
  for (const id of ids) {
    const selected = runs.filter(run => run.id === id);
    const totals = selected.map(run => run.ms);
    const first = selected.map(run => run.calls[0].ms);
    const later = selected.flatMap(run => run.calls.slice(1).map(call => call.ms));
    const label = id === 'C1u' ? 'C1u: 서버 신원 미확인, 벤치 전용' : id;
    sessions.push(`| ${label} | ${[median(totals), Math.min(...totals), Math.max(...totals),
      median(first), median(later), p90(later)].map(time).join(' | ')} |`);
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
    lines.push('', 'Timing discarded due to a failed or mismatched call, IPC bypass, or invalid agent run.');
    for (const id of ids) {
      lines.push(`- ${id}: ${counts[id].mismatches} mismatches, ${counts[id].bypasses} bypasses`);
    }
  }
  if (agent) {
    lines.push('', '| Session | Mode | Agent unavailable | Missing starts | Hit rate | Queue wait p50 / p90 / max (µs) |',
      '| --- | --- | ---: | ---: | ---: | --- |');
    for (const [index, round] of rounds.entries()) {
      for (const { id, agent: a } of round) {
        const s = a.summary;
        lines.push(`| ${index + 1} | ${id} | ${a.agent_unavailable} | ${a.missing_proc_start} | ${s.hit_rate.toFixed(3)} | ${s.queue_wait_p50_us} / ${s.queue_wait_p90_us} / ${s.queue_wait_max_us} |`);
      }
    }
  }
  return { valid, counts, markdown: lines.join('\n') + '\n' };
}
