// 보고서의 차트. <figure data-chart="이름">마다 함수 하나가 데이터에서 행을 골라 그린다.
(() => {
  'use strict';

  const { bars, lines, segments, empty, SERIES } = window.GitdCharts;
  const D = window.GitdData;
  const { VARIANTS, MODES, MODE_ORDER, PROFILES, state, env, inEnv, median } = D;

  const ROUTE_NOTES = {
    fallback: '데몬이 넘겨서 호출자가 git을 실행함',
    git: '클라이언트가 묻지 않고 git을 실행함',
  };
  function formRows(rows, sub) {
    return rows.map(row => ({
      label: row.form,
      sub: sub(row),
      values: { git: median(row.variants.git), gitc: median(row.variants.gitc), helper: median(row.variants.helper) },
      notes: { gitc: ROUTE_NOTES[row.variants.gitc?.route], helper: ROUTE_NOTES[row.variants.helper?.route] },
      n: D.fewest(VARIANTS.map(item => row.variants[item.key]?.n)),
    }));
  }
  const scoped = rows => rows.filter(row => inEnv(row) && row.repo === state.repo);
  const PER_CALL = '호출당 시간 (ms, 중앙값)';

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
    // 분류는 예측이 아니라 계측한 경로로 한다. 직접 처리 형태라도 저장소 조건 때문에 넘길 수 있다.
    'forms-native'(figure) {
      const rows = scoped(D.forms).filter(D.direct);
      if (!rows.length) return empty(figure);
      bars(figure, { series: VARIANTS, rows: formRows(rows, () => undefined), axisTitle: PER_CALL });
    },
    'forms-fallback'(figure) {
      const rows = scoped(D.forms).filter(row => !D.direct(row));
      if (!rows.length) return empty(figure, '이 조건에서는 넘긴 호출이 없다.');
      const sub = row => (row.expect === 'native' ? '직접 처리 형태지만 이 조건에서는 넘김' : '넘기는 호출');
      bars(figure, { series: VARIANTS, rows: formRows(rows, sub), axisTitle: PER_CALL });
    },
    'sessions'(figure) {
      const rows = D.sequential(scoped(D.sessions));
      if (!rows.length) return empty(figure);
      bars(figure, {
        labelWidth: 280, axisTitle: '세션 시간 (ms, 중앙값)',
        series: [{ key: 'ms', label: '세션 시간' }],
        rows: rows.map(row => ({
          label: MODES[row.mode] ?? row.mode, code: false,
          sub: (({ native, fallback, git }) => `직접 ${native} · 넘김 ${fallback} · git ${git}`)(D.perSession(row)),
          values: { ms: row.session_ms?.median ?? null },
          n: row.session_ms?.n,
        })),
      });
    },
    'routes'(figure) {
      const row = D.sequential(scoped(D.sessions)).find(item => item.mode === 'C2');
      if (!row) return empty(figure);
      const split = D.perSession(row);
      segments(figure, { parts: [
        { label: '데몬이 직접 답함', value: split.native },
        { label: '넘겨서 git이 실행', value: split.fallback, color: 'var(--muted-mark)', ink: true },
      ] });
    },
    'process-count'(figure) {
      const rows = MODE_ORDER.map(mode => [mode, D.sessionProcs(env().os, mode, env().defender, state.repo)]).filter(([, hit]) => hit);
      if (!rows.length) return empty(figure, '이 조건에서는 프로세스 수를 세지 못했다.');
      bars(figure, {
        unit: '개', labelWidth: 280, axisTitle: '세션 하나에서 새로 만든 프로세스',
        series: [{ key: 'n', label: '프로세스' }],
        rows: rows.map(([mode, hit]) => ({
          label: MODES[mode] ?? mode, code: false, values: { n: hit.total },
          sub: Object.entries(hit.by_image).map(([name, count]) => `${name} ${Math.round(count)}`).join(' · '),
        })),
      });
    },
    'sim-delay'(figure) {
      const rows = D.simulator.filter(row => row.model === 'v1' && row.subject.kind === 'session' && row.subject.calls === 'read-loop');
      const delays = [...new Set(rows.map(row => row.delay_ms))].sort((a, b) => a - b);
      if (delays.length < 2) return empty(figure);
      const modes = MODE_ORDER.filter(mode => rows.some(row => row.subject.mode === mode));
      lines(figure, {
        x: delays, xTitle: '프로세스 하나에 붙인 지연 (ms)', unit: '초', samples: rows.map(row => row.ms?.n),
        series: modes.map(mode => ({
          key: mode, label: MODES[mode],
          values: delays.map(delay => {
            const hit = rows.find(row => row.subject.mode === mode && row.delay_ms === delay);
            return typeof hit?.ms?.median === 'number' ? hit.ms.median / 1000 : null;
          }),
        })),
      });
    },
    // 프로파일은 잡이 서로 달라서, 기준선(모사기 없음)은 P0′과 같은 잡에서 잰 값을 쓴다.
    'sim-profiles'(figure) {
      const modes = MODE_ORDER.filter(mode => PROFILES.some(profile => D.simSession('v2', profile.id, mode)));
      if (!modes.length) return empty(figure);
      const seconds = value => (typeof value === 'number' ? value / 1000 : null);
      const pick = (profile, read) => Object.fromEntries(modes.map(mode => [mode, read(D.simSession('v2', profile, mode))]));
      const rows = [{
        label: '모사기 없음', code: false, sub: 'P0′과 같은 잡에서 잰 기준선',
        values: pick('P0x', hit => seconds(hit?.baseline_ms)),
      }, ...PROFILES.filter(profile => modes.some(mode => D.simSession('v2', profile.id, mode))).map(profile => ({
        label: profile.label, code: false,
        values: pick(profile.id, hit => seconds(hit?.ms?.median)),
        n: D.fewest(modes.map(mode => D.simSession('v2', profile.id, mode)?.ms?.n)),
      }))];
      bars(figure, { unit: '초', labelWidth: 200, axisTitle: '세션 시간 (초, 중앙값)', series: modes.map(mode => ({ key: mode, label: MODES[mode] })), rows });
    },
    // data-forms="submodule"이면 submodule status만, "status"면 나머지(status와 diff)를 그린다.
    'submodules'(figure) {
      const own = figure.dataset.forms === 'submodule';
      const rows = D.submodules.filter(row => inEnv(row) && (row.form === 'submodule status') === own);
      if (!rows.length) {
        const cut = (D.meta.missing ?? []).some(cell => cell.includes('submodules') && cell.includes(D.env().os) && cell.endsWith(`-${D.env().defender}`));
        return empty(figure, cut ? '이 조건은 측정 잡이 제한 시간 20분에 걸려 끝나지 못했다. 값이 없다.' : undefined);
      }
      const sub = row => [D.stateName(row.state), D.direct(row) ? null : '이 조건에서는 넘김'].filter(Boolean).join(' · ');
      bars(figure, { series: VARIANTS, rows: formRows(rows, sub), axisTitle: PER_CALL });
    },
    // 같은 잡에서 잰 git 실행과 helper를 한 줄에 둔다. 줄이 다르면 러너가 다르다.
    'concurrency'(figure) {
      const rows = scoped(D.sessions).filter(row => row.calls === 'read-loop' && (row.mode === 'C0' || row.mode === 'C2'));
      const cells = [...new Map(rows.map(row => [`${row.concurrency}:${row.helpers}`, row])).values()]
        .sort((a, b) => a.concurrency - b.concurrency || a.helpers - b.helpers);
      if (cells.length < 2) return empty(figure);
      const at = (cell, mode) => rows.find(row => row.concurrency === cell.concurrency && row.helpers === cell.helpers && row.mode === mode);
      bars(figure, {
        labelWidth: 200, axisTitle: '세션 시간 (ms, 중앙값)',
        series: [{ key: 'C0', label: 'git 실행' }, { key: 'C2', label: 'helper (stdio)', color: SERIES[2] }],
        rows: cells.map(cell => ({
          label: `동시 호출 ${cell.concurrency}건`, sub: `helper 상한 ${cell.helpers}개`, code: false,
          values: { C0: at(cell, 'C0')?.session_ms?.median ?? null, C2: at(cell, 'C2')?.session_ms?.median ?? null },
          n: D.fewest([at(cell, 'C0')?.session_ms?.n, at(cell, 'C2')?.session_ms?.n]),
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

  window.GitdFigures = charts;
})();
