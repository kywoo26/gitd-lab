export function summarize(c0, c1) {
  const counts = { native: 0, fallback: 0, git: 0, mismatches: 0 };
  for (const call of c1.calls) {
    if (call.route) counts[call.route]++;
    if (!call.equal) counts.mismatches++;
  }
  const valid = !counts.mismatches && c1.calls.every(call => call.daemon);
  const lines = [
    `| Comparison | Calls | First (ms) | Remaining (ms) | Session (ms) |`,
    '| --- | ---: | ---: | ---: | ---: |',
  ];
  for (const [label, session] of [['C0 spawn', c0], ['C1 socket (cold first)', c1]]) {
    const [first, ...rest] = session.calls;
    const times = [first.ms, rest.reduce((sum, call) => sum + call.ms, 0), session.ms];
    lines.push(`| ${label} | ${session.calls.length} | ${times.map(ms => valid ? ms.toFixed(2) : '—').join(' | ')} |`);
  }
  lines.push('', `Native: ${counts.native}, fallback: ${counts.fallback}, daemon git: ${counts.git}, mismatches: ${counts.mismatches}.`);
  if (!valid) lines.push('Timing discarded because outputs differ or a call bypassed the daemon.');
  return { valid, counts, markdown: lines.join('\n') + '\n' };
}
