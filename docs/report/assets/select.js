// 보고서 데이터(data/bundle.js)에서 행을 고르는 함수와 이름표.
// 차트(figures.js)와 숫자 채우기(report.js)가 같이 쓴다. 데이터 파일의 모양은 data/README.md에 있다.
(() => {
  'use strict';

  const data = window.GITD_REPORT_DATA ?? {};
  const forms = data.forms ?? [];
  const sessions = data.sessions ?? [];
  const simulator = data.simulator ?? [];
  const processes = data.processes ?? [];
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
  const PROFILES = [
    { id: 'P0x', label: 'P0′ (비용 0, 틀만)' },
    { id: 'P1', label: 'P1 (Defender 수준)' },
    { id: 'P1b', label: 'P1b (Defender 위쪽 값)' },
    { id: 'P2', label: 'P2 (무거운 환경 가정)' },
  ];
  const profileId = name => String(name ?? '').replace(/[′']/g, 'x');

  // 결과 절의 차트가 같이 보는 조건.
  const ENVS = [
    { id: 'win-off', label: 'Windows · Defender 끔', os: 'windows', defender: 'off' },
    { id: 'win-on', label: 'Windows · Defender 켬', os: 'windows', defender: 'on' },
    { id: 'linux', label: 'Linux', os: 'ubuntu', defender: null },
  ];
  const state = { env: 'win-off', repo: 'cargo' };
  const env = () => ENVS.find(item => item.id === state.env);
  const inEnv = row => row.os === env().os && (row.defender ?? null) === env().defender;

  const median = variant => (variant && typeof variant.median_ms === 'number' ? variant.median_ms : null);
  // 계측한 경로. helper가 답했으면 그것을, 없으면 gitc의 것을 본다. 예측(expect)은 쓰지 않는다.
  const route = row => row.variants?.helper?.route ?? row.variants?.gitc?.route ?? null;
  const direct = row => route(row) === 'native';
  const fewest = counts => {
    const known = counts.filter(n => typeof n === 'number' && n > 0);
    return known.length ? Math.min(...known) : null;
  };
  const stateName = id => ({ clean: '깨끗한 상태', 'dirty-one': '서브모듈 하나에 파일 수정' }[id] ?? id);

  // 차례로 보낸 읽기 호출열의 세션. 방식마다 한 행(helper 상한은 가장 작은 것)만 남긴다.
  function sequential(rows) {
    const picked = new Map();
    for (const row of rows.filter(item => item.calls === 'read-loop' && item.concurrency === 1)
      .sort((a, b) => (a.helpers ?? 1) - (b.helpers ?? 1))) {
      if (!picked.has(row.mode)) picked.set(row.mode, row);
    }
    return [...picked.values()].sort((a, b) => MODE_ORDER.indexOf(a.mode) - MODE_ORDER.indexOf(b.mode));
  }
  // routes는 여러 세션의 합이라서 세션 하나의 호출 수에 맞춘다.
  function perSession(row) {
    const sum = row.routes.native + row.routes.fallback + row.routes.git;
    const scale = sum ? (row.n_calls ?? sum) / sum : 0;
    return {
      native: Math.round(row.routes.native * scale),
      fallback: Math.round(row.routes.fallback * scale),
      git: Math.round(row.routes.git * scale),
    };
  }
  // 읽기 호출열 세션 하나가 새로 만든 프로세스. 세지 못한 행(total이 null)은 없는 것으로 본다.
  function sessionProcs(os, mode, defender, repo) {
    const row = processes.find(item => item.os === os && item.mode === mode
      && item.subject?.kind === 'session' && item.subject?.calls === 'read-loop' && item.subject?.repo === repo
      && (item.defender ?? null) === (defender ?? null));
    if (!row || typeof row.total !== 'number') return null;
    return { total: row.total * (48 / (row.n_calls ?? 48)), by_image: row.by_image ?? {} };
  }
  // 모사기에서 읽기 호출열 세션 한 행. profile은 'delay-1000ms'나 'P2' 같은 이름.
  const simSession = (model, profile, mode) => simulator.find(row => row.model === model
    && row.subject.kind === 'session' && row.subject.calls === 'read-loop' && row.subject.mode === mode
    && (profileId(row.profile) === profile || row.profile === profile));

  window.GitdData = {
    meta: data.meta ?? {}, forms, sessions, simulator, processes, submodules,
    VARIANTS, MODES, MODE_ORDER, PROFILES, ENVS, state, env, inEnv,
    median, route, direct, fewest, stateName, profileId, sequential, perSession, sessionProcs, simSession,
  };
})();
