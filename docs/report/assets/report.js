// 보고서 페이지: data/bundle.js가 둔 window.GITD_REPORT_DATA를 읽어 차트와 숫자를 채운다.
// 데이터 파일의 모양은 data/README.md에 있다.
(() => {
  'use strict';

  const data = window.GITD_REPORT_DATA ?? {};
  const { bars, lines, segments, empty, num } = window.GitdCharts;
  const forms = data.forms ?? [];
  const sessions = data.sessions ?? [];
  const simulator = data.simulator ?? [];
  const processes = data.processes ?? [];
  // 세션 하나(읽기 호출열)의 프로세스 수 행. subject는 문자열이거나 {kind, calls, repo} 객체다.
  const isReadLoop = row => row.subject === 'read-loop'
    || (row.subject?.kind === 'session' && row.subject?.calls === 'read-loop');
  // 순서대로 보낸 세션(동시성 1)의 행을 고르고, 여럿이면 helper 상한이 가장 작은 것을 쓴다.
  const sessionProcs = (os, mode, defender, repo) => processes.filter(row => row.os === os && row.mode === mode && isReadLoop(row)
    && (repo === undefined || row.subject?.repo === undefined || row.subject.repo === repo)
    && (row.subject?.concurrency ?? row.concurrency ?? 1) === 1
    && (defender === undefined || row.defender === undefined || String(row.defender ?? 'none') === String(defender ?? 'none')))
    .sort((a, b) => (a.subject?.helpers ?? a.helpers ?? 1) - (b.subject?.helpers ?? b.helpers ?? 1))[0];
  // routes는 여러 세션의 합일 수 있어서 세션 하나의 호출 수에 맞춘다.
  const perSession = row => {
    const sum = row.routes.native + row.routes.fallback + row.routes.git;
    const scale = sum ? (row.n_calls ?? sum) / sum : 0;
    return { native: Math.round(row.routes.native * scale), fallback: Math.round(row.routes.fallback * scale), git: Math.round(row.routes.git * scale) };
  };
  const profileId = name => String(name ?? '').replace(/[′']/g, 'x');
  const submodules = data.submodules ?? [];

  const VARIANTS = [
    { key: 'git', label: 'git 실행' },
    { key: 'gitc', label: 'gitc → 공유 데몬' },
    { key: 'helper', label: '상주 호출자 → helper' },
  ];
  const MODES = {
    C0: 'git 실행',
    C0w: 'git 실행 (래퍼 경유)',
    C1: '공유 데몬 (소켓)',
    C1u: '공유 데몬 (파이프, 신원 확인 없음)',
    C2: 'helper (stdio)',
  };
  const MODE_ORDER = ['C0w', 'C0', 'C1', 'C1u', 'C2'];

  // ---------- 조건 선택(결과 절의 모든 차트가 같은 조건을 본다) ----------
  const ENVS = [
    { id: 'win-off', label: 'Windows · Defender 끔', os: 'windows', defender: 'off' },
    { id: 'win-on', label: 'Windows · Defender 켬', os: 'windows', defender: 'on' },
    { id: 'linux', label: 'Linux', os: 'ubuntu', defender: null },
  ];
  const state = { env: 'win-off', repo: 'cargo' };
  const env = () => ENVS.find(item => item.id === state.env);
  const inEnv = row => row.os === env().os && (row.defender ?? null) === env().defender;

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
    group('env', '환경', ENVS.filter(item => forms.some(row => row.os === item.os && (row.defender ?? null) === item.defender)));
    const repos = [...new Set(forms.map(row => row.repo))];
    group('repo', '저장소', repos.map(id => ({ id, label: id })));
  }

  // ---------- 차트별 ----------
  const median = variant => (variant && typeof variant.median_ms === 'number' ? variant.median_ms : null);
  const routeNote = variant => (variant?.route === 'fallback' ? '데몬이 넘겨서 git이 실행됨' : undefined);

  function formRows(rows) {
    return rows.map(row => ({
      label: row.form,
      sub: row.expect === 'fallback' ? '넘기는 호출' : (row.state ? stateName(row.state) : undefined),
      values: { git: median(row.variants.git), gitc: median(row.variants.gitc), helper: median(row.variants.helper) },
      notes: { gitc: routeNote(row.variants.gitc), helper: routeNote(row.variants.helper) },
    }));
  }
  // 차례로 보낸 읽기 호출열의 세션. 방식마다 한 행(helper 상한은 가장 작은 것)만 남긴다.
  function sequential(rows) {
    const picked = new Map();
    for (const row of rows.filter(item => item.calls === 'read-loop' && item.concurrency === 1)
      .sort((a, b) => (a.helpers ?? 1) - (b.helpers ?? 1))) {
      if (!picked.has(row.mode)) picked.set(row.mode, row);
    }
    return [...picked.values()].sort((a, b) => MODE_ORDER.indexOf(a.mode) - MODE_ORDER.indexOf(b.mode));
  }
  const stateName = id => ({ clean: '깨끗한 상태', 'dirty-one': '서브모듈 하나에 파일 수정' }[id] ?? id);

  const charts = {
    'process-map'(figure) {
      bars(figure, {
        unit: '개', axisTitle: '프로세스 수', labelWidth: 240,
        series: [{ key: 'n', label: '프로세스' }],
        rows: [
          ['status · log · diff · rev-parse', 1], ['commit -m', 2], ['stash push', 3], ['merge (fast-forward 아님)', 3],
          ['fetch (새 객체 없음)', 4], ['fetch (새 객체 있음)', 6], ['push', 7], ['pull', 10],
          ['submodule status (서브모듈 10개)', 58],
        ].map(([label, n]) => ({ label, code: false, values: { n } })),
      });
    },
    'forms-native'(figure) {
      const rows = forms.filter(row => inEnv(row) && row.repo === state.repo && row.expect === 'native');
      if (!rows.length) return empty(figure);
      bars(figure, { series: VARIANTS, rows: formRows(rows), axisTitle: '호출당 시간 (ms, 중앙값)' });
    },
    'forms-fallback'(figure) {
      const rows = forms.filter(row => inEnv(row) && row.repo === state.repo && row.expect === 'fallback');
      if (!rows.length) return empty(figure);
      bars(figure, { series: VARIANTS, rows: formRows(rows), axisTitle: '호출당 시간 (ms, 중앙값)' });
    },
    'sessions'(figure) {
      const rows = sequential(sessions.filter(row => inEnv(row) && row.repo === state.repo));
      if (!rows.length) return empty(figure);
      bars(figure, {
        code: false, labelWidth: 280, axisTitle: '세션 시간 (ms, 중앙값)',
        series: [{ key: 'ms', label: '세션 시간' }],
        rows: rows.map(row => ({
          label: MODES[row.mode] ?? row.mode, code: false,
          sub: (({ native, fallback, git }) => `직접 ${native} · 넘김 ${fallback} · git ${git}`)(perSession(row)),
          values: { ms: (row.session_ms?.median ?? null) },
        })),
      });
    },
    'routes'(figure) {
      const row = sequential(sessions.filter(item => inEnv(item) && item.repo === state.repo)).find(item => item.mode === 'C2');
      if (!row) return empty(figure);
      segments(figure, { parts: [
        { label: '데몬이 직접 답함', value: perSession(row).native },
        { label: '넘겨서 git이 실행', value: perSession(row).fallback, color: 'var(--muted-mark)', ink: true },
      ] });
    },
    'process-count'(figure) {
      const rows = MODE_ORDER.map(mode => sessionProcs(env().os, mode, env().defender, state.repo)).filter(Boolean);
      if (!rows.length) return empty(figure);
      bars(figure, {
        unit: '개', labelWidth: 280, axisTitle: '세션 하나에서 새로 만든 프로세스',
        series: [{ key: 'n', label: '프로세스' }],
        rows: rows.map(row => ({ label: MODES[row.mode] ?? row.mode, code: false, values: { n: row.total },
          sub: Object.entries(row.by_image ?? {}).map(([name, count]) => `${name} ${count}`).join(' · ') })),
      });
    },
    'sim-delay'(figure) {
      const rows = simulator.filter(row => row.model === 'v1' && row.subject.kind === 'session' && row.subject.calls === 'read-loop');
      const delays = [...new Set(rows.map(row => row.delay_ms))].sort((a, b) => a - b);
      if (delays.length < 2) return empty(figure);
      const modes = MODE_ORDER.filter(mode => rows.some(row => row.subject.mode === mode));
      lines(figure, {
        x: delays, xTitle: '프로세스 하나에 붙인 지연 (ms)', unit: '초',
        series: modes.map(mode => ({
          key: mode, label: MODES[mode],
          values: delays.map(delay => {
            const hit = rows.find(row => row.subject.mode === mode && row.delay_ms === delay);
            return (hit?.ms?.median ?? null) === null ? null : hit.ms.median / 1000;
          }),
        })),
      });
    },
    'sim-profiles'(figure) {
      const rows = simulator.filter(row => row.model === 'v2' && row.subject.kind === 'session' && row.subject.calls === 'read-loop');
      const profiles = ['P0x', 'P1', 'P1b', 'P2'].filter(id => rows.some(row => profileId(row.profile) === id));
      if (!profiles.length) return empty(figure);
      const modes = MODE_ORDER.filter(mode => rows.some(row => row.subject.mode === mode));
      bars(figure, {
        labelWidth: 200, axisTitle: '세션 시간 (ms, 중앙값)',
        series: modes.map(mode => ({ key: mode, label: MODES[mode] })),
        rows: profiles.map(id => ({
          label: PROFILE_NAMES[id] ?? id, code: false,
          values: Object.fromEntries(modes.map(mode => [mode,
            rows.find(row => profileId(row.profile) === id && row.subject.mode === mode)?.ms?.median ?? null])),
        })),
      });
    },
    'submodules'(figure) {
      const rows = submodules.filter(row => inEnv(row));
      if (!rows.length) return empty(figure);
      bars(figure, { series: VARIANTS, rows: formRows(rows), axisTitle: '호출당 시간 (ms, 중앙값)' });
    },
    'concurrency'(figure) {
      const rows = sessions.filter(row => inEnv(row) && row.repo === state.repo && row.calls === 'read-loop'
        && (row.mode === 'C0' || row.mode === 'C2'));
      const levels = [...new Set(rows.map(row => row.concurrency))].sort((a, b) => a - b);
      if (levels.length < 2) return empty(figure);
      const helpers = [...new Set(rows.filter(row => row.mode === 'C2').map(row => row.helpers))].sort((a, b) => a - b);
      const series = [{ key: 'C0', label: 'git 실행' }, ...helpers.map(count => ({ key: `C2-${count}`, label: `helper ${count}개` }))];
      bars(figure, {
        labelWidth: 160, axisTitle: '세션 시간 (ms, 중앙값)', series,
        rows: levels.map(level => ({
          label: `동시 호출 ${level}`, code: false,
          values: Object.fromEntries(series.map(item => {
            const hit = rows.find(row => row.concurrency === level && (item.key === 'C0'
              ? row.mode === 'C0' : row.mode === 'C2' && `C2-${row.helpers}` === item.key));
            return [item.key, hit?.session_ms?.median ?? null];
          })),
        })),
      });
    },
    'status-access'(figure) {
      // PR #61의 측정: 수정 5개 + 미추적 2개 상태에서 status --porcelain=v2 -b 한 번의 stat 호출 수(Linux shim 기록).
      bars(figure, {
        unit: '회', labelWidth: 200, axisTitle: 'status 한 번의 stat 호출 수',
        series: [{ key: 'git', label: 'git 기본' }, { key: 'tuned', label: 'git + fsmonitor + untracked cache' }, { key: 'gitd', label: 'gitd' }],
        rows: [
          { label: 'cargo (추적 파일 3,102개)', code: false, values: { git: 4896, tuned: 135, gitd: 5046 } },
          { label: 'rust (추적 파일 65,294개)', code: false, values: { git: 70534, tuned: 288, gitd: 70553 } },
        ],
      });
    },
    'status-phases'(figure) {
      // R12의 측정: Windows 러너, 기본 보호, 정착시킨 cargo(추적 3,102개, 디렉터리 1,649개). 단계별 5회 진단의 중앙값.
      const { SERIES } = window.GitdCharts;
      bars(figure, {
        unit: 'ms', labelWidth: 200, axisTitle: 'status 한 번에서 단계가 쓴 시간 (ms, 중앙값)',
        series: [{ key: 'git', label: 'git', color: SERIES[0] }, { key: 'gitd', label: 'gitd', color: SERIES[2] }],
        rows: [
          ['저장소 열기와 설정', 28.51, 1.50], ['index 읽기', 0.99, 1.14], ['추적 파일 확인', 23.07, 43.90],
          ['미추적 파일 탐색', 4.90, 75.50], ['HEAD와 index 비교', 1.05, 6.61], ['전체', 58.7, 87.7],
        ].map(([label, git, gitd]) => ({ label, code: false, values: { git, gitd } })),
      });
    },
  };
  const PROFILE_NAMES = { P0x: 'P0′ (비용 0, 틀만)', P1: 'P1 (Defender 수준)', P1b: 'P1b (Defender 위쪽 값)', P2: 'P2 (무거운 환경 가정)' };

  function render(figure) {
    const draw = charts[figure.dataset.chart];
    if (draw) draw(figure);
  }
  function renderScoped() { document.querySelectorAll('figure.viz[data-chart][data-scoped]').forEach(render); }

  // ---------- 숫자 채우기 ----------
  function fill() {
    const meta = data.meta ?? {};
    const set = (name, text) => document.querySelectorAll(`[data-meta="${name}"]`).forEach(node => {
      if (text === undefined || text === null) return;
      if (node.tagName === 'A') node.href = text; else node.textContent = text;
    });
    set('date', meta.date);
    set('commit', meta.commit?.slice(0, 7));
    set('run', meta.run_url);
    set('git-windows', meta.runners?.windows?.git);
    set('git-ubuntu', meta.runners?.ubuntu?.git);

    // data-pick="forms:windows:off:cargo:rev-parse HEAD:helper" 처럼 값을 짚어 넣는다.
    for (const node of document.querySelectorAll('[data-pick]')) {
      const [kind, os, defender, repo, name, key] = node.dataset.pick.split('|');
      const match = row => row.os === os && String(row.defender ?? 'none') === defender && row.repo === repo;
      let value = null;
      if (kind === 'form') value = median(forms.find(row => match(row) && row.form === name)?.variants[key]);
      if (kind === 'session') value = sequential(sessions.filter(match)).find(row => row.mode === name)?.session_ms?.median ?? null;
      if (kind === 'procs') {
        const audit = sessionProcs(os, name, defender === 'none' ? null : defender, repo);
        value = audit ? audit.total * (48 / (audit.n_calls ?? 48)) : null;
      }
      node.textContent = num(value, kind === 'procs' || kind === 'session');
    }
    // data-sim="C0": 프로세스당 1초를 붙인 모사(v1)에서 읽기 호출열 세션의 초.
    for (const node of document.querySelectorAll('[data-sim]')) {
      const hit = simulator.find(row => row.model === 'v1' && row.delay_ms === 1000 && row.subject.kind === 'session'
        && row.subject.calls === 'read-loop' && row.subject.mode === node.dataset.sim);
      node.textContent = num((hit?.ms?.median ?? null) === null ? null : hit.ms.median / 1000);
    }
  }

  // ---------- 사내 PC 투영 ----------
  function projection() {
    const form = document.querySelector('[data-projection]');
    if (!form) return;
    const input = form.querySelector('input');
    const out = form.querySelector('tbody');
    const base = sequential(sessions.filter(row => row.os === 'windows' && row.defender === 'off' && row.repo === 'cargo'));
    const update = () => {
      const tax = Math.max(0, Number(input.value) || 0);
      out.replaceChildren();
      for (const mode of MODE_ORDER) {
        const row = base.find(item => item.mode === mode);
        // 프로세스 수는 호출 48건짜리 세션 하나로 맞춘다. conhost도 프로세스 하나로 센다.
        const audit = sessionProcs('windows', mode, 'off', 'cargo');
        const measured = row?.session_ms?.median ?? null;
        if (measured === null || !audit) continue;
        const spawned = audit.total * (48 / (audit.n_calls ?? 48));
        const tr = document.createElement('tr');
        const cells = [MODES[mode], num(spawned, true), num(measured, true), num((measured + spawned * tax) / 1000)];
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
  projection();
})();
