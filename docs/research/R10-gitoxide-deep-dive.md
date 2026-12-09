# R10. gitoxide의 status·log·diff 내부와 파일 접근 비용

조사일 2026-12-10. **먼저 `rev-parse HEAD`와 경로 제한 없는 `log --format=%H`를 직접 처리한다.** Linux에서 기본 gix status는 세 저장소 모두 기본 Git보다 빨랐지만, Git에 fsmonitor와 untracked cache를 함께 켜면 순위가 뒤집혔다. 출시 gix에는 IPC 클라이언트와 Windows 디렉터리 메타데이터 캐시가 있다. status에서 IPC와 index 캐시를 연결하는 변경은 열린 PR이다. [시간 원자료](data/R10-timings.json), [gitoxide #3153](https://github.com/GitoxideLabs/gitoxide/pull/3153)

| 표기 | 확인 기준 |
|---|---|
| O | [gitoxide `gix/v0.91.0`](https://github.com/GitoxideLabs/gitoxide/tree/541b4db0a59644b617a8b706b83af23e0b17f7f3), `541b4db0a59644b617a8b706b83af23e0b17f7f3`. `cargo search gix --limit 1` → `gix = "0.91.0"`. R3의 소스 작업 트리는 출시 커밋과 달라 읽기 전용으로 참고했다. 줄 번호는 `.scratch/r10/release/`에 풀어 둔 출시 태그 기준이며, probe는 crates.io의 정확한 버전에 고정했다. |
| G | [Git `v2.56.0`](https://github.com/git/git/tree/a018953688f1b10bddf91bff8747068f5f4746a4), `a018953688f1b10bddf91bff8747068f5f4746a4`, `.scratch/r10/git-src/`. 측정 바이너리의 `git version --build-options`는 `git version 2.56.0`과 `feature: fsmonitor--daemon`을 표시한다. 빌드 커밋은 표시하지 않는다. |
| P | `.scratch/r10/probe/src/main.rs` 및 `.scratch/r10/{measure,fixtures,extra}.py`. [시간](data/R10-timings.json), [시스템 호출](data/R10-syscalls.json), [출력 fixture](data/R10-fixtures.json), [가속 기능 추적](data/R10-accelerators.json). |
| 기존 조사 | [설계와 출력 기준](../DESIGN.md), [R3 기능 비교](R3-rust-git-libs.md), [R5 대상 저장소](R5-target-repos-baseline.md), [R2b Windows 비교](R2b-git-for-windows.md). |

## 1. Status 내부

| 단계 | 출시 버전의 실행 경로와 선택지 |
|---|---|
| Index 열기 | `Repository::status().into_iter()`는 직접 전달한 index 또는 `index_or_empty()`를 받는다. 열린 저장소와 핸들 사본은 mtime으로 갱신하는 parsed snapshot을 공유한다. 최초 로드는 파일을 read-only mmap해 체크섬과 entry·extension을 디코딩한다. `index.threads`는 이 디코딩의 스레드 한도다. `index.skipHash`도 적용한다. O `gix/src/status/iter/mod.rs:42`, `gix/src/repository/index.rs:29,106,119`, `gix-index/src/file/init.rs:64–116`. |
| HEAD → index | `HEAD^{tree}`를 메모리 index로 펼쳐 worktree index와 비교한 뒤 `TreeIndex` 이벤트를 보낸다. staged rename은 `status.renames`와 `status.renameLimit`, 미설정 시 각각 `diff.*`를 적용하며 API에서 명시적으로 지정하거나 끌 수 있다. O `gix/src/status/iter/mod.rs:48–99`, `gix/src/status/tree_index.rs:5–13,41–114`, `gix-diff/src/index/mod.rs:29`. |
| Index → worktree stat | pathspec 공통 접두사로 범위를 좁힌다. `UPTODATE`, `SKIP_WORKTREE`, `ASSUME_VALID` 또는 `FSMONITOR_VALID` 항목과 pathspec 제외를 건너뛴다. 충돌은 동일 경로의 stage를 모은다. 일반 항목은 symlink 경계를 검증해 lstat과 모드·stat을 비교한다. stat이 같고 non-racy면 본문을 열지 않는다. `core.checkStat`과 파일 모드·symlink 지원도 적용한다. O `gix-status/src/index_as_worktree/function.rs:77–96,277–318,372–472`, `gix/src/status/index_worktree.rs:115–156`, `gix/src/config/cache/access.rs:350–377`. |
| 내용 | 기본 `FastEq`는 크기가 확실히 다르면 본문을 건너뛴다. 필요할 때 파일을 열고 attributes와 clean 필터를 적용해 blob OID를 비교한다. 실제 symlink는 `read_link`를 호출한다. racy 변경은 size=0, stat만 바뀌면 `NeedsUpdate`를 요청한다. `Outcome::write_changes()`를 호출할 때만 기록하며 probe는 호출하지 않았다. O `gix/src/status/iter/mod.rs`의 `FastEq` 호출(:132, :196), `gix-status/src/index_as_worktree/{traits.rs:130–157,function.rs:451–523,593–640}`, `gix/src/status/iter/types.rs:81–124`. |
| Untracked·ignore | 별도 dirwalk가 디렉터리를 열어 index·중첩 저장소·pathspec·ignore 규칙으로 분류한다. `.gitignore`, `info/exclude`, 사용자 excludes를 적용하고 조건에 따라 index의 ignore blob을 읽는다. `status.showUntrackedFiles=normal`은 디렉터리를 접고, `no`는 walk를 생략하며, `all`은 개별 경로를 낸다. ignored 반환·접기와 index→worktree rename은 API 옵션이다. O `gix/src/status/{mod.rs:77–119,platform.rs:14–44,94,index_worktree.rs:106–110}`, `gix/src/repository/attributes.rs:27–62`, `gix-dir/src/walk/{readdir.rs:47–133,classify.rs:139–329}`, `gix-worktree/src/stack/state/ignore.rs:90–132`. |
| Submodule | gitlink의 worktree 항목이 디렉터리일 때 콜백을 호출한다. `.gitmodules`·설정과 ignore를 읽으며 유효한 `diff.ignoreSubmodules`가 개별 ignore를 덮을 수 있다. `Submodule::status_opts()`는 index OID와 checkout HEAD를 조회하고 필요하면 하위 status도 돈다. `Dirty`는 하위 변경 검사 생략, `Untracked`는 하위 dirwalk 생략, `check_dirty`는 첫 변경에서 중단이다. inactive 표지만으로 모든 검사를 생략하지 않는다. O `gix-status/src/index_as_worktree/function.rs:413–424`, `gix/src/status/index_worktree.rs:230–319`, `gix/src/status/iter/types.rs:14–18`, `gix/src/submodule/mod.rs:530–610`. |
| 스레드 | `max-performance`에는 `parallel`이 들어간다. tree-index producer와 worktree producer를 병행하고 worktree 쪽은 dirwalk와 추적 entry의 chunk 처리를 겹친다. `index_worktree_options_mut`의 `thread_limit` 기본값은 macOS 3, 그 밖에서 가용 논리 코어다. 1로 제한해도 상위 producer와 dirwalk는 남는다. `parallel` 없는 빌드는 결과를 먼저 모은다. 병렬 이벤트 순서는 호출자가 복원해야 한다. O `gix/Cargo.toml:329–349`, `gix/src/status/iter/{mod.rs:25–42,68–124,types.rs:21–29}`, `gix-status/src/index_as_worktree_with_renames/mod.rs:86–182`, `gix-status/src/index_as_worktree/{function.rs:80–86,types.rs:14–33}`. |

## 2. Linux 실측

WSL2 `6.18.58.1-microsoft-standard-WSL2`, x86-64, i7-14700K, 가용 논리 CPU 20개. 세 원본은 R5의 전체 이력 clone이다. HEAD는 rust `dc658f12508b07c607491bf9f8c9e63f441c6832`, git `dbf0ae4b031f87a2770f0f1c1d9c7db24354236f`, cargo `d3fb0863100f26c643d2cc19b3ad8db84c66a7e8`다. status는 `git clone --local` 사본에서 실행했다. rust 사본에 초기화된 서브모듈 10개의 gitdir·worktree와 설정을 복제했다. 동일 사본의 `README.md`에 append해 dirty를 만들고 복원했다. 나머지 명령은 원본에서 읽었다. [시간 원자료의 metadata](data/R10-timings.json)

독립 `[workspace]` release probe다. Git은 매번 프로세스를 띄워 stdout·stderr 수집까지 wall time을 쟀다. gix는 프로세스 안의 `open()`과 처리·출력 바이트 구성 시간을 쟀다. probe 시작·파이프 쓰기·핸들 해제·데몬 IPC는 gix 타이머 밖이다. Git은 출력 확인 실행 후 10회, gix는 첫 반복을 제외한 10회의 중앙값이다. 페이지 캐시를 비우지 않았다. Git status 옵션별로 쓰기 가능 상태에서 3회 준비하고 계측 때 `GIT_OPTIONAL_LOCKS=0`을 적용했다. 아래 행은 stdout 바이트와 종료 코드가 일치했다. Git stderr는 비어 있었고 gix stderr는 별도 계측 채널로 썼다. P `measure.py:16–21,56–92,168–213`, [시간 원자료](data/R10-timings.json).

### Status

단위 ms. 합계는 회차별 open+처리의 중앙값이며 재사용은 같은 핸들의 워밍업 이후 처리 시간이다. FSM+UNTR 행의 gix는 Git이 두 확장을 기록한 index를 읽었다. 옵션을 바꾼 사이에 새 블록을 실행했으므로 gix의 블록 간 차이를 옵션 효과로 해석할 수 없다. [시간 원자료](data/R10-timings.json)

| 저장소 | 트리 | Git 옵션 | Git | gix open | gix 처리 | gix 합계 | gix 재사용 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| rust | clean | 기본 | 110.522 | 0.167 | 61.240 | 61.398 | 52.446 |
| rust | clean | UNTR | 47.761 | — | — | — | — |
| rust | clean | FSM | 105.966 | — | — | — | — |
| rust | clean | FSM+UNTR | 38.354 | 0.174 | 63.426 | 63.596 | 63.354 |
| rust | dirty | 기본 | 108.783 | 0.169 | 63.029 | 63.197 | 54.668 |
| rust | dirty | UNTR | 48.180 | — | — | — | — |
| rust | dirty | FSM | 107.374 | — | — | — | — |
| rust | dirty | FSM+UNTR | 36.838 | 0.182 | 62.432 | 62.605 | 52.403 |
| git | clean | 기본 | 4.818 | 0.123 | 3.950 | 4.084 | 3.228 |
| git | clean | UNTR | 3.121 | — | — | — | — |
| git | clean | FSM | 4.705 | — | — | — | — |
| git | clean | FSM+UNTR | 2.714 | 0.117 | 3.842 | 3.960 | 3.272 |
| git | dirty | 기본 | 4.969 | 0.123 | 3.817 | 3.942 | 3.731 |
| git | dirty | UNTR | 3.126 | — | — | — | — |
| git | dirty | FSM | 4.673 | — | — | — | — |
| git | dirty | FSM+UNTR | 2.616 | 0.126 | 3.848 | 4.010 | 3.378 |
| cargo | clean | 기본 | 8.188 | 0.117 | 6.726 | 6.836 | 6.704 |
| cargo | clean | UNTR | 3.547 | — | — | — | — |
| cargo | clean | FSM | 8.923 | — | — | — | — |
| cargo | clean | FSM+UNTR | 2.940 | 0.149 | 7.526 | 7.681 | 6.585 |
| cargo | dirty | 기본 | 8.196 | 0.142 | 7.134 | 7.273 | 6.455 |
| cargo | dirty | UNTR | 3.654 | — | — | — | — |
| cargo | dirty | FSM | 8.563 | — | — | — | — |
| cargo | dirty | FSM+UNTR | 2.592 | 0.120 | 6.958 | 7.085 | 6.066 |

기본 clean 대비 FSM+UNTR clean에서 Git의 stat 수는 rust **113,860 → 2,687**, git **5,472 → 150**, cargo **6,539 → 122**로 줄었다. gix fresh는 같은 warmed index에서도 stat이 **114,141 / 5,518 / 6,664**회였다. Rust의 FSM 단독은 stat을 크게 줄였지만 여전히 dir 호출이 **23,641회**여서 Git wall time은 **105.966 ms**였다. 두 옵션을 함께 켜면 **38.354 ms**였다. [시간](data/R10-timings.json), [시스템 호출](data/R10-syscalls.json).

### 다른 읽기 명령

log는 `git log -n 20 --format=%H`. 경로 한정은 rust `INSTALL.md`, git `Documentation/git-am.adoc`, cargo `doc/book/src/faq.md`다. probe의 무경로는 commit-time walk, 단일 리터럴 경로는 TREESAME을 구현한 별도 walk다. diff는 `git diff --name-status -z HEAD~50..HEAD`, 그리고 `--no-renames`를 각각 비교했다. 서브모듈 목록은 초기화와 관계없는 선언을 `git config --null --file .gitmodules --get-regexp '^submodule\..*\.path$'`로 조회했다. status는 `git submodule status`의 describe 접미사까지 비교했다. P `probe/src/main.rs`의 `log`, `diff`, `submodule`, [시간 원자료](data/R10-timings.json).

| 저장소 | 명령 | Git (ms) | gix open (ms) | gix 처리 (ms) | gix 합계 (ms) |
| --- | --- | --- | --- | --- | --- |
| rust | rev-parse HEAD | 0.662 | 0.071 | 0.005 | 0.078 |
| rust | log %H | 1.604 | 0.112 | 1.377 | 1.495 |
| rust | log %H, 경로 1개 | 365.870 | 0.182 | 423.346 | 423.521 |
| rust | diff --no-renames | 23.291 | 0.176 | 24.055 | 24.249 |
| rust | diff, 기본 rename | 35.128 | 0.174 | 31.673 | 31.850 |
| rust | 서브모듈 선언 목록 | 0.752 | 0.075 | 0.045 | 0.122 |
| rust | submodule status | 207.171 | 0.116 | 215.239 | 215.351 |
| rust | open만 | — | 0.073 | 0.000 | 0.073 |
| git | rev-parse HEAD | 0.696 | 0.069 | 0.005 | 0.075 |
| git | log %H | 1.425 | 0.097 | 0.412 | 0.507 |
| git | log %H, 경로 1개 | 342.150 | 0.172 | 565.002 | 565.174 |
| git | diff --no-renames | 2.984 | 0.109 | 1.754 | 1.864 |
| git | diff, 기본 rename | 2.905 | 0.105 | 1.638 | 1.742 |
| git | open만 | — | 0.070 | 0.000 | 0.070 |
| cargo | rev-parse HEAD | 0.727 | 0.067 | 0.005 | 0.072 |
| cargo | log %H | 1.131 | 0.096 | 0.357 | 0.451 |
| cargo | log %H, 경로 1개 | 68.585 | 0.156 | 69.212 | 69.365 |
| cargo | diff --no-renames | 2.002 | 0.097 | 1.438 | 1.536 |
| cargo | diff, 기본 rename | 3.011 | 0.116 | 2.053 | 2.170 |
| cargo | open만 | — | 0.050 | 0.000 | 0.050 |

### 파일 접근

`apt-get download strace`와 `dpkg-deb -x`로 로컬에 푼 strace 6.19를 사용했다. 각 행은 시간 계측과 별도로 `strace -f -qq -c -U name,calls,errors -e trace=%file,getdents64,fstat` 한 번을 실행한 호출 수다. 스레드·자식과 실패한 호출을 포함한다. open은 `open/openat/openat2/creat`, stat은 `stat/lstat/fstat/newfstatat/statx/fstatat64`, dir은 `getdents64` 합이다. `access`류와 실패 횟수는 원자료에 있다. 디렉터리 open은 open에 포함되며 getdents 수와 디렉터리 수는 다르다. Git과 gix fresh에는 실행 파일 진입·로더 접근이 들어간다. reuse는 2회 실행 집계에서 1회 실행을 뺀 두 번째 요청의 한계 호출 수다. 미리 띄운 Git 데몬 자체의 I/O는 집계 밖이다. P `measure.py:94–122,192–212`, [시스템 호출 원자료](data/R10-syscalls.json).

| 저장소 | 명령/조건 | Git open/stat/dir | gix fresh open/stat/dir | gix reuse open/stat/dir |
| --- | --- | --- | --- | --- |
| rust | clean · 기본 | 16,709/113,860/23,641 | 12,264/114,156/23,657 | 12,239/114,078/23,653 |
| rust | clean · UNTR | 774/113,888/44 | — | — |
| rust | clean · FSM | 16,740/14,452/23,641 | — | — |
| rust | clean · FSM+UNTR | 805/2,687/44 | 12,264/114,141/23,657 | — |
| rust | dirty · 기본 | 16,709/113,862/23,641 | 12,264/114,179/23,657 | 12,239/114,080/23,653 |
| rust | dirty · UNTR | 774/113,890/44 | — | — |
| rust | dirty · FSM | 16,740/14,455/23,641 | — | — |
| rust | dirty · FSM+UNTR | 805/2,690/44 | 12,264/114,153/23,657 | — |
| rust | rev-parse HEAD | 14/49/0 | 16/41/2 | — |
| rust | log %H | 27/61/4 | 22/62/4 | — |
| rust | log %H, 경로 1개 | 27/61/4 | 20/59/4 | — |
| rust | diff --no-renames | 30/84/4 | 31/76/4 | — |
| rust | diff, 기본 rename | 689/176/4 | 32/76/4 | — |
| rust | 서브모듈 선언 목록 | 12/37/0 | 15/41/2 | — |
| rust | submodule status | 1,364/4,751/320 | 314/1,469/202 | — |
| rust | open만 | — | 14/37/2 | — |
| git | clean · 기본 | 319/5,472/455 | 272/5,518/455 | 247/5,453/451 |
| git | clean · UNTR | 79/5,480/4 | — | — |
| git | clean · FSM | 321/367/455 | — | — |
| git | clean · FSM+UNTR | 81/150/4 | 272/5,518/455 | — |
| git | dirty · 기본 | 319/5,474/455 | 272/5,518/455 | 247/5,453/451 |
| git | dirty · UNTR | 79/5,482/4 | — | — |
| git | dirty · FSM | 321/370/455 | — | — |
| git | dirty · FSM+UNTR | 81/153/4 | 272/5,518/455 | — |
| git | rev-parse HEAD | 14/49/0 | 16/41/2 | — |
| git | log %H | 27/61/4 | 22/62/4 | — |
| git | log %H, 경로 1개 | 27/61/4 | 20/59/4 | — |
| git | diff --no-renames | 28/80/4 | 31/76/4 | — |
| git | diff, 기본 rename | 28/80/4 | 31/76/4 | — |
| git | open만 | — | 14/37/2 | — |
| cargo | clean · 기본 | 2,556/6,539/3,302 | 1,697/6,664/3,302 | 1,673/6,602/3,298 |
| cargo | clean · UNTR | 70/6,539/4 | — | — |
| cargo | clean · FSM | 2,559/1,771/3,302 | — | — |
| cargo | clean · FSM+UNTR | 73/122/4 | 1,697/6,664/3,302 | — |
| cargo | dirty · 기본 | 2,556/6,541/3,302 | 1,697/6,664/3,302 | 1,673/6,602/3,298 |
| cargo | dirty · UNTR | 70/6,541/4 | — | — |
| cargo | dirty · FSM | 2,559/1,774/3,302 | — | — |
| cargo | dirty · FSM+UNTR | 73/125/4 | 1,697/6,664/3,302 | — |
| cargo | rev-parse HEAD | 14/49/0 | 16/41/2 | — |
| cargo | log %H | 27/60/4 | 22/62/4 | — |
| cargo | log %H, 경로 1개 | 27/60/4 | 20/59/4 | — |
| cargo | diff --no-renames | 28/80/4 | 31/76/4 | — |
| cargo | diff, 기본 rename | 43/80/4 | 32/76/4 | — |
| cargo | open만 | — | 14/37/2 | — |

gix 상위 저장소 clean/dirty의 추적 lstat은 **65,294 / 4,877 / 3,102회**(rust/git/cargo), dirwalk `read_dir`는 **4,904 / 225 / 1,649회**였다. 하위 모듈 내부 카운터는 여기에 합산되지 않는다. 크기가 바뀐 README의 본문 읽기는 이 카운터에서 0회였다. 크기를 유지하는 편집은 본문 해시가 필요할 수 있다. 추적 worker만 1개로 제한한 fresh clean은 **123.466 / 5.256 / 7.099 ms**, 기본 병렬은 **61.398 / 4.084 / 6.836 ms**였다. [시간 원자료](data/R10-timings.json), O `gix-status/src/index_as_worktree/traits.rs:135–156`.

Rust의 `submodule status`는 Git 측 `execve` 58회, gix probe 측 1회였다. 여기에는 본체 시작과 하위 프로세스의 실행 이미지 교체가 포함된다. R5의 Trace2 `child_start`와 정의가 다르다. open은 **1,364 → 314회**, stat은 **4,751 → 1,469회**로 줄었지만, Linux wall time은 Git **207.171 ms**, gix 처리·open **215.351 ms**였다. 호출 건수에 단가가 붙는 Windows에서는 별도로 손익을 검증할 가치가 있다. [시간](data/R10-timings.json), [시스템 호출](data/R10-syscalls.json), [R5](R5-target-repos-baseline.md).

## 3. Fsmonitor 연동

- **통신은 공개 API다.** [gix-fsmonitor 0.1.0](https://docs.rs/crate/gix-fsmonitor/0.1.0)은 hook v1/v2와 native daemon IPC 클라이언트, opt-in `server`/`daemon`, Tokio 경로를 제공한다. `gix`의 `fsmonitor` 기능에서 `gix::fsmonitor::client::daemon::query()`를 쓸 수 있고 `Repository::fsmonitor_server()`는 server 기능에서 쓴다. Unix 소켓과 Windows named pipe를 지원한다. Linux의 이미 떠 있는 Git 데몬에 연결할 수 있으며, 클라이언트의 기본 Git 자동 시작 경로는 macOS·Windows로 제한된다. O `gix/Cargo.toml:175–190`, `gix-fsmonitor/src/client/{mod.rs:1–6,daemon.rs:36–99}`, `gix/src/repository/fsmonitor.rs:119–169`.
- **출시 status는 자동으로 연결하지 않는다.** `gix-index`는 `FSMN`의 버전별 토큰과 EWAH dirty bitmap을 디코딩한다. 공개 `State::fs_monitor()`로 확장 존재를 확인할 수 있지만 내부 필드는 비공개다. status의 tracked loop에는 `FSMONITOR_VALID` 건너뛰기가 있지만, 소비자가 호출하는 출시 iterator는 FSMN에서 토큰을 꺼내 IPC를 질의하거나 플래그를 세우지 않는다. O `gix-index/src/extension/{decode.rs:31–35,fs_monitor.rs:18–43,mod.rs:66–78}`, `gix-index/src/access/mod.rs:663–666`, `gix/src/status/iter/mod.rs:42–68`, `gix-status/src/index_as_worktree/function.rs:277–285`.
- **Linux에서 IPC와 status를 대조했다.** 세 사본 모두 내장 Git 데몬 시작에 성공했고, 준비 후 gix는 `FSMN=true UNTR=true`를 읽었다. 별도 gix IPC 질의는 빈 토큰에 `/`(전체 재검사), 받은 토큰에 변경 없음, README를 수정한 뒤 `README.md`를 반환했다. 두 옵션을 local config에 실제로 저장한 cargo 추가 사본에서 Git은 소켓에 연결했고 gix status는 연결 없이 상위 추적 lstat 3,102회를 수행했다. 출력은 같았다. G `fsmonitor.c:506–570,646–717`, [시간 원자료 metadata](data/R10-timings.json), [가속 기능 추적](data/R10-accelerators.json).
- **호출자가 붙일 부분.** 자체 체크포인트를 관리하거나 FSMN을 별도로 해석하고, 유효성이 입증된 index 사본의 안전한 항목에 `Flags::FSMONITOR_VALID`를 설정해 `Platform::index()`에 전달할 수 있다. Git과 상태를 공유하려면 신뢰 설정·endpoint, 토큰 수명, overflow/재시작 시 전체 재검사, 디렉터리 이동·삭제와 하위 gitlink, index 교체 후 entry 대응, refresh 결과 영속화까지 다뤄야 한다. tracked 플래그를 세워도 dirwalk와 HEAD→index 비용은 남는다. Git은 이벤트로 추적 경로와 UNTR을 함께 무효화한다. O `gix-index/src/access/mod.rs:502,512`, `gix/src/status/platform.rs:81–87`, `gix-status/src/index_as_worktree/function.rs:277–285`, G `fsmonitor.c:199–232,646–717,755–812`, [#3153](https://github.com/GitoxideLabs/gitoxide/pull/3153).

## 4. UNTR·commit-graph·MIDX·Windows fscache

| 기능 | 조건과 확인 결과 |
|---|---|
| **UNTR** | index codec과 `State::untracked()`가 있다. 출시 status는 그 정보를 연결하지 않고 index와 ignore 스택을 기반으로 호출마다 dirwalk한다. Git은 디렉터리 stat, ignore 파일·옵션 및 fsmonitor 이벤트로 캐시를 검증·무효화한다. gix에서 warmed UNTR 재사용은 #3153 범위다. O `gix-index/src/extension/{decode.rs:31–33,untracked_cache.rs:86}`, `gix-index/src/write.rs:146–159`, `gix-status/src/index_as_worktree_with_renames/mod.rs:67–132`, G `fsmonitor.c:675–717` 및 `dir.c:2528`의 `valid_cached_dir`. |
| **Commit-graph** | 공개 rev-walk는 기본 활성인 `core.commitGraph`를 존중한다. graph 파일이 있어야 하며 shallow 또는 활성 replace refs는 제외한다. `use_commit_graph(false)`로 끌 수 있다. gix reader는 부모·시간·트리·generation을 읽는다. 이 릴리스 parser와 rev-walk에서는 변경 경로 Bloom 사용이 확인되지 않았다. Git은 지원되는 pathspec과 Bloom 데이터가 있으면 트리를 비교하기 전에 거른다. P의 경로 제한 구현은 커밋과 트리를 직접 조회한다. O `gix/src/{repository/graph.rs:29–51,revision/walk.rs:291–335}`, `gix-commitgraph/src/file/{mod.rs:17–24,init.rs:54–151}`, G `revision.c:708–774`. |
| **MIDX** | `core.multiPackIndex` 기본 true. ODB가 pack을 조회할 때 파싱이 가능하고 객체 해시 종류가 맞는 `objects/pack/multi-pack-index`를 열며, 거기에 없는 개별 pack index는 유지한다. MIDX를 읽지 못하면 개별 index로 돌아간다. 기본 시간 비교군에는 graph와 MIDX 파일이 없었다. cargo 추가 사본에 두 파일을 만들어 무경로 gix log의 성공적인 open을 관찰했고 두 설정을 끄면 해당 open이 사라졌다. 다중 pack 파일의 절감량은 미측정이다. O `gix/src/config/cache/init.rs:122–128`, `gix-odb/src/store_impls/dynamic/load_index.rs:475–551`, [가속 기능 추적](data/R10-accelerators.json). |
| **병렬 stat과 Windows fscache** | Linux의 병렬 stat은 호출을 겹쳐 실행한다. Windows에서 `core.fscache` 기본 true면 각 worker가 부모 디렉터리를 필요할 때 열거한다. `DirEntry::metadata()`에서 열거 데이터를 재사용하고 miss는 live lstat으로 보완한다. 요청이 끝나면 폐기한다. Git for Windows는 `NtQueryDirectoryFile` 배치와 preload 캐시 병합을 사용하므로 I/O 패턴이 다를 수 있다. Linux에서는 gix fscache 분기가 컴파일되지 않는다. O `gix/src/status/index_worktree.rs:117–121`, `gix-status/src/index_as_worktree/function.rs:127–128,394–410`, `gix-status/src/fscache.rs:1–16,53–103`, [R2b](R2b-git-for-windows.md). |

## 5. 바이트 호환 위험

| 명령 | gix가 제공하는 재료와 호출자 책임 |
|---|---|
| **`status --porcelain=v2 -b`** | `Head`와 upstream ref 이름은 얻을 수 있다. 호출자가 Git의 ref 단축명과 detached/initial·missing upstream 헤더를 만들고 양쪽에서만 도달하는 커밋을 세어 `branch.ab`를 계산한다. probe는 같은 OID의 +0/-0만 지원한다. staged와 unstaged 이벤트를 경로별로 합쳐 XY, 각 모드·OID, submodule의 S/C/M/U 비트와 정렬을 복원한다. staged rewrite의 source/dest·similarity와 충돌의 stage 1/2/3 모드·OID는 얻을 수 있지만, `2`/`u` 레코드와 누락 stage의 0 표기, worktree 모드, untracked/ignored 접기와 slash, `core.quotePath` 및 `-z` 직렬화는 호출자 책임이다. fixture에서 `branch.ab +1 -0`, `2 R. … R100 <새경로>\t<옛경로>`, `u UU …`, 개행·탭·UTF-8 인용과 `-z` 원본을 확인했다. 특수 파일 타입 판정에도 문서화된 차이가 있다. O `gix/src/{head/mod.rs:155,reference/remote.rs:52,status/iter/types.rs:55}`, `gix-status/src/index_as_worktree/types.rs:109–119,180–213`, G `remote.c:2249–2347`, `wt-status.c:2335–2691`, [fixture](data/R10-fixtures.json). |
| **`log --format=…`** | 커밋 walk와 객체의 message·author·committer, 축약 OID를 쓸 수 있다. 동시각 정렬, merge/경로 history simplification, `--follow`, replace·shallow 조건을 맞춰야 한다. `%s`의 여러 줄 합치기, `%aN`의 mailmap, `%h` 길이와 충돌, 날짜·타임존, encoding·decoration, 마지막 개행이 별도 호환 지점이다. fixture에서 `%s`는 `Subject line continues here`, `%an`과 `%aN`은 각각 `R10 Fixture`와 `Mapped User`였다. 시간 표는 `%H`와 지정 경로에서 성립한다. O `gix/src/object/commit.rs:49–116`, `gix/src/revision/walk.rs:20–66`, G `revision.c:965`의 `try_to_simplify_commit`, `pretty.c:777–807,915,1735–1769`, [fixture](data/R10-fixtures.json). |
| **`diff --name-status`** | gix tree diff에서 old/new 모드·OID·경로·rewrite를 얻는다. 호출자가 파일 레코드를 추리고 typechange(T), rename/copy 점수와 정렬을 맞춘다. 개행 형식은 C 인용과 탭, `-z`는 원시 바이트와 NUL이다. 같은 rename의 경로 순서는 Git status가 대상→원본, Git diff가 원본→대상이며 fixture에서 확인했다. 세 저장소의 기본 rename 비교가 일치했어도 diffcore의 한도·유사도 경계·동점, copy, pathspec, typechange, orderfile 일반 동등성은 미확인이다. O `gix/src/repository/diff.rs:41–78`, `gix/src/object/tree/diff/mod.rs:15–110`, G `diff.c:6450–6491,6641–6705`, [fixture](data/R10-fixtures.json). |
| **`submodule status`** | 선언·활성 상태, index gitlink OID, 하위 HEAD를 얻는다. Git은 index gitlink 순서로 `-`(미초기화/비활성), 공백(일치), `+`(상이), `U`(충돌)와 OID를 정한다. 하위의 dirty 파일은 이 포인터 비교에서 무시한다. 접미사는 하위에서 `describe` → `--tags` → `--contains` → `--all --always` 순의 첫 성공값이다. gix는 annotated/all tags/all refs 및 축약 fallback을 제공한다. probe는 rust의 `heads/main`, `heads/master`, 축약 OID, `-`를 재현했다. `--contains`, 일반 ref prefix, 충돌/다른 checkout/recursive/cached의 전체 호환은 미확인이다. O `gix/src/submodule/mod.rs:179–221,303–326`, `gix/src/commit/mod.rs:97–105,189–267`, G `builtin/submodule--helper.c:181–210,721–825`, [시간 원자료](data/R10-timings.json). |

## 6. 로드맵

2026-12-10에 공식 릴리스, `gh pr list`·`gh issue list`와 개별 API를 읽기 전용으로 조회했다. 최신 제품은 [gitoxide v0.62.0](https://github.com/GitoxideLabs/gitoxide/releases/tag/v0.62.0), 최신 라이브러리는 [gix/v0.91.0](https://github.com/GitoxideLabs/gitoxide/releases/tag/gix%2Fv0.91.0)이다. 열린 변경의 배포 일정은 미확인이다.

| 분야 | 출시 범위와 진행 |
|---|---|
| Status | tree/index, index/worktree, untracked·rename·submodule 기반 기능이 있다. CLI 자체는 단순 formatter를 쓴다. 경로 선택과 untracked 디렉터리 접기의 차이는 [열린 #3290](https://github.com/GitoxideLabs/gitoxide/issues/3290)과 [수정 제안 #3289](https://github.com/GitoxideLabs/gitoxide/pull/3289)에 재현돼 있다. O `gitoxide-core/src/repository/status.rs:135–198,274–295`. |
| Fsmonitor | 0.62.0/0.91.0에 daemon 관리, embeddable server, async API가 출시됐다. [열린 #3153](https://github.com/GitoxideLabs/gitoxide/pull/3153)은 추적 생략과 FSMN·UNTR 갱신을 status에 연결하고 [열린 #3212](https://github.com/GitoxideLabs/gitoxide/pull/3212)는 상주 앱의 증분 스냅샷과 submodule 감시 작업이다. startup/fence 수정 [#3257](https://github.com/GitoxideLabs/gitoxide/pull/3257)는 12월 2일 병합됐고 조사 시점의 최신 릴리스보다 뒤다. O `CHANGELOG.md:29–58`, `gix/CHANGELOG.md:350–405`. |
| Sparse index | `sdir` marker와 sparse index 쓰기 이력이 있다. status의 index 비교는 sparse entry를 거부한다. fixture에서 Git은 clean, gix는 `Cannot diff indices that contain sparse entries`였다. 원 이슈 [#562](https://github.com/GitoxideLabs/gitoxide/issues/562)는 closed/not planned. 대체 열린 구현 PR은 조회 범위에서 미확인이다. O `crate-status.md:817–832,902–915`, `gix-diff/src/index/function.rs:24–45`, [fixture](data/R10-fixtures.json). |
| Reftable | 미지원 저장소의 HEAD 오류를 설명하는 [#2970](https://github.com/GitoxideLabs/gitoxide/pull/2970)은 병합됐고 Git으로 만든 reftable에서 해당 오류를 재현했다. 원 이슈 [#109](https://github.com/GitoxideLabs/gitoxide/issues/109)는 closed/not planned, [연구 #2798](https://github.com/GitoxideLabs/gitoxide/discussions/2798)이 있다. [백엔드 #2965](https://github.com/GitoxideLabs/gitoxide/pull/2965)와 [테스트 #3011](https://github.com/GitoxideLabs/gitoxide/pull/3011)은 미병합 종료다. O `gix-ref/src/store/file/loose/reference/decode.rs:28`, `crate-status.md:1090–1097`, [fixture](data/R10-fixtures.json). |
| Push | refspec·`@{push}` 해석과 transport 일부가 있다. 프로토콜 API의 명령은 LsRefs/Fetch이며 원격 갱신은 backlog다. [#2894](https://github.com/GitoxideLabs/gitoxide/pull/2894)는 refspec 개선, [논의 #2810](https://github.com/GitoxideLabs/gitoxide/discussions/2810)은 소비자의 push 요구사항이다. 출시된 end-to-end 구현이나 열린 구현 PR은 조회 범위에서 미확인이다. O `gix-protocol/src/lib.rs:32–36`, `crate-status.md:53,590–595`. |
| Submodule update | 열기·목록·상태와 `Submodule::update()`의 설정값 조회가 공개돼 있다. 해당 API는 설정을 반환하고 Git CLI의 checkout/fetch workflow는 backlog다. 최근 릴리스에서는 opener와 설정 신뢰 경계를 개선했다. 열린 구현 PR은 조회 범위에서 미확인이다. [gix 0.90.0 릴리스](https://github.com/GitoxideLabs/gitoxide/releases/tag/gix-v0.90.0), O `gix/CHANGELOG.md:1465`, `gix/src/submodule/mod.rs:139–142,319–326`, `crate-status.md:215–220,865–869`. |

## 종합

1. **직접 처리 순서.** 일반 files ref의 `rev-parse HEAD`부터 시작한다. 다음은 무경로 `log -n … --format=%H`와 rename을 끈 tree-to-tree `diff --name-status -z`의 제한된 형태다. diff의 이득은 저장소별로 달라 rust의 no-renames 행에서는 Linux 시간 이득이 없었다. 서브모듈 선언 목록과 gitlink/HEAD는 구조화 질의에 적합하다. CLI `submodule status`는 바이트를 맞췄고 자식 실행을 없앨 수 있지만 describe 비용과 접미사 호환부터 해결해야 한다. 전체 status, 경로 history, 임의 pretty 포맷은 차등 fixture를 확대하기 전 Git에 넘긴다. [시간 원자료](data/R10-timings.json), [시스템 호출](data/R10-syscalls.json), [설계](../DESIGN.md).
2. **새로 여는 비용.** `open` 단독 warm 중앙값은 rust/git/cargo **0.073 / 0.070 / 0.050 ms**, 기본 clean status 내 open은 **0.167 / 0.123 / 0.117 ms**였다. clean status의 fresh 대비 재사용 개선은 **8.952 / 0.856 / 0.132 ms**다. 재사용 효과에는 open 절감 외에 parsed index 재사용과 lazy ODB·refs 접근 변화가 들어간다. 이 Linux 결과에서는 요청당 open을 유지할 근거가 있다. `rev-parse HEAD`에서 open이 gix 시간의 대부분이지만 fresh 총합 **0.072–0.078 ms**는 Git의 **0.662–0.727 ms**보다 작았다. Windows에서 캐시 필요성이 확인되면 객체 재사용부터 평가하고 config/include·HEAD·ref·index와 외부 repack의 일관성을 검증해야 한다. O `gix/src/repository/index.rs:119`, [시간 원자료](data/R10-timings.json), [설계](../DESIGN.md).
3. **Windows status의 조건.** 추적 항목에는 fsmonitor 체크포인트와 안전한 유효 비트, untracked에는 UNTR 또는 동등한 디렉터리·ignore 무효화를 연결한다. 전수 검사로 돌아갈 때는 Windows fscache로 부모 디렉터리 I/O를 묶는다. Git for Windows의 preload·fscache·fsmonitor 활성 상태와 동일 바이트로 비교하며 하위 저장소·필터·HEAD→index 비용, fallback, 데몬 IPC를 함께 센다. Linux에서는 핸들 재사용 상태도 튜닝한 Git보다 느렸다. 사내 Windows I/O와 속도 순위는 미확인이다. [시간 원자료](data/R10-timings.json), [시스템 호출](data/R10-syscalls.json), [R2b](R2b-git-for-windows.md), [#3153](https://github.com/GitoxideLabs/gitoxide/pull/3153).

`cargo xtask check`는 `xtask: check ok`로 끝났다.
