// 보고서용 차트 부품. 외부 라이브러리 없이 HTML과 SVG로 그린다.
// 모든 차트는 <figure class="viz"> 안의 .viz-plot에 그려지고, 같은 값을 "표로 보기"로도 낸다.
// 이름과 값은 textContent로만 넣는다(데이터 파일의 문자열을 HTML로 해석하지 않는다).
(() => {
  'use strict';

  const NS = 'http://www.w3.org/2000/svg';
  const SERIES = ['var(--series-1)', 'var(--series-2)', 'var(--series-3)', 'var(--series-4)'];

  function el(name, cls, text, parent) {
    const node = document.createElement(name);
    if (cls) node.className = cls;
    if (text !== undefined && text !== null) node.textContent = text;
    parent?.append(node);
    return node;
  }
  function svg(name, attrs, parent) {
    const node = document.createElementNS(NS, name);
    for (const [key, value] of Object.entries(attrs ?? {})) node.setAttribute(key, value);
    parent?.append(node);
    return node;
  }

  const whole = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 0 });
  const tenth = new Intl.NumberFormat('ko-KR', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  function num(value, integer = false) {
    if (value === null || value === undefined || Number.isNaN(value)) return '–';
    return integer || Math.abs(value) >= 100 ? whole.format(value) : tenth.format(value);
  }
  const COUNT_UNITS = new Set(['개', '회', '건']);

  // 0에서 시작하는 눈금. 간격은 1·2·5 × 10^n.
  function ticks(max, target = 5) {
    if (!(max > 0)) return [0, 1];
    const raw = max / target;
    const pow = 10 ** Math.floor(Math.log10(raw));
    const step = [1, 2, 5, 10].map(m => m * pow).find(s => s >= raw);
    const out = [];
    for (let v = 0; v < max + step * 0.999; v += step) out.push(Number(v.toPrecision(12)));
    return out;
  }

  // ---------- 툴팁 ----------
  let tip;
  function showTip(anchor, content, event) {
    tip ??= el('div', 'viz-tip', null, document.body);
    tip.replaceChildren();
    if (content.title) el('div', 'tip-title', content.title, tip);
    for (const row of content.rows) {
      const line = el('div', 'tip-row', null, tip);
      const key = el('span', 'tip-key', null, line);
      key.style.background = row.color ?? 'transparent';
      el('span', 'tip-value', row.value, line);
      el('span', 'tip-name', row.name, line);
    }
    if (content.note) el('div', 'tip-title', content.note, tip);
    const box = anchor.getBoundingClientRect();
    const x = event?.clientX ?? box.left + box.width / 2;
    const y = event?.clientY ?? box.top;
    const size = tip.getBoundingClientRect();
    const left = Math.min(Math.max(8, x + 14), window.innerWidth - size.width - 8);
    const top = y - size.height - 12 < 8 ? y + 18 : y - size.height - 12;
    tip.style.left = `${left}px`;
    tip.style.top = `${top}px`;
    tip.classList.add('on');
  }
  function hideTip() { tip?.classList.remove('on'); }
  function bindTip(node, content) {
    node.addEventListener('pointermove', event => showTip(node, content(), event));
    node.addEventListener('pointerleave', hideTip);
    node.addEventListener('focus', () => showTip(node, content()));
    node.addEventListener('blur', hideTip);
  }

  // ---------- 공통 조각 ----------
  function plotOf(figure) {
    const plot = figure.querySelector('.viz-plot') ?? el('div', 'viz-plot', null, figure);
    plot.replaceChildren();
    figure.querySelectorAll('.viz-legend, details.viz-table, .viz-n').forEach(node => node.remove());
    return plot;
  }
  function legend(figure, plot, series, mark = 'rect') {
    if (series.length < 2) return;
    const list = el('ul', 'viz-legend');
    for (const [i, s] of series.entries()) {
      const item = el('li', null, null, list);
      const swatch = el('span', mark === 'line' ? 'viz-swatch line' : 'viz-swatch', null, item);
      swatch.style.background = s.color ?? SERIES[i];
      el('span', null, s.label, item);
    }
    plot.before(list);
  }
  function tableView(figure, head, rows, integer = false) {
    const details = el('details', 'viz-table');
    el('summary', null, '표로 보기', details);
    const wrap = el('div', 'table-wrap', null, details);
    const table = el('table', null, null, wrap);
    const headRow = el('tr', null, null, el('thead', null, null, table));
    head.forEach((text, i) => el('th', i ? 'num' : null, text, headRow));
    const body = el('tbody', null, null, table);
    for (const row of rows) {
      const tr = el('tr', null, null, body);
      row.forEach((cell, i) => el('td', i ? 'num' : null, typeof cell === 'number' ? num(cell, integer) : (cell ?? '–'), tr));
    }
    (figure.querySelector('figcaption') ?? { before: node => figure.append(node) }).before(details);
  }
  // 표본 수를 한 줄로 적는다. 표본이 적으면 작은 차이를 읽지 말라고 덧붙인다.
  function sampleNote(figure, counts, mark = '막대') {
    const known = counts.filter(n => typeof n === 'number' && n > 0);
    if (!known.length) return;
    const low = Math.min(...known);
    const high = Math.max(...known);
    const range = low === high ? `${low}` : `${low}~${high}`;
    const note = el('p', 'viz-sub viz-n', `${mark} 하나는 표본 ${range}개의 중앙값이다.${low < 5 ? ' 표본이 적어서 작은 차이는 읽지 않는다.' : ''}`);
    (figure.querySelector('details.viz-table') ?? figure.querySelector('figcaption') ?? { before: node => figure.append(node) }).before(note);
  }
  function empty(figure, text = '이 조건의 데이터가 아직 없습니다.') {
    el('div', 'viz-empty', text, plotOf(figure));
  }

  // ---------- 가로 묶음 막대 ----------
  // rows: [{label, sub?, code?: true, values: {key: number|null}, notes?: {key: string}, n?: 표본 수}]
  // series: [{key, label, color?}]
  function bars(figure, { rows, series, unit = 'ms', labelWidth, axisTitle }) {
    const all = rows.flatMap(row => series.map(s => row.values[s.key])).filter(v => typeof v === 'number');
    if (!all.length) return empty(figure);
    const plot = plotOf(figure);
    legend(figure, plot, series);
    const integer = COUNT_UNITS.has(unit);
    const marks = ticks(Math.max(...all));
    const top = marks.at(-1);
    const chart = el('div', 'hb', null, plot);
    if (labelWidth) chart.style.setProperty('--hb-label', `${labelWidth}px`);
    for (const row of rows) {
      const line = el('div', 'hb-row', null, chart);
      const label = el('div', 'hb-label', null, line);
      el(row.code === false ? 'span' : 'code', null, row.label, label);
      if (row.sub) el('small', null, row.sub, label);
      const track = el('div', 'hb-track', null, line);
      track.style.setProperty('--tick-w', `${100 / (marks.length - 1)}%`);
      for (const [i, s] of series.entries()) {
        const value = row.values[s.key];
        if (typeof value !== 'number') continue;
        const bar = el('div', 'hb-bar', null, track);
        bar.tabIndex = 0;
        bar.style.setProperty('--w', `${(value / top) * 100}%`);
        bar.style.setProperty('--c', s.color ?? SERIES[i]);
        bar.setAttribute('role', 'img');
        bar.setAttribute('aria-label', `${row.label}, ${s.label}: ${num(value, integer)} ${unit}`);
        el('span', 'hb-val', num(value, integer), bar);
        bindTip(bar, () => ({
          title: row.label,
          rows: [{ color: s.color ?? SERIES[i], value: `${num(value, integer)} ${unit}`, name: s.label }],
          note: row.notes?.[s.key],
        }));
      }
    }
    const axisRow = el('div', 'hb-axis-row', null, chart);
    el('div', null, null, axisRow);
    const axis = el('div', 'hb-axis', null, axisRow);
    for (const mark of marks) el('span', null, num(mark).replace(/[.,]0$/, ''), axis).style.left = `${(mark / top) * 100}%`;
    el('div', 'hb-axis-title', axisTitle ?? unit, chart);
    const counted = rows.some(row => typeof row.n === 'number');
    tableView(figure, ['', ...series.map(s => `${s.label} (${unit})`), ...(counted ? ['표본 수'] : [])],
      rows.map(row => [row.sub ? `${row.label} · ${row.sub}` : row.label, ...series.map(s => row.values[s.key]),
        ...(counted ? [row.n ? String(row.n) : null] : [])]), integer);
    sampleNote(figure, rows.map(row => row.n));
  }

  // ---------- 선 차트 ----------
  // x: [number], series: [{key, label, values: [number|null], color?}]
  function lines(figure, { x, xTitle, xFormat = v => num(v).replace(/[.,]0$/, ''), series, unit = 'ms', height = 280, samples = [] }) {
    const all = series.flatMap(s => s.values).filter(v => typeof v === 'number');
    if (!all.length) return empty(figure);
    const plot = plotOf(figure);
    plot.classList.add('lc');
    legend(figure, plot, series, 'line');
    const marks = ticks(Math.max(...all));
    const top = marks.at(-1);
    const draw = () => {
      plot.replaceChildren();
      const width = Math.max(300, plot.clientWidth);
      const pad = { left: 52, right: 150, top: 28, bottom: 44 };
      const root = svg('svg', { width, height, viewBox: `0 0 ${width} ${height}`, role: 'img' }, plot);
      const px = v => pad.left + ((v - x[0]) / (x.at(-1) - x[0] || 1)) * (width - pad.left - pad.right);
      const py = v => height - pad.bottom - (v / top) * (height - pad.top - pad.bottom);
      for (const mark of marks) {
        svg('line', { class: mark ? 'grid' : 'axis', x1: pad.left, x2: width - pad.right, y1: py(mark), y2: py(mark) }, root);
        svg('text', { x: pad.left - 8, y: py(mark) + 4, 'text-anchor': 'end' }, root).textContent = num(mark).replace(/[.,]0$/, '');
      }
      for (const value of x) {
        svg('text', { x: px(value), y: height - pad.bottom + 18, 'text-anchor': 'middle' }, root).textContent = xFormat(value);
      }
      if (xTitle) svg('text', { x: (pad.left + width - pad.right) / 2, y: height - 6, 'text-anchor': 'middle' }, root).textContent = xTitle;
      svg('text', { x: pad.left - 8, y: pad.top - 14, 'text-anchor': 'end' }, root).textContent = unit;
      const cross = svg('line', { class: 'cross', y1: pad.top, y2: height - pad.bottom }, root);
      const ends = [];
      for (const [i, s] of series.entries()) {
        const color = s.color ?? SERIES[i];
        const points = s.values.map((v, j) => (typeof v === 'number' ? [px(x[j]), py(v)] : null)).filter(Boolean);
        if (!points.length) continue;
        svg('path', { class: 'line', stroke: color, d: points.map(([a, b], j) => `${j ? 'L' : 'M'}${a},${b}`).join('') }, root);
        for (const [a, b] of points) svg('circle', { class: 'dot', cx: a, cy: b, r: 4, fill: color }, root);
        const last = s.values.findLast(v => typeof v === 'number');
        ends.push({ y: points.at(-1)[1], x: points.at(-1)[0], text: `${s.label} ${num(last)}` });
      }
      // 끝 이름표가 겹치면 아래로 밀고, 축 밑으로 내려가면 다시 위로 올린 뒤 가는 선으로 잇는다.
      ends.sort((a, b) => a.y - b.y);
      let floor = -Infinity;
      for (const end of ends) { end.at = Math.max(end.y, floor + 15); floor = end.at; }
      let ceiling = height - pad.bottom - 2;
      for (const end of ends.toReversed()) { end.at = Math.min(end.at, ceiling); ceiling = end.at - 15; }
      for (const end of ends) {
        if (Math.abs(end.at - end.y) > 3) svg('line', { class: 'leader', x1: end.x + 6, y1: end.y, x2: end.x + 12, y2: end.at }, root);
        svg('text', { class: 'end', x: end.x + 14, y: end.at + 4 }, root).textContent = end.text;
      }
      const hit = svg('rect', { x: pad.left, y: pad.top, width: width - pad.left - pad.right, height: height - pad.top - pad.bottom,
        fill: 'transparent', tabindex: 0 }, root);
      const at = j => ({
        title: `${xTitle ? `${xTitle} ` : ''}${xFormat(x[j])}`,
        rows: series.map((s, i) => ({ color: s.color ?? SERIES[i], value: `${num(s.values[j])} ${unit}`, name: s.label })),
      });
      let focus = x.length - 1;
      const move = (j, event) => {
        focus = j;
        cross.setAttribute('x1', px(x[j]));
        cross.setAttribute('x2', px(x[j]));
        cross.style.visibility = 'visible';
        showTip(hit, at(j), event);
      };
      hit.addEventListener('pointermove', event => {
        const box = root.getBoundingClientRect();
        const pointer = event.clientX - box.left;
        let best = 0;
        x.forEach((value, j) => { if (Math.abs(px(value) - pointer) < Math.abs(px(x[best]) - pointer)) best = j; });
        move(best, event);
      });
      const leave = () => { cross.style.visibility = 'hidden'; hideTip(); };
      hit.addEventListener('pointerleave', leave);
      hit.addEventListener('blur', leave);
      hit.addEventListener('focus', () => move(focus));
      hit.addEventListener('keydown', event => {
        if (event.key === 'ArrowLeft') move(Math.max(0, focus - 1));
        if (event.key === 'ArrowRight') move(Math.min(x.length - 1, focus + 1));
      });
    };
    draw();
    new ResizeObserver(() => { if (plot.firstChild?.getAttribute('width') != Math.max(300, plot.clientWidth)) draw(); }).observe(plot);
    tableView(figure, [xTitle ?? 'x', ...series.map(s => `${s.label} (${unit})`)],
      x.map((value, j) => [xFormat(value), ...series.map(s => s.values[j])]));
    sampleNote(figure, samples, '점');
  }

  // ---------- 분할 막대(전체 하나를 몫으로 나눔) ----------
  // parts: [{label, value, color?, ink?: true(어두운 글자)}]
  function segments(figure, { parts, unit = '건' }) {
    const total = parts.reduce((sum, part) => sum + part.value, 0);
    if (!total) return empty(figure);
    const plot = plotOf(figure);
    legend(figure, plot, parts.map((part, i) => ({ label: part.label, color: part.color ?? SERIES[i] })));
    const bar = el('div', 'seg', null, plot);
    const fit = [];
    for (const [i, part] of parts.entries()) {
      if (!part.value) continue;
      const block = el('div', part.ink ? 'seg-part ink' : 'seg-part', null, bar);
      block.style.flex = `${part.value} 0 0`;
      block.style.setProperty('--c', part.color ?? SERIES[i]);
      block.tabIndex = 0;
      const share = `${Math.round((part.value / total) * 100)}%`;
      const text = el('span', null, share, block);
      fit.push([block, text]);
      block.setAttribute('aria-label', `${part.label}: ${num(part.value)}${unit}, ${share}`);
      bindTip(block, () => ({ rows: [{ color: part.color ?? SERIES[i], value: `${whole.format(part.value)}${unit} · ${share}`, name: part.label }] }));
    }
    const check = () => fit.forEach(([block, text]) => { text.hidden = false; text.hidden = text.getBoundingClientRect().width + 16 > block.clientWidth; });
    check();
    new ResizeObserver(check).observe(bar);
    tableView(figure, ['', unit, '몫'], parts.map(part => [part.label, part.value, `${Math.round((part.value / total) * 100)}%`]));
  }

  window.GitdCharts = { bars, lines, segments, empty, num, SERIES };
})();
