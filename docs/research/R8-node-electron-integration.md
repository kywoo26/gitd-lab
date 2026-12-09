# R8. Node·Electron에서 git 엔진을 쓰는 방식: 패키지, 실제 앱, 애드온 대 데몬 대 cat-file 풀

- 조사일: 2026-12-10. 버전과 날짜는 이날 npm registry, crates.io API, `gh api`, 릴리스 페이지, 받은 소스에서 확인한 값이다. 기억에만 의존한 값은 쓰지 않았다.
- 근거 표기: URL, 또는 `저장소@태그:파일:줄`. 확인하지 못한 것은 "미확인", 내 추론은 "추정", 이번에 직접 돌려 본 것은 "로컬 실험"이라고 적었다.
- 읽은 소스(전부 `.scratch/r8/` 아래, 받은 clone마다 `git remote set-url --push origin DISABLED_no_push` 적용, 받은 저장소의 스크립트는 실행하지 않음):
  - `.scratch/r8/a/`: simple-git, dugite, isomorphic-git, es-git, napi-rs/simple-git 류, party-stack, hologit, gitsheets
  - `.scratch/r8/b/`: vscode(1.150.0), desktop(release-3.7.2), dugite(v3.3.3), gitbutler(release/0.23.5)
  - `.scratch/r8/c/`: napi-rs(napi-v3.17.0), electron-builder(26.18.1), electron-forge(v8.0.1), tokio(1.54.1), interprocess(2.4.11)
- 작성 방식: 조사 세 갈래(패키지, 앱과 호출 패턴, 애드온과 데몬 조건)를 보조 에이전트가 나눠 읽고 노트(`.scratch/r8/notes-A.md`, `notes-B.md`, `notes-C.md`)를 남겼다. 이 문서는 내가 그 노트를 읽어 합쳤고, 아래 항목은 소스에서 직접 다시 확인했다.
  - VS Code `status` 인자와 `GIT_OPTIONAL_LOCKS`가 `status`에만 붙는 것: `vscode@1.150.0:extensions/git/src/git.ts:2942-2960`, grep 결과 이 한 곳뿐
  - GitHub Desktop `status` 인자: `desktop@release-3.7.2:app/src/lib/git/status.ts:211-218`
  - electron-builder의 기본 서명 대상이 `.exe`뿐인 것: `electron-builder@26.18.1:packages/app-builder-lib/src/winPackager.ts:238-253`
  - napi-rs 코드 생성이 `unsafe`를 낸다: `napi-rs@napi-v3.17.0:crates/backend/src/codegen/fn.rs:111,243`
  - GitKraken 12.7.0 릴리스 노트: https://help.gitkraken.com/release-notes/current/
  - 장수 `cat-file`과 `check-ignore`의 동작(부록 A)
  - 나머지는 보조 에이전트의 판독이며 문서 안의 인용으로 되짚을 수 있게 적었다. 그 중 WebFetch 요약에서 온 인용은 "WebFetch 요약"이라고 표시했다.
- 조사 중 사고 기록: 보조 에이전트 하나가 `gh api -f ...`(기본 POST)로 `desktop/dugite`에 이슈 생성 요청을 한 번 보냈다. 제목 누락으로 HTTP 422 거부되어 만들어지지 않았다(해당 에이전트 보고와 `notes-A.md` 머리). 다른 원격 쓰기는 없다. 통지를 받은 뒤 남은 `gh api`는 `-X GET`으로만 호출하도록 모든 보조 에이전트에 다시 전했다.

---

## 0. 결론 먼저

### 0.1 권고

**데몬으로 시작하고, TS 클라이언트는 처음부터 전송 계층을 갈아 끼울 수 있게 만든다. 애드온은 사내 PC 프로브가 "데몬 exe를 띄울 수 없거나 비용이 크다"고 보일 때 옮긴다. 장수 `cat-file --batch` 풀은 단독 대안이 못 되고, 데몬이 없을 때의 보조 경로 정도다.** 근거는 4개다.

1. **IPC 지연 차이는 판단을 가르지 못한다(추정).** 조사한 공개 자료에서 named pipe 왕복은 작은 메시지에서 µs에서 ms 수준이고(7.3절의 nng, ASP.NET 측정), 앱이 줄이려는 것은 프로세스당 수십 ms에서 1초다. 애드온과 데몬의 순서는 지연이 아니라 장애 격리, 배포, 보안 제품과의 상호작용으로 갈린다. DESIGN.md의 "IPC를 뺀 상한" 측정이 이 가정을 직접 시험한다.
2. **애드온은 크래시가 앱과 한 몸이다.** napi-rs는 Rust panic을 기본으로 JS 예외로 바꾸지 않고(`#[napi(catch_unwind)]` 옵트인과 `panic = "unwind"` 필요), 세그폴트나 abort는 프로세스 전체 사망이다(4.5절). 엔진이 신생(gix 읽기 범위, R3)이고 사내 저장소 조건이 다양한 시제품 단계에서 이 위험을 앱 메인 프로세스에 직접 얹기는 이르다. 격리하려고 `utilityProcess`에 넣으면 프로세스 1개가 돌아와 데몬과 프로세스 수가 같아진다(4.5절).
3. **애드온에는 데몬에 없는 보안 제품 접점이 하나 더 있다.** `.node`는 DLL이라 서명, `asar` 처리, WDAC/AppLocker 규칙과 엮인다(4.3절). 반면 데몬 exe도 서명과 허용이 필요하므로 이 접점이 없다는 말은 아니다. 둘 다 사내 보안팀 절차를 거쳐야 하고, 어느 쪽이 쉬운지는 공개 자료로 알 수 없다(미확인). 이것이 프로브가 필요한 이유다.
4. **cat-file 풀로는 가장 비싼 호출을 못 줄인다.** VS Code와 GitHub Desktop의 새로고침 한 번을 이루는 호출은 `status`, `for-each-ref`, `config --get`, `log`, `diff` 계열이고(3절), `cat-file --batch`는 객체 읽기만 한다. 풀이 줄이는 것은 `git:` 문서 읽기(`ls-tree -l`, `cat-file -s`, `show`) 일부다.

### 0.2 옮기는 조건과 반대 방향(자세한 것은 8절)

- 데몬 → 애드온: (a) 사내에서 데몬 exe 기동이 허용되지 않거나 서명, 허용 절차를 통과하지 못할 때, (b) 프로브에서 데몬 기동 비용에 일일 기동 횟수를 곱한 값이 읽기 호출에서 아끼는 시간을 넘고 앱 시작 때 미리 띄워도 해소되지 않을 때, (c) 앱이 단일 제품이고 업데이트 중 데몬 exe 잠김이 반복해서 문제일 때.
- 애드온 → 데몬: 현장에서 엔진 크래시나 패닉이 보고되거나, 둘 이상의 앱·셸·에이전트가 같은 엔진을 공유해야 하거나, 업데이트 중 `.node` 잠김이 문제가 될 때.

### 0.3 "직접 처리하는 형태"의 우선순위(3.4절의 요약)

1. `status`(VS Code `status -z -uall`, Desktop `--no-optional-locks status --untracked-files=all --branch --porcelain=2 -z`). 가장 빈번하고 가장 비싸다.
2. `for-each-ref` 두 가지 포맷(upstream 정보와 refs 목록). VS Code 새로고침마다 2회.
3. 객체 읽기: `show --textconv <ref>:<path>`, `ls-tree -l`, `ls-files --stage`, `cat-file -s`. 열린 문서 수에 비례해 증폭된다.
4. 설정 한 줄 조회와 `rev-parse --git-dir/--show-toplevel`. 새로고침마다 반복되는데 답이 거의 안 바뀐다.
5. `log`(고정 `--format`), `check-ignore -v -z --stdin`, `diff --name-status/--raw --numstat`, `blame --incremental`은 그 뒤.
6. 쓰기와 네트워크는 위임.

단, 이것은 VS Code와 GitHub Desktop의 호출이다. **사내 앱의 실제 호출 로그가 이 순위의 입력이어야 한다**(8.3절).

---

## 1. 기존 패키지(할 일 1)

방식 기호: S=spawn, N=네이티브 애드온, J=순수 JS, W=wasm, P=상주 자식 프로세스. 날짜는 npm 최신 버전 게시일이다.

