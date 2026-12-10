// 보고서 페이지의 연결부: 조건 선택, 본문의 숫자 채우기, 사내 PC 대입 계산.
// 행을 고르는 일은 select.js, 차트는 figures.js가 한다.
(() => {
  'use strict';

  const { num } = window.GitdCharts;
  const D = window.GitdData;
  const { MODES, MODE_ORDER, ENVS, state } = D;
  const charts = window.GitdFigures;

  const render = figure => charts[figure.dataset.chart]?.(figure);
  function renderScoped() {
    document.querySelectorAll('figure.viz[data-chart][data-scoped]').forEach(render);
    notes();
  }

  // ---------- 조건 선택(결과 절의 차트가 같은 조건을 본다) ----------
  function filters() {
    const host = document.querySelector('[data-filters]');
    if (!host) return;
    const group = (name, legendText, options) => {
      const set = document.createElement('fieldset');
      const legend = document.createElement('legend');
      legend.textContent = legendText;
      set.append(legend);
      for (const option of options) {
        const label = document.createElement('label');
        const input = document.createElement('input');
        input.type = 'radio';
        input.name = name;
        input.value = option.id;
        input.checked = state[name] === option.id;
        input.addEventListener('change', () => { state[name] = option.id; renderScoped(); });
        label.append(input, document.createTextNode(option.label));
        set.append(label);
      }
      host.append(set);
    };
    group('env', '환경', ENVS.filter(item => D.forms.some(row => row.os === item.os && (row.defender ?? null) === item.defender)));
    group('repo', '저장소', [...new Set(D.forms.map(row => row.repo))].map(id => ({ id, label: id })));
  }

  // ---------- 차트 옆의 한 줄 요약 ----------
  function notes() {
    const node = document.querySelector('[data-note="forms-native"]');
    if (!node) return;
    const rows = D.forms.filter(row => D.inEnv(row) && row.repo === state.repo && row.expect === 'native');
    const direct = rows.filter(D.direct);
    const ratios = direct.map(row => D.median(row.variants.helper) / D.median(row.variants.git))
      .filter(Number.isFinite).sort((a, b) => a - b);
    if (!ratios.length) { node.textContent = ''; return; }
    const middle = ratios.length % 2 ? ratios[(ratios.length - 1) / 2] : (ratios[ratios.length / 2 - 1] + ratios[ratios.length / 2]) / 2;
    const share = value => `${value * 100 < 10 ? (value * 100).toFixed(1) : Math.round(value * 100)}%`;
    const faster = ratios.filter(value => value < 1).length;
    const passed = rows.length - direct.length;
    node.textContent = `이 조건에서 잰 직접 처리 형태 ${rows.length}개 가운데 ${direct.length}개를 데몬이 직접 답했다. `
      + `그 가운데 ${faster}개에서 helper가 git 실행보다 빨랐고, helper의 호출당 시간은 git 실행의 ${share(ratios[0])}에서 ${share(ratios.at(-1))} 사이다(중앙값 ${share(middle)}).`
      + (passed ? ` 나머지 ${passed}개는 이 저장소의 조건 때문에 넘겼고 아래 차트에 따로 표시했다.` : '');
  }

  // ---------- 숫자 채우기 ----------
  function fill() {
    const meta = D.meta;
    const set = (name, text) => document.querySelectorAll(`[data-meta="${name}"]`).forEach(node => {
      if (text === undefined || text === null) return;
      if (node.tagName === 'A') node.href = text; else node.textContent = text;
    });
    set('date', meta.date?.slice(0, 10));
    set('commit', meta.commit?.slice(0, 7));
    set('run', meta.run_url);
    set('git-windows', meta.runners?.windows?.git);
    set('git-ubuntu', meta.runners?.ubuntu?.git);

    // data-pick="form|windows|off|cargo|rev-parse HEAD|helper" 처럼 값을 짚어 넣는다.
    // 종류: form(호출당 ms), formprocs(호출 하나의 프로세스 수), sub(서브모듈 측정, 넷째 칸은 상태),
    // session(읽기 호출열 ms), session-s(같은 값을 초로), dev(쓰기 호출열 ms), procs(세션의 새 프로세스 수).
    // dev-s는 dev를 초로. cell과 cell-s는 여섯째 칸에 "동시 호출 수:helper 상한"을 적어 그 조건의 읽기 호출열을 고른다.
    for (const node of document.querySelectorAll('[data-pick]')) {
      const [kind, os, defender, repo, name, key] = node.dataset.pick.split('|');
      const here = row => row.os === os && String(row.defender ?? 'none') === defender;
      const match = row => here(row) && row.repo === repo;
      const session = () => D.sequential(D.sessions.filter(match)).find(row => row.mode === name)?.session_ms?.median ?? null;
      let value = null;
      if (kind === 'form') value = D.median(D.forms.find(row => match(row) && row.form === name)?.variants[key]);
      if (kind === 'formprocs') value = D.forms.find(row => match(row) && row.form === name)?.variants[key]?.processes ?? null;
      if (kind === 'sub') value = D.median(D.submodules.find(row => here(row) && row.state === repo && row.form === name)?.variants[key]);
      if (kind === 'session') value = session();
      if (kind === 'session-s') value = session() === null ? null : session() / 1000;
      if (kind === 'dev' || kind === 'dev-s') value = D.sessions.find(row => match(row) && row.calls === 'dev-loop' && row.mode === name)?.session_ms?.median ?? null;
      if (kind === 'cell' || kind === 'cell-s') {
        const [concurrency, helpers] = (key ?? '').split(':').map(Number);
        value = D.sessions.find(row => match(row) && row.calls === 'read-loop' && row.mode === name
          && row.concurrency === concurrency && row.helpers === helpers)?.session_ms?.median ?? null;
      }
      if (kind.endsWith('-s') && kind !== 'session-s' && value !== null) value /= 1000;
      if (kind === 'procs') value = D.sessionProcs(os, name, defender === 'none' ? null : defender, repo)?.total ?? null;
      node.textContent = num(value, ['procs', 'formprocs', 'session', 'dev', 'cell'].includes(kind) || (typeof value === 'number' && value >= 100));
    }
    // data-sim="v1:delay-1000ms:C0": 모사기에서 읽기 호출열 세션의 초. 넷째 자리에 방식을 하나 더 적으면 두 방식의 차이.
    for (const node of document.querySelectorAll('[data-sim]')) {
      const [model, profile, mode, other] = node.dataset.sim.split(':');
      const seconds = name => {
        const value = D.simSession(model, profile, name)?.ms?.median;
        return typeof value === 'number' ? value / 1000 : null;
      };
      const [a, b] = [seconds(mode), other ? seconds(other) : 0];
      node.textContent = num(a === null || b === null ? null : Math.abs(a - b));
    }
    // data-count="form-n" / "session-n": 표본 수의 범위(예: 3 또는 2~8).
    const range = counts => {
      const known = counts.filter(n => typeof n === 'number' && n > 0);
      if (!known.length) return '–';
      const [low, high] = [Math.min(...known), Math.max(...known)];
      return low === high ? `${low}` : `${low}~${high}`;
    };
    const counts = {
      'form-n': D.forms.flatMap(row => Object.values(row.variants ?? {}).map(variant => variant?.n)),
      'session-n': D.sessions.map(row => row.session_ms?.n),
    };
    for (const node of document.querySelectorAll('[data-count]')) node.textContent = range(counts[node.dataset.count] ?? []);
    // data-simfirst="v2:P2:C0": 모사기 세션에서 첫 호출의 초.
    for (const node of document.querySelectorAll('[data-simfirst]')) {
      const [model, profile, mode] = node.dataset.simfirst.split(':');
      const value = D.simSession(model, profile, mode)?.first_ms;
      node.textContent = num(typeof value === 'number' ? value / 1000 : null);
    }
    // data-simform="v2:P1:rev-parse HEAD:git": 모사기에서 형태 하나의 호출당 ms(캐시가 찬 뒤의 반복 중앙값).
    for (const node of document.querySelectorAll('[data-simform]')) {
      const [model, profile, form, variant] = node.dataset.simform.split(':');
      const hit = D.simulator.find(row => row.model === model && D.profileId(row.profile) === profile
        && row.subject.kind === 'form' && row.subject.form === form && row.subject.variant === variant);
      node.textContent = num(hit?.ms?.median ?? null);
    }
  }

  // ---------- 사내 PC 대입 ----------
  // 가정이 둘이다. 추가 비용이 호출자가 실행한 명령 하나마다 붙는 경우와, 그 명령이 끌고 오는 프로세스(래퍼의 자식, 콘솔 호스트)마다 붙는 경우.
  function projection() {
    const form = document.querySelector('[data-projection]');
    if (!form) return;
    const input = form.querySelector('input');
    const out = form.querySelector('tbody');
    const base = D.sequential(D.sessions.filter(row => row.os === 'windows' && row.defender === 'off' && row.repo === 'cargo'));
    const update = () => {
      const tax = Math.max(0, Number(input.value) || 0);
      out.replaceChildren();
      for (const mode of MODE_ORDER) {
        const row = base.find(item => item.mode === mode);
        const measured = row?.session_ms?.median ?? null;
        const procs = D.sessionProcs('windows', mode, 'off', 'cargo');
        if (measured === null || !procs) continue;
        // 실행한 명령: 호출자가 git을 실행한 횟수, helper나 데몬을 띄운 한 번, 데몬이 기동하며 git을 실행한 횟수.
        const split = D.perSession(row);
        const byCaller = split.git + split.fallback;
        const byDaemon = Math.max(0, (procs.by_image.git ?? 0) - byCaller * (mode === 'C0w' ? 2 : 1));
        const commands = byCaller + (procs.by_image.gitd ? 1 : 0) + byDaemon;
        const tr = document.createElement('tr');
        const cells = [MODES[mode], num(commands, true), num(procs.total, true), num(measured, true),
          num((measured + commands * tax) / 1000), num((measured + procs.total * tax) / 1000)];
        cells.forEach((text, i) => { const td = document.createElement('td'); if (i) td.className = 'num'; td.textContent = text; tr.append(td); });
        out.append(tr);
      }
    };
    input.addEventListener('input', update);
    update();
  }

  filters();
  fill();
  document.querySelectorAll('figure.viz[data-chart]').forEach(render);
  notes();
  projection();
})();