| 패키지 | 방식 | 유지 상태 | Windows | Electron 문제 | 범위와 hook |
|---|---|---|---|---|---|
| simple-git 4.3.0 | S. 작업마다 `spawn`, 동시 5개(`git-js@c6820e3:simple-git/src/lib/runners/git-executor-chain.ts:212`, `.../utils/simple-git-options.ts:5`) | 2026-12-08, 저장소 활발 | git은 별도 설치 | ENOENT(#342), asar 패키징(#369), 모두 2018~2020 closed | git CLI 전부(`raw`). hook은 git이 실행. 배치·상주 없음 |
| dugite 3.3.3 | S. `execFile`/`spawn`(`dugite@e4098e0:lib/exec.ts:150`, `lib/spawn.ts:27`). git 번들 | 2026-11-10 | postinstall로 dugite-native를 내려받음. win-x64 압축 47MB(`gh api repos/desktop/dugite-native/releases/latest`) | `app.asar`를 `app.asar.unpacked`로 바꾸는 코드(`lib/git-environment.ts:24`). #96(2017, open) | git CLI 전부. 배치 없음 |
| nodegit 0.28.0-alpha.38 | N. libgit2 + NAN | **GitHub archived**. README: "NodeGit is no longer maintained"(https://github.com/nodegit/nodegit, 문구 커밋 2026-11-12). npm `latest`는 0.27.0(2020), `next`가 alpha.38(2026-04-23) | S3 prebuilt, Electron용은 "항상은 아님"(README 가이드) | context-aware 아님(#1774 open), #1783, #1746, #1873 | libgit2 전체. hook 없음 |
| @figma/nodegit 0.28.0-figma.10, @readme/nodegit 3.3.1, @swimlane/nodegit 2.0.11 | N. 포크 | 2026-11-16, 2026-12-01, 2026-10-05 | **@readme, @swimlane의 prebuilds에 win32 없음**(tarball 파일 목록), @figma는 미확인 | 미확인 | nodegit과 동일 |
| isomorphic-git 1.45.7 | J | 2026-12-09, 자원봉사 2명(`isomorphic-git@75f2394:README.md`) | 해당 없음 | 대형 저장소 문제(#2017), renderer 오류(#1452) | status, log, readBlob, walk 있음. **diff 출력, blame, gc, rebase, worktree 없음**. `.git/hooks`는 실행하지 않고 `onPrePush` 같은 콜백만 |
| @napi-rs/simple-git 1.2.0 | N. napi-rs + Rust `git2` 0.21(**gix 아님**, `simple-git@ef0a3df:Cargo.toml:11`) | 2026-09-21 | win32 x64, ia32, arm64 | 전용 이슈 못 찾음 | status, blame, diff→patch, revwalk, find*. hook 없음 |
| es-git 0.7.0 | N. napi-rs + `git2` 0.20.4 | 2026-05-17, push 2026-10-14 | win32 x64, arm64 | 문서에 Electron 언급 없음 | blame, diff, status, revparse, rebase, worktree 등 넓음. sparse 미지원(#232). 주의: npm에 `1.0.0-security`라는 214바이트 스텁 버전이 있다(`latest` 아님). 범위가 아닌 정확한 버전으로 고정할 것 |
| @party-stack/gitoxide 0.2.1 | N. napi-rs + **gix** | 2026-12-08, 생성 3일, 1인 프로젝트 | win32 x64만(4.95MB) | 미확인 | resolve, log, merge-base, read_file, changed_files. **status, blame, index 없음**(`party-stack@cc9a30f:packages/gitoxide/src/lib.rs`) |
| weavatrix-git 0.3.4 | P. Rust 바이너리를 Node가 골라 실행하는 MCP stdio 서버, 자체 구현 | 2026-09-04, stars 0, 1인 | win32 x64 | 해당 없음 | 읽기 전용(head, history, tree diff, tracked status). unified diff와 blame 없음 |
| wasm-git 0.0.17 | W. libgit2 → wasm, NODEFS | 2026-07-17, push 2026-10-18 | 해당 없음 | 미확인 | libgit2 `lg2` CLI 형태. hook 없음. 성능 수치 미확인 |
| `cat-file --batch` 상주 래퍼 | - | **Node 패키지를 npm과 GitHub 검색에서 찾지 못함** | - | - | simple-git #1048(제안, 2025-08-16 자동 close, 구현 없음)만 있다 |

그 밖에 확인한 것: `@hologit/holo-tree`, `@gitsheets/core-napi`(gix 기반이지만 트리 조작·레코드 저장용), `githarbor-rs`(포지 API 중심), `@modootoday/arks`(Rust git 호환 CLI이고 "daemon"은 `git://` 서버), `@foss.global/gitmanager`(Rust를 stdio로 제어하는 bare 저장소 관리용). 모두 범용 읽기 엔진이 아니다. 세부는 `notes-A.md` 8절.

**읽는 법.**

- 호출마다 프로세스를 줄여 주는 기성품은 없다. spawn 계열(simple-git, dugite)은 "더 나은 래퍼"일 뿐이고, 인프로세스 계열(nodegit, napi-rs/simple-git, es-git, isomorphic-git)은 hook을 실행하지 않는 libgit2 또는 JS 구현이다. libgit2의 hook 지원 PR #3824는 merge되지 않고 closed다(https://github.com/libgit2/libgit2/pull/3824; "공식 문서에 hook 미실행이 적혀 있다"는 문장 자체는 못 찾았고 이 PR 상태에서 읽은 것이다).
- **gix를 napi로 감싼 것은 가장 가까운 선례(@party-stack/gitoxide)지만 신생이고 범위가 좁다.** 우리 엔진은 새로 만드는 것이다.
- 공개 수치는 대부분 macOS 소규모 저장소다. es-git 벤치(MacBook Pro 14", M2 Pro, 자기 자신의 저장소)는 rev-parse에서 child_process 평균 11.3ms, es-git 71.8배(`es-git@326e273:benchmarks/README.md`). Windows에서 `git.exe` 1회가 약 60~70ms라는 수치는 weavatrix-git 자체 벤치(2,000커밋 fixture, 작성자 측정, 안티바이러스 상태 미기재)가 유일하다(https://github.com/Weavatrix/weavatrix-git/blob/main/BENCHMARKS.md). 신뢰도가 낮아 비교 기준으로만 쓴다. 보안 프로그램 아래의 수치는 R1과 같이 공개 자료가 없다.
- libgit2 `git_status_list`가 CLI보다 느린 대형 저장소 보고가 있다(#4230, 작성자 측정, 2017, gentoo 저장소 파일 99,540개에서 `git status --short` 0.257초 대 libgit2 0.626초). 현재 버전 수치는 미확인(https://github.com/libgit2/libgit2/issues/4230).

---

## 2. 실제 앱의 git 사용 방식(할 일 2)

| 항목 | VS Code git 확장 | GitHub Desktop | GitKraken | GitButler(Tauri, 비교) |
|---|---|---|---|---|
| 프로세스 모델 | 명령마다 `cp.spawn(this.path, args, options)`, `vscode@1.150.0:extensions/git/src/git.ts:736` | 명령마다 dugite `execFile`(`dugite@v3.3.3:lib/exec.ts:150`), 스트림은 `spawn` | **12.7.0(2026-11-17)부터 모든 Git 작업을 git 실행 파일로**. 풀 여부는 미확인 | 읽기는 gix 인프로세스, fetch/push와 hook만 CLI |
| 동시성 | git 전역 큐 없음. `@throttle`로 중복 호출을 합침(`decorators.ts:39-68`). 초기 상태 스캔만 5개 제한(`model.ts:330,784`) | 저장소별 읽기·쓰기 큐(읽기끼리 공존)(`app/src/lib/git/repository-operation.ts:786-840`). ahead/behind는 동시 1개 | 미확인 | 미확인 |
| 디바운스 | 변경 → 1000ms 디바운스 → idle과 포커스 대기 → status → 5000ms 쿨다운(`repository.ts:3302-3312`) | 포커스 시 선택 저장소 refresh(`app/src/ui/index.tsx:372-383`), 비선택 저장소 15분 주기 | 미확인 | notify + 디바운서, Windows 틱 250ms(`gitbutler-filemonitor/src/file_monitor.rs:20-38`) |
| 파일 감시 | 작업트리 `**` + `.git` 1단계(`repository.ts:971-995`) | 작업트리 감시자 **미발견**(grep) | 있음(12.3.0 "file watcher" 항목), 범위 미확인 | 있음 |
| `GIT_OPTIONAL_LOCKS` | `status`에만(`git.ts:2942`) | `status`와 읽기 컨텍스트(`repository-operation.ts:723-730`) | 미확인 | CLI 거의 안 써서 해당 적음 |
| 읽기를 git 없이 처리 | HEAD, remotes, worktrees, submodules, rebase/merge 상태, upstream ref 커밋을 파일에서 읽음(`git.ts:3068-3110, 3292-3322, 3549-3556`, `repository.ts:3221-3256`) | 거의 없음 | 미확인 | 읽기 전체 |

**GitKraken의 상태.** 릴리스 노트 12.7.0(2026-11-17): "All Git operations now run through a Git executable instead of using a built-in library for some of them." 같은 페이지에 NodeGit, libgit2라는 단어는 없다(WebFetch 요약). 블로그 "Farewell, NodeGit"(2026-11-19)는 제목만 보았고 본문은 미확인이다. 2023-08-14 공식 블로그는 이전 이유를 LFS 성능과 SSH 설정 지원이라고 쓴다(프로세스 비용 언급 없음): https://gitkraken.com/blog/gitkraken-client-migrating-from-libgit2-to-git-executable. 업계 방향은 애드온(libgit2)에서 git CLI로 이동한 쪽이 최소 한 건 있고, 반대로 GitButler는 gix를 인프로세스로 쓴다. 두 방향 모두 근거가 있다.

**VS Code 포크.**

- VSCodium: 공개 소스. git 확장 패치는 `00-ext-git-ai-coauthor-off.patch` 하나뿐이어서 호출 패턴은 upstream과 같다(`gh api repos/VSCodium/vscodium/contents/patches`). 최신 태그 1.143.17232.
- Cursor: 소스 비공개. 포럼 사용자 보고만 있다. 내장 git 확장이 `core.fsmonitor=false`, `core.hooksPath` 무효화 등을 환경변수로 주입한다는 분석(https://forum.cursor.com/t/git-hooks-silently-skipped-for-all-source-control-operations-since-3-15-6-git-extension-forces-core-hookspath-dev-null/167719, 사용자 보고, 미검증). Agents Window가 `git --no-optional-locks diff --cached --numstat -z`, `diff --name-status -z`, `rev-parse --show-toplevel`을 별도 프로세스로 실행한다는 로그도 사용자 보고다(https://forum.cursor.com/t/agents-window-gitprovider-spawns-git-without-cwd-or-git-dir-for-some-workspaces-causing-warning-not-a-git-repository-and-an-empty-scm-panel-7-of-10-sister-clones/160679). 장수 프로세스나 풀을 쓴다는 근거는 없다.
- Windsurf: 공개 자료 부족, 미확인. Positron, Theia: 존재 수준만 확인(미확인).
- GitHub Desktop 포크 `desktop-plus/desktop-plus` v3.7.2.0은 `status.ts`에 `--no-optional-locks`와 `--porcelain=2`가 그대로 있다.
- Fork는 Electron이 아니라 네이티브 앱이라는 사용자 설명이 있다(내부 스택 미확인).

**Windows 비용 대응(앱이 실제로 한 조치).**

| 조치 | VS Code | GitHub Desktop |
|---|---|---|
| 읽기를 파일에서 직접 처리 | 위 표 | 파일 존재 확인 정도(`merge.ts:140`, `cherry-pick.ts:490`) |
| 명령 합치기 | 경로 목록 청크(`splitInChunks`, `MAX_CLI_LENGTH`), `check-ignore --stdin`, `log --stdin` | `log --stdin`(작성자), `check-attr --stdin` |
| 설정 노브 | `git.autorefresh`(기본 true), `git.statusLimit`(10000), `git.untrackedChanges`, `git.ignoreSubmodules`, `git.detectSubmodules`(한도 10), `git.decorations.enabled`, `git.blame.*`, `git.autofetch`(기본 false, 180초) (`extensions/git/package.json:3325-4106`) | 사이드바 지표 설정, 백그라운드 fetch 간격은 서버 지정 |
| 큰 저장소 방어 | `statusLimit` 초과 시 child를 kill하고 "huge"로 표시해 이후 refresh를 건너뜀(`git.ts:2976-2989`) | 명시적 제한 미발견 |
| 포커스 활용 | 비포커스 시 refresh를 보류(`repository.ts:3317-3341`) | 포커스 시 refresh, 비포커스 시 지표와 PR 일시정지 |

**관련 이슈와 결론.**

- VS Code #134921 "Git can be slow to update"(open): 2021-11-30 메인테이너 댓글 "this is just the git executable taking too long to spawn/run". 구조적 해결은 없다. https://github.com/microsoft/vscode/issues/134921
- VS Code #183199(open, perf), #311642, #313760, #347044(open, 2026, 정보 부족으로 원인 단정 불가).
- VS Code #177773(closed, 2023-05-15): Windows 경로 정규식 버그로 `.git` 이벤트를 걸러내지 못해 5초마다 새로고침. 로그가 refresh 1회당 git 3개를 보여 준다. 수정으로 닫힘.
- GitHub Desktop #17193(closed 2023-08, 안티바이러스로 프로세스 폭증): 메인테이너 "antivirus software causing these issues ... whitelist" 권고 후 #13586으로 통합. #13586 closed(2024-09-18): "the majority of these cases are caused by overzealous antivirus software." #10625(open, 상위 추적), #21440(open, Azure Virtual Desktop에서 `symbolic-ref` 8.8초), #7155(open, 파일 수천 개 폐기 시 파일당 프로세스).
- 결론: **두 앱 모두 Windows 보안 소프트웨어로 spawn이 느려진 보고가 다수 있으나 구조 변경(호출 합치기, 장수 프로세스)으로 닫힌 사례는 못 찾았다.** 해결은 "AV 제외 목록"이거나 미해결이다. 공식 이슈 안에서 "프로세스 수를 줄이는 구조"를 제안한 것은 #17193 정도다.

---

## 3. 호출 패턴: 실제 인자(할 일 6)

`<...>`는 가변 값이다. 줄 번호는 `V`=`microsoft/vscode@1.150.0:extensions/git/src/`, `D`=`desktop/desktop@release-3.7.2:app/src/lib/`.

### 3.1 VS Code git 확장

| 영역 | 인자 | 줄 |
|---|---|---|
| status | `status -z -uall`(`untrackedChanges=hidden`이면 `-uno`), 조건부 `--ignore-submodules`, `--find-renames=N%`. 환경 `GIT_OPTIONAL_LOCKS=0`. stdout을 스트리밍하다 `statusLimit` 초과 시 `child.kill()` | `V git.ts:2942-2990` |
| 브랜치 상세 | `for-each-ref --format=%(refname)%00%(upstream:short)%00%(objectname)%00%(upstream:track)%00%(upstream:remotename)%00%(upstream:remoteref) [--ignore-case] refs/heads/<n> refs/remotes/<n>` | `V git.ts:3354-3395` |
| refs 전체 | `for-each-ref [--count=N] [--sort -<key>] --format %(refname)%00%(objectname)%00%(*objectname) [...] [패턴...] [--contains <c>]` | `V git.ts:3138-3175` |
| log | `-c i18n.logOutputEncoding=UTF-8 log --format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B -z [--shortstat --diff-merges=first-parent] [--reverse --ancestry-path] [--author-date-order] (<range> 또는 -n<max ?? 32>) [...] [--topo-order --decorate=full --stdin] [-- <path>]` | `V git.ts:398, 1540-1601` |
| 파일 이력 | `log --format=<COMMIT_FORMAT> -z [-n<max>] [...] [--shortstat] [--numstat] [--follow] -- <fsPath>` | `V git.ts:1613-1650` |
| 단일 커밋 | `show -s --decorate=full --shortstat --format=<COMMIT_FORMAT> -z <ref> --` | `V git.ts:3500-3507` |
| 객체 읽기 | `show --textconv <ref>:<relativePath>`(스트림). `ls-files --stage [-- <path>]` + `cat-file -s <object>`, 커밋 ref는 `ls-tree -l [-r] <treeish> [-- <path>]` | `V git.ts:1675-1756` |
| diff 텍스트 | `diff`, `diff --cached`, `diff -- <path>`, `diff <ref> -- <path>`, `diff <ref1>...<ref2> -- <path>` 등 | `V git.ts:1889-1990` |
| diff 요약 | `diff --raw --numstat --diff-filter=ADMR -z [--find-renames=N%] <ref> -- [<path>]`, `diff --name-status -z --diff-filter=ADMR [--cached] [<ref>] --`, `diff --shortstat`, `diff-tree -r --raw --numstat --diff-filter=ADMR -z ...` | `V git.ts:1992-2082` |
| check-ignore | `check-ignore -v -z --stdin`(저장소별 배치) | `V repository.ts:2711-2740` |
| config | `config --get commit.template`(새로고침마다), `config --get-all user.name`, `config -l`, `config --get <key>` | `V git.ts:3476-3480, 2309-2316, 1499-1535` |
| rev-parse | `rev-parse --show-toplevel`, `rev-parse --git-dir --git-common-dir [--show-superproject-working-tree]`(저장소 열 때) | `V git.ts:527-615` |
| blame | `blame --root --incremental [-w] [<ref>] -- <path>` | `V git.ts:2810-2822` |
| 기타 읽기 | `merge-base`, `stash list --format=%H%n%P%n%gd%n%gs%n%at%n%ct -z`, `rev-list <r1>..<r2>` | `V git.ts:2085, 3217, 3541` |

`-c i18n.logOutputEncoding=UTF-8`는 `log`, `show`, `blame`, `stash list`에 붙는다(`git.ts:1541-1545` 주석). 직접 처리할 때도 커밋 메시지를 UTF-8로 내야 한다.

### 3.2 GitHub Desktop(`dugite` 번들 git 2.56.1)

| 영역 | 인자 | 줄 |
|---|---|---|
| status | `--no-optional-locks status [--untracked-files=all] --branch --porcelain=2 -z` | `D git/status.ts:211-218` |
| 인덱스 변경 | `diff-index --cached --name-status --no-renames -z HEAD --` | `D git/diff-index.ts:82-100` |
| log | `log --date=raw [--max-count=N] [--skip=N] -z --format=%H%x00%h%x00%s%x00%b%x00%an <%ae> %ad%x00%cn <%ce> %cd%x00%P%x00%(trailers:unfold,only)%x00%D --no-show-signature --no-color ... --` | `D git/log.ts:120-175` |
| 작업트리 diff | `diff [--no-textconv] [-w] --no-ext-diff --patch-with-raw -z --no-color` + `HEAD -- <path>`(새 파일은 `--no-index -- /dev/null <path>`) | `D git/diff.ts:354-406` |
| 브랜치 | `for-each-ref --format=%00%(refname)%00%(refname:short)%00%(upstream:short)%00%(objectname)%00%(symref)%00 refs/heads refs/remotes` | `D git/for-each-ref.ts:13-45` |
| ahead/behind | `rev-list --left-right --count --end-of-options <A>...<B> --` | `D git/rev-list.ts:61-72` |
| 최근 브랜치 | `log -g --no-abbrev-commit --pretty=oneline HEAD -n 2500 --` | `D git/reflog.ts:7-30` |
| 태그 | `show-ref --tags -d` | `D git/tag.ts:46-48` |
| 심볼릭 ref | `symbolic-ref -q <ref>` | `D git/refs.ts:45-60` |
| rev-parse | `rev-parse --git-dir`(remotes 로딩마다), `rev-parse --is-bare-repository --show-cdup --git-dir`, `rev-parse --verify --end-of-options <commitish>` | `D git/remote.ts:22-26`, `D git/rev-parse.ts:26-29,99-101` |
| show | `show <rev>:<path>` | `D git/show.ts:46-52` |
| config | `config --null --get-regexp ^remote\..+\.url$`, `config -z [--global/--local] <name>`, `var GIT_AUTHOR_IDENT` | `D git/remote.ts:36-39`, `D git/config.ts:95-112`, `D git/var.ts:20-55` |
| 그 밖 | `worktree list --porcelain -z`, `submodule status --`, `stash show --raw --numstat -z ...`, `check-attr --stdin -z merge`, `merge-base -- <a> <b>` | `D git/worktree.ts:60`, `D git/submodule.ts:158-161`, `D git/stash.ts:283-295`, `D git/diff.ts:985-999`, `D git/merge.ts:100-110` |

### 3.3 호출 계기와 빈도(코드로 따라간 값은 추정 표시)

- **VS Code 새로고침 1회 = 약 4개 프로세스(추정, 코드 경로 기준).** `status()` 뒤 `_updateModelState`가 (a) `for-each-ref`(HEAD 브랜치 상세) (b) `config --get commit.template`(파일 두 개를 읽고 없을 때만) (c) `status -z -uall` (d) `for-each-ref`(refs 전체)를 돈다(`repository.ts:2986-3040`). 분리 HEAD면 +1. 실제 로그에서도 `config --get commit.template`, `for-each-ref`, `status -z -uall` 세 줄이 새로고침마다 반복됐다(VS Code #177773).
- **새로고침 계기**: 작업트리나 `.git` 변경 → 1초 디바운스 → idle과 포커스 대기 → status → 5초 쿨다운. 저장소당 이론 상한은 약 6초에 1회(추정, `repository.ts:3278-3312`). 쓰기 작업 뒤에도 같은 모델 갱신이 돈다.
- **파일 하나를 열면 약 3~4 프로세스(추정).** `check-ignore`(QuickDiff) 1개, `git:` URI 읽기의 `ls-files --stage`/`ls-tree -l`(+ `cat-file -s`)와 `show --textconv`(`fileSystemProvider.ts:216,285`). `.git` 변경 뒤에는 열린 `git:` 문서 수만큼 같은 읽기가 1.1초 디바운스 후 반복된다(`fileSystemProvider.ts:99-139`). 열린 diff 문서가 N개면 3N개로 증폭될 수 있다(추정).
- **탐색기 장식**: `@debounce(500)`으로 저장소당 `check-ignore -v -z --stdin` 1회(`decorationProvider.ts:92-120`). blame 상태표시줄: 파일×커밋 키 LRU 100개 캐시로 미스일 때만 `blame --incremental`(`blame.ts:128-153`). 주기 호출은 `git.autofetch`를 켜야 생긴다(기본 false).
- **GitHub Desktop 포커스 1회 = 약 10~15 프로세스(추정, 코드 경로 기준, 계측 아님).** `refreshRepositoryCore`가 status, `rev-parse --git-dir` + `config --get-regexp`, `for-each-ref` + `log -g -n 2500` + `symbolic-ref` + `config pull.rebase`, `log`(100개 배치), stash, author(`var`/`config`), `worktree list`, `show-ref --tags`를 돈다(`app/src/lib/stores/app-store.ts:4404-4500`, `app/src/lib/stores/git-store.ts:456-485`). 사이드바 지표는 비선택 저장소 전부에 15분마다 `status`를 순차 실행한다(`app/src/lib/stores/helpers/repository-indicator-updater.ts:6,70-130`).
- GitButler: 읽기는 프로세스 없음(`but-core/src/diff/worktree.rs:35-95`), 네트워크는 `fetch --quiet`, `push --quiet --no-verify`(`gitbutler-git/src/repository.rs:464,565`), hook은 `git hook run --ignore-missing post-checkout`(`but-core/src/hooks.rs:29-40`). **"읽기는 엔진, 쓰기·네트워크·hook은 CLI" 분업의 실사용 사례**지만 GitButler가 Windows 보안 환경에서 이득을 봤다는 근거는 없다(미확인).

### 3.4 우선순위 표

가정(추정): 보안 프로그램이 프로세스 생성과 파일 열기에 비용을 매기므로 비용은 대략 `프로세스 수 x (git 시작 + 설정·인덱스 열기)`에 비례한다. 난이도는 gix로 직접 처리할 때의 추정이며, R3 매트릭스의 확인 결과와 어긋나면 R3가 우선한다.

| 순위 | 형태 | 계기와 빈도 | gix 직접 처리 난이도(추정) |
|---|---|---|---|
| 1 | `status -z -uall [--ignore-submodules] [--find-renames=N%]`(VS Code), `--no-optional-locks status --untracked-files=all --branch --porcelain=2 -z`(Desktop) | VS Code는 새로고침마다, Desktop은 포커스와 15분 지표마다. 가장 비쌈(인덱스 전체, 작업트리 stat, untracked 순회) | 중상. R3: gix status는 Git 2.56.0 출력과 정규화 비교에서 일치(clean/dirty 확인). `-uall` 의미, rename, unmerged 코드, porcelain v2의 `# branch.*` 헤더를 바이트까지 재현해야 함. sparse index는 gix와 git2 모두 실패(R3) |
| 2 | `for-each-ref --format=...` 2종(VS Code), 1종(Desktop) | VS Code 새로고침마다 2회 | 하~중. 순회, `%(objectname)`, peel `%(*objectname)`은 쉬움. `%(upstream:track)`은 upstream 해석과 ahead/behind 계산, `--sort`는 커밋 로드, `--ignore-case` 필요. reftable은 R3에서 gix HEAD 디코딩 실패 |
| 3 | `show --textconv <ref>:<path>`, `ls-tree -l`, `ls-files --stage`, `cat-file -s` | 파일 열기, QuickDiff, `.git` 변경 뒤 열린 문서 수만큼 | 하. blob/tree 조회는 기본 기능. textconv가 걸린 경로만 git으로 넘김 |
| 4 | `config --get <key>`, `--get-regexp`, `rev-parse --git-dir/--show-toplevel`, `symbolic-ref -q`, `var GIT_AUTHOR_IDENT` | 새로고침마다 1~6개, 값은 거의 불변 | 하~중. 설정 스냅샷으로 읽기 쉬움. `include`, `GIT_CONFIG_*`, 신원 결정 규칙은 주의 |
| 5 | `log --format=... -z`(고정 포맷), `stash list`/`log -g`, `rev-list --left-right --count` | 사용자 화면 열기, Desktop 새로고침 1~2회 | 중. 기본 순회와 `%H %aN %aE %at %ct %P %B`는 쉬움. `--shortstat`, 경로 제한, `--follow`, `--topo-order`는 상(R3: 경로별 history simplification과 `--follow`는 별도 구현 대상) |
| 6 | `check-ignore -v -z --stdin` | 탐색기 500ms 배치, 파일 열 때 | 중. `-v`가 요구하는 매칭 패턴 정보와 우선순위 일치 필요 |
| 7 | `diff --name-status/--raw --numstat -z`, `diff-tree`, `diff-index --cached` | 비교 화면 열 때 | 중. 트리·인덱스 비교와 rename 유사도, numstat 줄 수 |
| 8 | `diff ... -- <path>` 통합 diff, `blame --incremental` | 파일 클릭, 편집기 전환 | 상. 헤더·모드·바이너리·CRLF 경고 재현. R3: diff 헤더와 바이너리의 바이트 동등성 미확인 |
| - | 쓰기(`add`, `commit`, `checkout`, `reset`, `stash`), 네트워크(`fetch`, `pull`, `push`, `ls-remote`, `remote set-head -a`) | 사용자 동작, 주기 | 위임. DESIGN.md와 같다 |

해석:

- 순위 1~3이 "호출 빈도 x 프로세스 수"의 대부분이다(추정). 특히 VS Code 새로고침은 순위 1, 2, 4가 합쳐 약 4개다.
- VS Code는 HEAD, remotes, worktrees, submodules 상태를 이미 파일 파싱으로 처리하므로 VS Code 호환만 목표면 순위 4에서 그만큼 줄어든다. Desktop 호환이 목표라면 필요하다.
- 인자의 변수 부분(`-uall`, `--ignore-submodules`, `--find-renames`, `%(upstream:track)`, `-n`)이 앱 설정으로 바뀐다. "직접 처리하는 형태" 목록은 인자 문자열 그대로가 아니라 옵션 집합을 받아 라우팅하는 편이 안전하다(추정).
- **한 가지 설계 질문이 걸려 있다.** DESIGN.md는 git CLI와 같은 인자를 받고 출력이 바이트까지 같아야 한다고 정했다. 사내 앱이 VS Code처럼 출력 형식을 파싱하는 코드를 이미 갖고 있다면 이 설계가 맞다. 앱을 새로 쓰거나 파싱 계층을 바꿀 수 있다면 구조화된 응답이 순위 1과 8의 바이트 재현 부담을 크게 줄인다(추정). 사내 앱 코드를 못 봤으므로 결정하지 않는다.

---

## 4. napi-rs 애드온 방식의 조건(할 일 3)

### 4.1 Node-API ABI와 Electron 버전

- 최신 버전(2026-12-10 확인): `@napi-rs/cli` 3.12.0, `napi` crate 3.17.0(GitHub 릴리스 2026-12-07, https://crates.io/api/v1/crates/napi), `napi-derive` 3.8.0, Electron 45.7.0(2026-12-09, Node 24.23.0, https://releases.electronjs.org/releases.json). Electron 지원 정책은 최근 stable 3개(43, 44, 45)이고 모두 Node 24.x(`electron/electron@v45.7.0:docs/tutorial/electron-timelines.md`).
- Electron 45.7.0 헤더를 받아 직접 확인: `node_version.h`의 `NODE_API_SUPPORTED_VERSION_MAX 10`, `NODE_API_DEFAULT_MODULE_API_VERSION 8`(줄 103, 108). 따라서 Electron 43 이상은 N-API 10이다. Electron 문서에는 N-API 버전 표가 따로 없고, `@electron/rebuild`도 Electron 버전에서 Node 버전을 거쳐 N-API 버전을 계산한다(`electron/rebuild:src/node-api.ts`).
- **Electron 공식 문서가 "Node-API 모듈은 재컴파일 없이 로드된다"고 쓴 문장은 못 찾았다.** 오히려 `electron/electron@v45.7.0:docs/tutorial/using-native-node-modules.md`는 Electron ABI가 다르므로 재컴파일이 필요하다고 쓰고 Node-API 예외 조항이 없다. 확인되는 것은 Node 공식 문서의 ABI 안정 보증(https://nodejs.org/api/n-api.html, WebFetch 요약)과, Electron이 Node의 Node-API 구현을 그대로 노출한다는 헤더뿐이다. **각 Electron 메이저에서 로드 시험이 필요하다.**
- napi-rs의 `napiN` feature는 "애드온이 기대하는 최소 Node-API 수준"이고 기본은 napi4다(`napi-rs@napi-v3.17.0:crates/napi/Cargo.toml:31,48-54`, 문서 https://napi.rs). 네이티브 타깃에서 모듈 API 버전 콜백을 export하는 코드를 못 찾아 Node가 보는 모듈 API 버전은 8일 가능성이 있다(추정, 소스 주석 `crates/napi/src/threadsafe_function.rs:840`). 런타임에 `process.versions.napi`를 확인한다.
- 알려진 예외: Electron 21.0부터 V8 메모리 케이지가 켜져 외부 메모리를 `Buffer`로 감싸는 모듈이 크래시한다(`electron/electron@v45.7.0:docs/breaking-changes.md` 21.0 절, https://www.electronjs.org/blog/v8-memory-cage). napi-rs는 `napi_no_external_buffers_allowed`이면 복사로 대체한다(`crates/napi/src/env.rs:331-345`). 큰 blob을 JS로 넘길 때 복사 비용이 생긴다.
- Windows 링크: napi-rs는 `libloading`으로 호스트 이미지에서 `napi_*` 심볼을 런타임에 찾는다(`crates/sys/src/functions.rs:864-910`). node-gyp식 `win_delay_load_hook`이 필요 없다는 것은 소스로 확인되지만 모든 Electron에서 로드된다는 보증은 아니다.

### 4.2 프리빌드 배포

- `@napi-rs/cli`는 타깃마다 플랫폼 패키지(`pkg-win32-x64-msvc` 등)를 만들어 루트 `optionalDependencies`에 걸고, 패키지의 `os`, `cpu`, `libc` 필드로 npm이 호스트에 맞는 하나만 설치한다(`napi-rs@napi-v3.17.0:cli/src/api/create-npm-dirs.ts:660-773`). 로더는 `win32-x64-msvc`, `win32-ia32-msvc`, `win32-arm64-msvc`를 고른다(`cli/src/api/templates/js-binding.ts:407-418`).
- **optionalDependencies는 빌드 호스트 arch로 고르는 문제**가 있다. napi-rs/node-rs#376(2021, open): "npm optional modules are installed for the current nodejs architecture, not for the target Electron arch". Windows x64와 arm64를 한 호스트에서 만들면 한쪽이 빠질 수 있다. 현재 도구가 개선됐는지는 미확인이다. 같은 계열의 npm 버그 npm/cli#4828과 sharp의 우회책(`--os/--cpu` 플래그, `supportedArchitectures`)이 참고가 된다(https://sharp.pixelplumbing.com/install, WebFetch 요약). electron-builder #10208(2026-09, closed)은 안 깔린 optional 의존성 때문에 모듈 수집이 실패한 사례다.
- CRT: Rust 문서상 MSVC 타깃은 정적, 동적 CRT 모두 지원하고 `-C target-feature=+crt-static`으로 고른다(https://doc.rust-lang.org/reference/linkage.html). napi-rs CLI는 MSVC에 `crt-static`을 건드리지 않는다(`cli/src/api/build.ts:2972-2980`는 musl에만 `-crt-static`). 사내 PC에 VC++ 재배포 패키지가 없을 수 있으므로 정적 CRT가 안전하다(추정).

### 4.3 ASAR, 서명, 보안 제품

- **ASAR**: `.node`는 asar 밖에서 로드해야 한다. Electron은 asar 안의 `.node`를 임시 파일로 풀어 `process.dlopen`하고 "various anti-virus scanners might be triggered"라고 쓴다(`electron/electron@v45.7.0:docs/tutorial/asar-archives.md:152-199`). electron-builder는 `.dll .exe .dylib .so .node`가 든 모듈을 자동 unpack한다(`unpackDetector.ts:6-9,32,43`). Forge는 `@electron-forge/plugin-auto-unpack-natives`(`AutoUnpackNativesPlugin.ts:30`)가 `.node`만 unpack한다. `.node` 옆 별도 DLL은 asar에 남을 수 있다(추정).
- **서명(중요)**: electron-builder 26.18.1은 `signExts`가 비었으면 `.exe`만 서명한다(`winPackager.ts:238-253`, 직접 확인). `.node`는 `win.signExts: [".node", ".dll"]`를 지정해야 한다. 과거에 `.node` 기본 서명을 넣었다가 `osslsigncode` 오류(#7652)로 되돌린 이력이 있다(electron-builder#7329 메인테이너 댓글). Forge가 쓰는 `@electron/windows-sign` 2.1.0은 `/\.(exe|dll|sys|efi|scr|node)$/i`로 `.node`를 기본 포함한다(`dist/files.js:3`).
- **임시 폴더 추출이 WDAC와 충돌한다**: Ledger Live가 Temp에 `.tmp.node`를 풀다 WDAC에 막힌 사례(https://techcommunity.microsoft.com/discussions/windows-security/wdac-how-to-allow-tmp-node-file-by-electron-app/2999671, WebFetch 요약), io.Connect가 AppLocker/WDAC/EDR로 `ERR_DLOPEN_FAILED`를 겪은 사례(https://community.interop.io/t/troubleshooting-io-connect-desktop-startup-failures-caused-by-antivirus-group-policy-or-endpoint-protection/540, WebFetch 요약), electron-builder#7329(미서명 `better_sqlite3.node`가 WDAC에서 차단). 결론: asar 밖에 두고 서명한다.
- **보안 제품의 DLL 규칙**: AppLocker DLL 규칙은 `.dll`, `.ocx`만 대상이고 기본 비활성이다. 켜면 "AppLocker must check each DLL that an app loads"이므로 성능 저하가 있을 수 있다고 Microsoft가 쓴다(원문, https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/applocker/understanding-applocker-rule-collections). `.node`가 이 규칙의 대상인지는 미확인. App Control(WDAC)은 UMCI를 켜야 사용자 모드를 검증하고 Publisher 규칙이면 `.node`도 같은 인증서로 서명돼야 한다(추정, https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/select-types-of-rules-to-create).
- **프로세스 생성 대비 DLL 로드의 비용**: **공개 자료 미확인.** Sysmon은 이미지 로드(Event 7)를 기본 비활성으로 두고 "monitoring all image load events will generate a significant amount of logging"이라 쓴다(https://learn.microsoft.com/en-us/sysinternals/downloads/sysmon). 이것은 로그량 설명이지 지연 근거가 아니다. R4는 이미지 로드 콜백과 minifilter가 "이미지 수에 비례하는 비용"이라고 모델링했지만 동기 여부는 문서에 없다고 적었다. 비용 수치는 만들지 않았다. SmartScreen이 `.node` 로드에 관여하는지도 미확인.

### 4.4 메인 프로세스를 막지 않는 방법

- napi-rs: 일반 `#[napi] fn`은 JS 스레드에서 돈다. `AsyncTask`는 libuv 스레드풀, `async fn`은 napi-rs의 Tokio 런타임(기본 multi-thread, 코어 수 worker)이다(https://napi.rs 동시성 문서, `crates/napi/src/tokio_runtime.rs:1330-1331`, `tokio-1.54.1:tokio/src/runtime/builder.rs:540`).
- libuv 스레드풀 기본은 4개이고 `fs` 비동기 API, `dns.lookup`, 비동기 crypto, zlib와 공유한다(`nodejs/node@v24.23.0:doc/api/cli.md:4224-4247`). `AsyncTask`로 오래 걸리는 gix 작업을 돌리면 앱의 `fs.promises`가 같이 밀릴 수 있다. 보안 제품 때문에 파일 I/O가 느린 환경이면 4개가 모두 막힐 수 있다(구조상 추정). 피하려면 Tokio나 전용 스레드를 쓴다.
- `utilityProcess`: Node 환경에서 `require`가 가능하고 "crash prone components"를 호스트하는 용도라고 문서가 쓴다(`docs/tutorial/process-model.md:215-227`). 네이티브 모듈 로드 가능을 명시한 문장은 미확인.
- `worker_threads`: Node-API 애드온은 multi-context를 만족하고 napi-rs는 Worker 종료 때의 언로드와 Tokio waker 충돌을 막으려고 모듈을 pin한다(`crates/napi/src/bindgen_runtime/module_register.rs:2280-2305`). Electron 문서는 Web Worker에서 네이티브 모듈을 "strongly recommended not to do so"라고 한다(`docs/tutorial/multithreading.md:35-47`). `worker_threads`에 그대로 적용되는지는 미확인.
- renderer: 샌드박스 렌더러는 네이티브 모듈을 못 쓴다(`docs/tutorial/sandbox.md:50-77`). main이나 utility가 위치다.

### 4.5 크래시, 격리, unload, 업데이트

- **panic**: napi-rs 문서는 "An uncaught panic in a synchronous generated callback can terminate the process"라고 쓴다. `#[napi(catch_unwind)]`를 붙여야 `GenericFailure`로 바꾸고, `panic = "abort"`이면 못 잡고, 분리된 스레드의 panic은 못 잡는다(Context7 `/napi-rs/website` 발췌, 소스 `crates/backend/src/codegen/fn.rs:218-229`). 세그폴트와 스택 오버플로우는 프로세스 전체 사망이다.
- **메인 프로세스 사망**: 메인 프로세스가 앱 수명을 관리하므로(`process-model.md:85-88`) 앱 전체 종료다. 렌더러 정리 방식은 미확인. `crashReporter`는 Crashpad를 쓰고 Windows에서 일부 크래시(`__fastfail`)는 `electron_wer.dll`이 잡는다(WebFetch 요약). Rust `abort()`가 이것으로 잡히는지는 미확인.
- **utilityProcess 격리**: 크래시가 utility만 죽이고 `child-process-gone` 이벤트(`reason`에 `crashed` 등)로 감지된다. **그러나 앱 기동에 프로세스가 하나 늘어난다.** 이 프로젝트의 전제와 정면으로 충돌하고, 데몬과 프로세스 수가 같아진다. 다른 앱과 공유도 못 한다(추정). Electron `utilityProcess`는 Chromium 서비스 프로세스로 `electron.exe`를 다시 띄우므로 작은 Rust exe보다 무거울 수 있다(추정, 미측정).
- **unload**: 메인 스레드 Environment는 애드온을 unload하지 않는다. Worker 종료 때만 `DLib::Close()`를 한다(`nodejs/node@v24.23.0:src/env.cc:1211-1232`, `src/node_binding.cc:357-396`). 따라서 로드된 `.node`는 프로세스 끝까지 남고 Windows에서는 파일이 잠긴다.
- **업데이트**: 로드된 이미지는 이름 변경은 되지만 덮어쓰기나 삭제는 안 된다(검색 요약, 원문 미확인). electron-builder NSIS는 PowerShell 가능 시 설치 폴더 하위 프로세스를 모두 종료하지만 PowerShell이 차단되면 앱 exe 이름만 찾는다(`allowOnlyOneInstallerInstance.nsh:32-200`). Squirrel은 버전별 폴더에 나란히 설치한다(WebFetch 요약). 앱이 종료되면 `.node`도 풀리므로 애드온은 업데이트 때 데몬보다 단순하다(추정).
- **우리 저장소 제약**: 워크스페이스는 `unsafe_code = "forbid"`다(`Cargo.toml:13`). `napi-derive`의 코드 생성이 `unsafe extern "C" fn`과 `unsafe {}`를 내므로(`crates/backend/src/codegen/fn.rs:111,243`) 애드온 crate는 `spawn-tax`처럼 자체 `[lints]` 표를 따로 둬야 한다(DESIGN.md:109). forbid가 매크로 생성 코드에 어떻게 반응하는지는 직접 컴파일해 보지 않았다(미확인).

---

## 5. 데몬(named pipe) 방식의 조건(할 일 4)

### 5.1 Node와 Windows named pipe

- `node:net`은 Windows에서 named pipe를 쓰고 경로는 `\\?\pipe\` 또는 `\\.\pipe\` 아래여야 한다. 파이프 네임스페이스는 평평하고, 소유 프로세스가 끝나면 파이프가 사라진다(`nodejs/node@v24.23.0:doc/api/net.md:25-72`).
- **권한**: Node 서버의 `readableAll`, `writableAll`(기본 false)은 DACL에 Everyone을 더하는 옵션이라 접근을 현재 사용자로 좁히지 못한다(`net.md:718-770`, `deps/uv/src/win/pipe.c:2651-2710`). libuv 서버는 `lpSecurityAttributes=NULL`로 만든다(`pipe.c:541-550`). Microsoft 문서상 기본 DACL은 LocalSystem, 관리자, 생성자에게 모든 권한을, Everyone과 익명 계정에 읽기 권한을 준다(원문, https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights). 다중 사용자 PC에서 Node 서버 기본값을 쓰면 안 된다. 서버는 Rust이므로 이것은 참고다.
- **Rust 서버**: tokio 1.54.1은 `first_pipe_instance`, `reject_remote_clients`(기본 true), `create_with_security_attributes_raw`(unsafe)를 가진다(`tokio-1.54.1:tokio/src/net/windows/named_pipe.rs:2057,2170,2310`). interprocess 2.4.11은 첫 인스턴스에 `FILE_FLAG_FIRST_PIPE_INSTANCE`, 기본 원격 거부(`accept_remote` 기본 false), 안전한 `security_descriptor`(SDDL)를 준다(`interprocess@2.4.11:src/os/windows/named_pipe/listener/options.rs:55-92`, `create_instance.rs:82-102`). Microsoft 권고는 "use the logon SID on the DACL for the pipe"다. "현재 사용자만" SDDL 예시는 이번에 확인하지 않았다(미확인). `named_pipe` crate 0.4.1은 2019년 이후 갱신이 없다.
- **클라이언트 오류**: libuv가 `ERROR_PIPE_BUSY`를 내부에서 `WaitNamedPipeW(name, 30000)`로 최대 30초 기다려 처리한다. **앱이 재시도해야 하는 것은 `ENOENT`(파이프 없음)다**(`deps/uv/src/win/pipe.c:139-194,814-860`, `error.c:137`). 서버가 다음 인스턴스를 미리 만들지 못하면 클라이언트가 최대 30초 대기할 수 있다. Rust 클라이언트(tokio)는 BUSY에 직접 재시도해야 한다(`named_pipe.rs:951-979`).
- 클라이언트는 서버 신원을 확인하지 않는다(`CreateFileW`에 impersonation 제한 플래그 없음, `pipe.c:146-152`). 완화책(추정): 예측 불가능한 파이프 이름, 사용자 전용 DACL, `FILE_FLAG_FIRST_PIPE_INSTANCE`.

### 5.2 자동 기동과 수명

- `child_process.spawn`의 `detached: true`는 Windows에서 `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`이고 `CREATE_BREAKAWAY_FROM_JOB`은 쓰지 않는다. 분리되지 않은 자식은 libuv 전역 Job Object(`KILL_ON_JOB_CLOSE`)에 들어가 앱이 죽으면 같이 죽고, detached 자식은 job 밖이라 살아남는다(`deps/uv/src/win/process.c:69-120,1052-1102`). 데몬을 detached로 띄우고 `stdio: 'ignore'`, `windowsHide: true`, `unref()`를 쓴다(`doc/api/child_process.md:564,923-948`).
- **핸들 상속**: `CreateProcessW(..., bInheritHandles=1)`이고 `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` 수정(libuv#5100, 2026-05 merged)은 Node v24.23.0의 `process.c`에 없다(grep). Electron 45.7.0 번들 Node에는 아직 반영되지 않았다는 뜻이다(추정). 동시 spawn이 있으면 파이프 핸들이 데몬으로 새어 부모를 붙잡을 수 있다. R1의 jj fsmonitor 사례(jj-vcs/jj#6440)와 같은 계열이다.
- **업데이트 중 exe 잠김**: 4.5절의 NSIS/Squirrel 설명. 데몬 exe를 설치 폴더 밖 버전별 디렉터리(예: `%LOCALAPPDATA%\<app>\daemon\<version>\`)에 두고 구 데몬에 종료 요청을 보내는 설계가 설치 도구와 무관하다(추정). 그 경로의 서명, EDR 평가 비용은 미확인.
- **단일 인스턴스**: `FILE_FLAG_FIRST_PIPE_INSTANCE`가 선점과 단일 인스턴스를 한 번에 준다(같은 이름의 두 번째 생성은 `ERROR_ACCESS_DENIED`, Microsoft 원문 CreateNamedPipe). 동시에 두 앱이 데몬을 띄우면 두 번째 데몬은 스스로 종료해야 한다(설계 항목).
- 수명 선례: Gradle 데몬 유휴 3시간, Bazel 3시간, Mercurial chg `idletimeout = 3600`. R1의 gitstatus는 부모 PID 생존 확인과 저장소 TTL을 쓴다. 값은 우리 설계 항목이다.

### 5.3 버전 맞춤 선례

| 선례 | 방식 | 근거 |
|---|---|---|
| esbuild | JS가 바이너리를 `--service=<버전>`으로 기동, 바이너리가 자기 버전과 다르면 "Host version ... does not match binary version"으로 종료. 엄격 일치, 단명 서비스 | `esbuild@v0.28.2:lib/npm/node.ts:259`, `cmd/esbuild/main.go:202-215` |
| Gradle | 호환 데몬을 찾고 없으면 새로 기동. 호환성은 Gradle 버전, Java 등 정확한 일치 | https://docs.gradle.org/current/userguide/gradle_daemon.html (WebFetch 요약) |
| Bazel | 클라이언트가 서버 버전을 확인하고 다르면 서버를 중지하고 새로 시작. output base당 서버 1개 | https://bazel.build/run/client-server (WebFetch 요약) |
| Mercurial chg | 설정 해시와 확장 mtime 해시. 다르면 새 서버로 redirect | `mercurial/chgserver.py` 줄 140-226, 565-574 |
| Docker | API 버전 협상(양쪽 최고 공통), `DOCKER_API_VERSION`로 고정 | https://docs.docker.com/reference/api/engine/ (WebFetch 요약) |
| LSP | 버전 협상 없이 `initialize`에서 capability 교환, 모르는 속성은 무시 | LSP 3.17 명세 (WebFetch 요약) |

패턴(추정): 엄격 일치 + 재기동(esbuild, Bazel, Gradle, chg)이 가장 단순하다. 이 프로젝트에는 "데몬 exe 해시 + 프로토콜 버전"을 핸드셰이크 첫 메시지에 넣고, 다르면 종료 요청 후 새로 띄우는 방식이 맞다. 처리 못 하는 요청은 Node가 진짜 git을 spawn하므로, 폴백이 있는 한 capability 플래그 방식(LSP형)도 잘 맞는다.

### 5.4 여러 창, 여러 앱 공유

- **Electron 앱 하나 안에서는 데몬의 공유 이점이 작다(추정).** 엔진을 메인 프로세스에 두면 모든 창이 이미 같은 엔진을 쓴다. 데몬이 추가로 주는 것은 앱 간, 셸, 에이전트 간 공유다.
- VS Code가 창마다 별도 프로세스에서 git을 돈다는 공식 문서 근거는 못 찾았다(VS Code extension host 문서는 "multiple extension hosts can run"까지만). 사용자 보고만 있다(microsoft/vscode#63707). 여러 창이 같은 저장소에 각자 `git status`를 돌리는 문제를 다룬 공식 이슈도 못 찾았다. 서버 공유 선례는 Bazel(output base당 서버 1개, 한 번에 호출 1개)과 Gradle 데몬이다. 이점의 정량 근거는 없다(미확인).
- Bazel식 직렬 처리는 대기열을 만든다. 데몬은 동시 요청을 처리해야 한다(DESIGN.md는 연결당 스레드).

### 5.5 보안 제품이 named pipe와 상주 프로세스를 다루는 방식

- Sysmon Event ID 17, 18이 파이프 생성과 연결을 기록한다("Malware often uses named pipes for interprocess communication", https://learn.microsoft.com/en-us/sysinternals/downloads/sysmon). 텔레메트리 설명이고 지연 근거는 아니다.
- 지연 근거는 OSR 포럼 글 한 건뿐이다. 작성자가 미니필터 분석에서 안티바이러스 에이전트가 named pipe 생성 검사에 평균보다 오래 걸리는 것을 봤고 "8/10 cases or so"에서 제외 규칙으로 해결된다고 썼다(https://community.osr.com/t/debugging-broken-named-pipes/58659, WebFetch 요약, 근본 원인 미확정, 수치 없음).
- Microsoft Defender for Endpoint가 파이프 생성을 어떻게 기록하는지, 상주 프로세스에 대한 EDR의 특별 처리: 미확인.

---

## 6. 장수 `git cat-file --batch` 풀의 사실관계

- git 문서(https://git-scm.com/docs/git-cat-file, WebFetch 요약): `--batch`, `--batch-check`, `--batch-command`(`contents`, `info`, `flush`), `--buffer`, `--follow-symlinks`, `--textconv`/`--filters`. 도구가 장수 사용을 의도해 둔 인터페이스다. 문서는 도중에 저장소가 바뀌면 어떻게 되는지 쓰지 않는다.
- **로컬 실험(git 2.56.0, Linux)**: `git cat-file --batch-check`를 띄워 둔 채 같은 저장소에 새 커밋을 만들고 `git gc`를 돌렸다. 장수 프로세스는 `HEAD`를 매번 다시 풀어 새 커밋(a858cb05...)을 반환했고 새 객체도 읽었으며 gc 뒤에도 정상이었다(부록 A). 즉 Linux에서는 신선도 문제가 없었다. Gitaly가 감지를 포기하고 TTL 10초와 스냅샷 키로 푸는 것은 R1에 있다.
- **Windows 위험(미검증)**: 장수 `cat-file`은 pack 파일을 열어 둔다. Windows는 열린 파일의 삭제, 이름 변경이 안 되므로 `git gc`/`repack`이 오래된 pack을 못 지우는 문제가 git 쪽에 이력이 있다(2018 패치 "closing of pack handles before `gc --aggressive` and `repack -d`", `git pull`이 fetch 전에 pack 핸들을 놓도록 한 패치 시리즈가 Git for Windows 이슈 3336을 고친다고 적혀 있다. 검색 결과 요약만 읽음: https://lore.kernel.org/git/nycvar.QRO.7.76.6.2109091319170.59@tvgsbejvaqbjf.bet/T/). 검색은 `cat-file --batch` 자체를 다룬 글을 찾지 못했다. R3는 gix, libgit2도 pack을 매핑하므로 같은 계열이라고 적었다. 따라서 풀은 gc/repack 전에 닫는 규칙이 필요하다(추정).
- 한계: `cat-file`은 객체와 ref를 해석한 결과를 읽는 도구다. status, for-each-ref, log, diff, config, 인덱스 읽기를 하지 않는다. 우선순위 3의 `show --textconv`는 textconv를 적용하는 것이 `cat-file --textconv`로 가능하지만(batch에서는 경로를 같이 줘야 함) `ls-tree -l`의 출력은 트리 객체를 JS가 파싱해야 한다.
- **장수 `check-ignore -v -n -z --stdin`은 대화형으로 동작했다(로컬 실험, 부록 A).** `-n`이 없으면 매칭이 없는 경로는 출력이 없어 응답 완료를 알 수 없다. VS Code는 `-n` 없이 EOF까지 읽는 일회성 호출이다. 즉 풀로 만들 수 있는 후보는 `cat-file --batch-command`와 `check-ignore -n --stdin` 정도이고, 두 가지 모두 가장 큰 호출(status, for-each-ref)과 무관하다.
- 선례: Gitaly(읽기 전용 질의만 풀링, 저장소 key당 최대 4프로세스, TTL 10초, 퇴출은 락 밖에서)는 R1 참조. Gitea #33952(저장소당 10개 풀 제안)는 미결이다. Node 패키지는 없다(1절).

---

## 7. 비교: 애드온 대 데몬 대 cat-file 풀

### 7.1 표

| 기준 | napi-rs 애드온 | 데몬(named pipe) | cat-file 풀(Node가 관리) |
|---|---|---|---|
| **정확성**(진짜 git과 같은가) | 엔진이 gix이면 같다. hook, filter, textconv, 외부 diff driver는 실행 부수효과라 위임이 필요하다(R3). 데몬과 같은 문제. 환경 변수와 cwd는 호출자와 같은 프로세스라 문제가 없다(앱 프로세스의 `GIT_*`를 그대로 읽을 수 있다, 추정) | 같음. 단 데몬은 호출자의 환경 변수와 stdin을 모르므로 `GIT_*`가 있으면 호출자가 보내지 않는다(DESIGN.md:30) | **진짜 git이므로 객체 읽기는 정확**. 풀링한 범위는 읽기 전용 객체 질의뿐 |
| **지연** | IPC 없음. 호출당 napi 경계와 스레드 전환 비용은 미측정. 큰 blob은 Electron에서 복사(4.1절) | 로컬 IPC 왕복. 작은 메시지에서 µs에서 ms 수준이라는 공개 측정이 있다(nng 128바이트, ASP.NET 10B~1KB, 7.3절). Node 위의 실측은 없다(미확인, DESIGN.md C1 대 상한 측정이 답한다). 큰 응답은 named pipe가 불리하다는 단일 측정(100KB에서 named pipe 52.9ms 대 TCP 24.2ms, 부하 400 연결) | 풀이 데워진 뒤 객체당 약 0.76ms 대 spawn 37ms라는 단일 측정이 있다(GitRevenge PR #90, 2026-10, R1). 데워지는 데 spawn 1회씩 |
| **첫 호출 비용** | `.node` 로드 1회(DLL 로드의 보안 제품 비용은 공개 자료 미확인) | 데몬 exe 기동 1회(프로세스 생성 비용은 R2의 프로브 대상). 앱 시작과 동시에 비동기로 띄워 임계 경로에서 뺄 수 있다(제안) | 프로세스 1개씩. 저장소마다 |
| **장애 격리** | **없음.** panic은 옵트인 처리, 세그폴트와 abort는 앱 사망(4.5절). 격리하려면 utilityProcess로 프로세스 1개 | **좋음.** 엔진이 죽으면 클라이언트가 연결 실패를 보고 진짜 git으로 폴백한다. 데몬 자동 재기동 | 좋음. git 프로세스가 죽으면 새로 띄움. wedge는 락 밖 close(Gitaly) |
| **배포** | 플랫폼 패키지(optionalDependencies), asarUnpack, `.node` 서명(`signExts`), 업데이트 시 파일 잠김은 앱 종료로 풀림 | exe 1개 배포, 설치 폴더 밖 버전 디렉터리, 구 데몬 종료 요청, DACL, 수명 관리. Node 쪽은 `node:net`만 | **추가 배포 없음**(번들이든 시스템이든 git만) |
| **보안 제품 환경 적합성** | 프로세스 0. 대신 서명되지 않은 `.node`가 WDAC/AppLocker에 걸릴 수 있고(사례 있음), asar에서 Temp로 풀면 더 걸린다. DLL 로드 감시 비용은 미확인 | 프로세스 1개(첫 기동), named pipe 생성·연결 텔레메트리(Sysmon 17/18). 파이프 지연 근거는 사례 1건(수치 없음). 데몬 exe 서명, 허용 필요 | 프로세스를 줄이는 효과가 제한적(상주 프로세스가 저장소 수만큼). 새 도구 승인이 필요 없다는 장점 |
| **유지 비용** | 라우터와 엔진은 같은 lib. 추가로 napi 바인딩, ABI 시험(Electron 메이저마다), 플랫폼 빌드 매트릭스. 우리 `unsafe` 금지 린트를 이 crate만 풀어야 함 | 프로토콜, 데몬 수명, 버전 핸드셰이크, 클라이언트 TS. 이미 설계에 있음 | 풀 관리, TTL, 프로세스 상한, gc 충돌. Rust 엔진이 필요 없음 |
| **줄이는 호출** | 직접 처리 형태 전부 | 직접 처리 형태 전부(앱 간 공유 가능) | **`git:` 문서 읽기 일부뿐**. status, for-each-ref, log, diff 못 줄임 |
| **선례** | `@napi-rs/simple-git`, es-git, 신생 gix 바인딩. GitKraken은 libgit2 애드온에서 CLI로 이동. GitButler는 gix 인프로세스(Tauri) | git `fsmonitor--daemon`(Windows named pipe), Mercurial chg(Unix), gitstatus, Gradle/Bazel(R1, 5.2절과 5.3절) | Gitaly(서버, Linux) |

### 7.2 읽는 법

- **프로세스 수 기준으로는 애드온 > 데몬 > 풀**이다(0 대 첫 기동 1 대 저장소별 N). 그러나 이 순서가 판단을 정하지는 않는다. 데몬의 1회 기동은 상각되고, 애드온의 0은 크래시 위험과 `.node`의 보안 제품 접점을 대가로 얻는다.
- **엔진 코드는 세 방식이 공유한다.** `crates/gitd`는 lib + bin이므로(DESIGN.md:107) 라우터와 처리 함수는 그대로 두고 전송만 다르게 하면 된다. 애드온을 나중에 더하는 비용은 얇은 napi 바인딩 crate 하나와 빌드·서명 파이프라인이다.
- **단일 Electron 앱 안에서는 애드온이 메인 프로세스 하나를 모든 창이 공유한다.** 데몬의 공유 이점은 앱 간, 셸, 에이전트 간에 있다(5.4절, 추정).

### 7.3 IPC 지연 자료(출처와 조건)

- nanomsg/nng#1528(Windows 11 x64, 128바이트 요청/응답, 2023-09 closed, WebFetch 요약): nng req/rep에서 ipc 51.21µs, tcp 44.10µs. 작성자의 원시 단일 스트림 시험에서 Unix 소켓 11.85µs, TCP loopback 15.67µs, named pipe 8.70µs. 작성자가 시험이 틀렸을 수 있다고 인정했다.
- yanxurui 벤치마크(2023-11, Windows, ASP.NET Core gRPC, 동시 400 연결, 3회 중앙값, WebFetch 요약): 평균 지연 ms(TCP/UDS/named pipe) 10B 2.38/2.08/2.08, 1KB 2.66/2.31/2.65, 10KB 5.88/6.43/8.46, 100KB 24.19/16.32/52.92. https://www.yanxurui.cc/posts/server/2023-11-28-benchmark-tcp-uds-namedpipe/
- Node `net`이 Windows에서 Unix 소켓이 아닌 named pipe를 쓴다는 것은 Node 문서에서 확인했다. Windows AF_UNIX 벤치마크는 못 찾았다(미확인). Node 위의 파이프 연결 지연을 다룬 공개 이슈도 못 찾았다(미확인).

---

## 8. 권고: 어떻게 시작하고 언제 옮기는가

### 8.1 시작 방식

**데몬(현재 설계)으로 시작한다.**

1. 사내 앱 구조를 가장 적게 건드린다. Node 클라이언트는 `node:net`만 쓰고, 네이티브 빌드 매트릭스, Electron 메이저별 ABI 시험, `asarUnpack`, `.node` 서명 설정이 필요 없다.
2. 장애가 앱으로 번지지 않는다. 엔진이 죽거나 못 처리하면 Node가 진짜 git을 spawn하는 경로가 이미 설계에 있다.
3. 같은 엔진을 셸, 에이전트, 다른 앱이 공유할 수 있다. 이것이 사내 제품으로 키울 때의 기반이다.
4. 애드온으로 갈 길을 열어 둔다. TS 클라이언트가 `request(cwd, argv) → frames`의 전송 계층 인터페이스 하나를 두고 `NamedPipeTransport`로 시작하게 한다. 나중에 `NativeAddonTransport`를 더해도 프로토콜 프레임과 라우터는 그대로다(제안).

**데몬 시작 때 같이 정해 둘 것**(근거는 5절).

- 파이프 이름은 예측 불가능하게 하고 첫 인스턴스 플래그와 사용자 전용 DACL을 쓴다(tokio 또는 interprocess 2.4.11).
- 핸드셰이크에 데몬 exe 해시와 프로토콜 버전을 넣고 다르면 종료 요청 후 재기동한다.
- 데몬 exe는 설치 폴더 밖 버전별 디렉터리에 둔다(업데이트 잠김 회피, 추정).
- 앱 시작 때 비동기로 데몬을 띄워 첫 호출이 기동을 기다리지 않게 한다(제안, 효과는 프로브로 확인).
- `child_process.spawn`은 `detached: true`, `stdio: 'ignore'`, `windowsHide: true`, `unref()`로 한다. 핸들 상속 문제(libuv#5100)가 Electron 번들 Node에 아직 없으므로 데몬 기동은 다른 spawn과 겹치지 않게 직렬화한다(추정).
- 클라이언트는 `ENOENT`일 때만 데몬을 띄우고 재접속하며 BUSY는 libuv에 맡긴다(5.1절).

### 8.2 다른 방식으로 옮기는 조건

아래 임계값은 프로브 결과로 채울 변수다. 이 문서는 근거 없는 수치를 정하지 않는다.

| 옮김 | 조건(관측 가능한 형태) | 근거 |
|---|---|---|
| 데몬 → 애드온 | (a) 사내 PC에서 데몬 exe 기동이 정책으로 막히거나 서명, 허용 절차를 못 통과한다 | 5절, 4.3절: 두 방식 모두 서명이 필요하나 허용 난이도는 미확인 |
| | (b) 프로브에서 `데몬 첫 기동 비용 x 일일 기동 횟수`가 직접 처리로 아끼는 시간보다 크고, 앱 시작 때 미리 띄워도 줄지 않는다. 유휴 종료와 보안 제품의 프로세스 정리가 기동을 자주 일으키면 이 쪽 | 8.3절 프로브 |
| | (c) DESIGN.md의 C1(Node→데몬) 대 "IPC를 뺀 상한" 차이가 호출당 이득을 잠식한다고 측정된다 | 7.3절 자료는 Node 위의 측정이 아님 |
| | (d) 앱이 단일 제품이고 공유가 필요 없으며, 업데이트 때 데몬 exe 잠김이 반복적으로 문제다 | 5.2절 |
| 애드온 → 데몬 | (a) 현장에서 엔진 패닉이나 크래시, 메모리 증가가 앱 안정성 지표에 나타난다 | 4.5절 |
| | (b) 둘 이상의 앱, 셸, 에이전트가 같은 엔진과 캐시를 공유해야 한다 | 5.4절(공유 이점은 추정) |
| | (c) `.node` 서명, WDAC, asar 추출 문제가 배포를 막는다(4.3절의 사례들) | |
| 둘 다 → 풀 보조 | 엔진이 못 뜨는 환경(기동 실패, 미승인)에서 객체 읽기만이라도 줄이고 싶을 때. 단 gc/repack 전에 풀을 닫는 규칙 필요 | 6절 |
| 애드온 + utilityProcess | 크래시 격리가 필요하고 데몬 exe 승인은 못 받지만 Electron 자식 프로세스는 허용될 때. 프로세스 1개가 돌아오고 `electron.exe`를 다시 띄우는 비용은 미측정 | 4.5절 |

### 8.3 사내 PC 프로브(이 문서가 못 채우는 값)

이 결정은 공개 자료로 닫히지 않는다. 사내 PC에서 같은 Node 호출열을 재는 프로브가 필요하다(DESIGN.md 지연 모사 절과 같은 결론).

1. **사내 앱의 실제 git 호출 로그**: spawn을 감싸는 로거로 argv, cwd, 시작·종료 시각, 호출 계기를 며칠치 모아 호출 수 x 소요 시간으로 정렬한다. 3.4절의 순위는 VS Code, Desktop 기준일 뿐이다. `GIT_TRACE2_EVENT`도 쓸 수 있다.
2. **세 비용을 같은 PC에서 잰다**: (i) `git.exe`(절대 경로) spawn 1회, (ii) 작은 Rust exe spawn 1회와 첫 named pipe 응답까지, (iii) 같은 Rust 코드를 napi `.node`로 `require`하는 시간과 첫 호출. 각각 첫 실행(콜드)과 반복을 따로 잰다. R1이 비워 둔 "가벼운 exe 1회의 사내 비용"도 여기서 나온다.
3. **차단 여부**: 서명한 데몬 exe와 서명한 `.node`를 각각 사내 정책 아래에서 실행해 본다. 서명 안 한 것과 asar 안에 둔 것도 하나씩 해서 어느 쪽이 먼저 막히는지 본다.
4. **데몬 생존**: 보안 제품이 상주 자식 프로세스를 정리하는지, 앱 종료 뒤에도 사는지, 업데이트 시 잠기는지를 확인한다.
5. **Node 위 IPC**: DESIGN.md의 C1과 상한 측정으로 파이프 왕복이 호출당 얼마인지 잰다.

### 8.4 이 조사가 DESIGN.md에 주는 시사점(제안, 결정은 아님)

- 읽기 우선순위는 3.4절 순으로 "직접 처리하는 형태" 목록을 정하되 사내 호출 로그로 재정렬한다.
- `status`는 두 형태가 다르다(VS Code 짧은 `-z -uall`, Desktop porcelain v2 `--branch -z`). 사내 앱이 어느 쪽을 쓰는지가 첫 번째 대상을 정한다.
- 객체 읽기(순위 3)는 난이도가 낮고 열린 문서 수에 비례해 증폭되므로 첫 직접 처리 후보로 비용 대비 효율이 좋다(추정).
- 앱 쪽에서 줄일 수 있는 호출도 있다. VS Code가 HEAD를 파일에서 읽는 방식, `check-ignore --stdin` 배치, 새로고침 디바운스와 쿨다운은 엔진 없이도 적용할 수 있고 엔진의 이득과 겹치지 않는다(2절).
- 이 평가는 엔진의 호환 범위(R3)와 독립이다. R3의 미확인(Windows 보안 환경, GC와 pack 매핑 충돌, 출력 바이트 동등성)이 풀리지 않으면 어느 방식으로도 직접 처리 범위가 좁게 시작한다.

---

## 9. 미확인 항목

- 보안 제품이 `.node` 로드와 named pipe 생성, 상주 프로세스에 가하는 비용. 프로세스 생성 대비 상대 크기(공개 자료 없음, 사내 프로브 필요).
- Electron 공식 문서의 "Node-API 무재컴파일" 문장. `utilityProcess`에서 네이티브 모듈 로드를 명시한 문장.
- SmartScreen의 `.node` 관여, `.node` 확장자와 AppLocker DLL 규칙의 관계.
- Windows에서 Rust `abort()` 종료 방식과 `electron_wer.dll`의 포착 여부. Electron 메인 사망 시 다른 프로세스 정리 방식.
- napi-rs 바이너리, node-pty, better-sqlite3의 `.node` AV 오탐 이슈(GitHub 검색으로 못 찾음). 보조 에이전트는 IBM X-Force 기사가 안전장치로 읽히지 않아 인용하지 않았다.
- optionalDependencies 플랫폼 패키지 문제의 현재 상태(node-rs#376은 2021 보고이고 open, 현재 도구에서 재현은 안 함). electron-forge의 직접 이슈.
- Node 위 named pipe 왕복 지연, Windows AF_UNIX 벤치, Node 파이프 연결 지연 이슈.
- 여러 창이 같은 저장소에 각자 `git status`를 돌리는 문제를 다룬 공식 자료.
- GitKraken의 프로세스 풀 여부, 동시성, 캐시, 디바운스, 감시 범위, 블로그 "Farewell, NodeGit" 본문. Windsurf, Positron, Theia, GitLens의 git 호출.
- GitHub Desktop 포커스 refresh의 정확한 프로세스 수(코드 경로 추정이며 계측하지 않음). 사이드바 지표 경로의 부분 열람.
- Windows에서 장수 `cat-file`과 `git gc` 충돌(검색 결과 요약만 있고 `cat-file`을 직접 다룬 글은 못 찾음).
- `forbid(unsafe_code)`가 napi 매크로 생성 코드에 어떻게 반응하는지(직접 컴파일 안 함).
- nodegit 0.28.0-alpha.38의 Windows Electron prebuilt 실존 여부, `@figma/nodegit`의 Windows prebuilt, `cmd/git.exe`의 프로세스 구조(R2b 참조), `@yugoo-design/yugoo-design-git-native`의 구현.
- `lore.kernel.org` 등 일부 페이지는 R1과 같이 봇 차단 가능성이 있어 검색 결과 요약 수준으로만 인용했다.

---

## 부록 A. 로컬 실험(git 2.56.0, Linux, `GIT_CONFIG_GLOBAL=/dev/null`, `.scratch/r8/t1/` 임시 저장소)

**장수 `git cat-file --batch-check`의 신선도.** 프로세스를 띄운 채 `HEAD`를 질의 → 같은 저장소에 새 커밋 → 다시 `HEAD`와 `HEAD:f`를 질의 → `git gc` → 다시 `HEAD`와 `git rev-parse HEAD`로 얻은 해시를 질의. 출력:

```
d91c03d2... commit 117      (첫 커밋)
a858cb05... commit 165      (새 커밋, 프로세스를 다시 띄우지 않고 반영)
0cfbf088... blob 2          (새 커밋의 HEAD:f)
a858cb05... commit 165      (gc 뒤)
a858cb05... commit 165
```

`git rev-parse HEAD`도 `a858cb05...`였다. 같은 프로세스가 ref 변경과 새 객체를 보고 gc 뒤에도 동작했다. Windows의 pack 잠김은 이 실험이 다루지 않는다.

**장수 `git check-ignore -v -z --stdin`의 응답.** `.gitignore`에 `*.log`가 있을 때 EOF 전에 질의마다 응답을 받는 것을 확인: 매칭 `a.log`는 응답이 왔고, 매칭 없는 `b.txt`는 1초 내 응답이 없었다(`-n` 없음). `-n`을 붙이면 `b.txt`도 `\0\0\0b.txt\0`로 응답이 왔다. 일회성 호출인 VS Code는 이 차이를 쓰지 않는다.

## 부록 B. 하위 노트

- `.scratch/r8/notes-A.md`: 패키지별 상세 근거(8절 신생 패키지 목록, 검색 한계 포함)
- `.scratch/r8/notes-B.md`: 앱별 소스 인용 전체, 새로고침 경로, 이슈 표(6절)
- `.scratch/r8/notes-C.md`: napi-rs, named pipe, 서명, 버전 맞춤의 상세 근거와 미확인 목록
