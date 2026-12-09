# R6b. 버전 관리 도구의 상주 프로세스 구현 분석: 캐시 무효화와 폴백

- 조사일: 2026-12-10. R1(웹 조사)이 넓게 훑은 선례 가운데 다섯 대상(Mercurial `chg`·`rhg`, Sapling, Watchman, gitstatusd, Gitaly)의 소스를 직접 읽었다. 비교 기준으로 git 본체, Git for Windows, gix, Rust 표준 라이브러리의 소스도 함께 봤다.
- 질문: 우리 설계에서 가장 위험한 두 지점은 "캐시 무효화"와 "처리 못 하는 요청의 폴백"이다. 선례는 이 둘을 어떻게 풀었고, 우리는 무엇을 어떤 순서로 가져와야 하는가.
- 표기: "추정"은 소스에서 직접 확인하지 못한 내 해석이다. "미확인"은 확인하지 못한 사실이다. 받은 저장소는 빌드하거나 실행하지 않았으므로 동작 주장은 모두 소스 읽기에 근거한다.
- 받은 소스 안에 에이전트에게 주는 지시문이 있었다(Mercurial sdist의 `AGENTS.md`, Gitaly의 `AGENTS.md`·`CLAUDE.md`). 자료로만 보고 따르지 않았다.

## 0. 확인한 소스

경로는 저장소 루트 기준이다. 본문의 `[약어] 파일:줄`은 아래 기준점의 상대 경로를 가리킨다.

| 약어 | 대상 | 기준(태그·커밋) | 위치 |
|---|---|---|---|
| HG | Mercurial 7.2.6 (PyPI sdist. `repo.mercurial-scm.org`는 R1에서 봇 차단을 확인했다) | sdist sha256 `925cae0d…31799` | `.scratch/r6b/hg/mercurial-7.2.6/` |
| GS | romkatv/gitstatus | master `039ac1b` (2026-11-08). 최신 릴리스 v1.5.5(2024-03-30)는 오래돼서 master를 읽었다 | `.scratch/r6b/gitstatus/` |
| WM | meta/watchman | 태그 `v2026.12.07.00` = `eb2d9fa` | `.scratch/r6b/watchman/` (필요한 디렉터리만 sparse로 받음) |
| SL | facebook/sapling | 최신 릴리스 `0.2.20261103-145137+6282ac56` = `3b4d56d` | `.scratch/r6b/sapling/` (sparse) |
| GL | gitlab-org/gitaly | 태그 `v19.6.3` → 커밋 `4db0741` | `.scratch/r6b/gitaly/` (sparse). CHANGELOG는 `.scratch/r6b/gitaly-CHANGELOG.md`로 추출 |
| G | git/git | `v2.98.0-rc1` = `dbf0ae4` (R2a가 받은 clone을 재사용) | `.scratch/r2a/git/` |
| GFW | git-for-windows/git | `v2.56.1.windows.2` = `730154c` (R2b clone 재사용) | `.scratch/r2b/git-for-windows/` |
| GIX | gix-status 0.38.0, gix-index 0.59.0 (`cargo search`로 둘 다 crates.io 최신임을 확인) | crates.io | `~/.cargo/registry/src/index.crates.io-*/` |
| RS | Rust std 1.100.1 (`rust-src`) | 툴체인 | `~/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/lib/rustlib/src/rust/library/std/src/` |

받은 clone은 모두 `git remote set-url --push origin DISABLED_no_push`로 push를 막았다.

## 1. 한눈에 보기

| 구현 | 메모리에 드는 것 | 바뀐 것을 아는 방법 | 모르면 하는 일 | 폴백 | Windows |
|---|---|---|---|---|---|
| `chg` + command server | import·확장이 끝난 Python 서버 | 요청마다 설정을 다시 읽는다. 설정·환경 해시는 서버 교체, 확장 파일 stat 해시는 서버 종료 | 해시가 다르면 다른 서버로 보내거나 새로 띄운다 | 클라이언트가 연결 전에 판정해 진짜 `hg`를 exec | 미지원(Unix 소켓, fork, fd 전달) |
| `rhg` | 없음(호출마다 새 프로세스) | dirstate-v2에 디렉터리 mtime을 저장한다. 판정 경계는 파일시스템 시계로 정한다 | `read_dir`을 다시 한다 | 미지원을 감지하면 Python `hg`를 exec | 소스가 Unix 전용 API를 쓴다 |
| Sapling | 프로세스 상주 없음. treestate(디스크)에 Watchman clock과 `NEED_CHECK` 저장 | Watchman `since` 질의, fresh instance | treestate 전체를 대조한다 | 같은 프로세스 안에서 내장 Python으로 넘긴다 | 지원(EdenFS는 ProjFS) |
| Watchman | 전체 파일 트리, 각 파일의 stat와 tick | OS 감시 이벤트 + 쿠키 파일 동기화 | overflow면 재수집(stat 비교), 프로세스가 바뀌면 fresh instance | 해당 없음 | 지원(`ReadDirectoryChangesW`) |
| gitstatusd | libgit2 저장소, 파싱한 index, 디렉터리 stat와 미추적 목록, tag DB | 요청마다 stat(ino, size, mtime, mode)을 비교. 시작할 때 디렉터리 mtime 동작을 시험 | 시험에 실패하면 디렉터리 캐시를 끈다 | 없음. 형식이 다른 축약 출력을 낸다 | 네이티브 미지원 |
| Gitaly catfile | 장수 `git cat-file --batch-command` 프로세스 | 감지하지 않는다. TTL 10초와 키(시간 버킷, 객체 디렉터리, MVCC manifest)로 수명을 제한 | 해당 없음 | 프로세스가 dirty면 버리고 새로 띄운다 | 서버 전용(Linux) |

## 2. 캐시 무효화

### 2.1 Mercurial `chg`: "요청마다 다시 읽고, 서버 자체를 갈아 치운다"

- **들고 있는 것.** 모듈 import와 확장 로딩이 끝난 Python 프로세스다. 저장소 객체는 기본으로 들고 있지 않다. 서버는 연결마다 `fork()`하고 worker가 저장소를 연다([HG] `mercurial/commandserver.py:711-741`). 저장소를 미리 올려 두는 `repocache`는 실험적 설정이고 기본값이 0이다([HG] `mercurial/configitems.toml:102-104`, `mercurial/commandserver.py:636-640`). 그 코드에는 "storage configuration이 바뀌면 repo를 다시 만들어야 한다"는 TODO가 남아 있다([HG] `mercurial/repocache.py:99`).
- **설정은 요청마다 다시 읽는다.** 클라이언트는 매번 `validate`를 보낸다. 서버는 그때 `_loadnewui`로 설정 파일, `--config`, cwd의 저장소 설정을 새로 읽는다([HG] `mercurial/chgserver.py:282-317`, `:512-570`). 해시는 "서버를 계속 써도 되는가"를 판정하는 데만 쓰고, 설정 내용 자체는 캐시하지 않는다.
- **해시 두 종류.**
  - `confighash`: `alias`, `extensions`, `merge-tools` 같은 민감 섹션의 값과, 정해 둔 환경 변수(`LANG`, `LC_*`, `PATH`, `TZ`, `TERM`, `HGRCPATH`, `PYTHON*` 등)의 해시다([HG] `mercurial/chgserver.py:99-131`, `:134-162`). 값이 다르면 그 해시 이름의 다른 소켓으로 보낸다(`redirect`). 기존 서버는 끄지 않는다. 사용자가 서로 다른 설정을 동시에 쓸 수 있기 때문이다(같은 파일 `:139-143`).
  - `mtimehash`: 확장 모듈, `__version__.py`, Python 실행 파일 각각의 `(mtime, size)` 해시다([HG] `mercurial/chgserver.py:165-219`). 값이 바뀌면 서버는 낡았다고 보고 `unlink`와 `reconnect`를 지시한다(같은 파일 `:557-565`). 주석이 "내용을 읽지 않으므로 100% 신뢰할 수 없다"고 인정한다(`:196-202`). 확장 로딩에 실패하면 `mtimehash`를 빈 값으로 둬서 서버를 무효로 만든다(`:706-713`).
- **소켓 주인 확인.** 새 서버는 임시 이름에 bind한 뒤 rename으로 원자적으로 교체한다. 이전 서버는 소켓 파일의 `(st_ino, mtime)`가 자기 것과 다르면 스스로 끝난다([HG] `mercurial/chgserver.py:715-724`, `:733-761`). 유휴 시간이 `idletimeout`(기본 3600초)을 넘어도 끝난다([HG] `mercurial/configitems.toml:78-79`).
- **stat 기반 파일 캐시(`filecache`)의 동등 조건.** `st_mode`, `st_ino`, `st_dev`, `st_nlink`, uid, gid, size, mtime(초), ctime(초)를 모두 비교한다. `st_ino`가 0이면 캐시하지 않고 매번 "바뀜"으로 본다([HG] `mercurial/posix.py:706-736`, `mercurial/windows.py:677-706`, `mercurial/scmutil.py:1608-1665`). Windows 판에는 `st_mode` 비교가 빠져 있다.
- **같은 초 안의 재기록(racy timestamp).** Mercurial은 **쓰는 쪽이 협조**해서 푼다. 새 stat의 ctime이 이전 ctime과 같으면 모호하다고 보고 mtime을 1초 앞당긴다(`avoidambig`). 주석은 "lock으로 보호되는 파일에만 유효"하다고 적는다([HG] `mercurial/util.py:2582-2652`, `:2667-2670`). 우리 데몬은 git의 쓰기에 끼어들 수 없으므로 이 방법은 그대로 못 쓴다.

### 2.2 `rhg`와 dirstate-v2: "시간이 지났음을 확인한 mtime만 믿는다"

- `rhg`는 호출마다 새 프로세스이므로 프로세스 메모리 캐시가 없다. 대신 디스크의 dirstate-v2에 디렉터리 mtime을 기록해 두고, 그 mtime이 같으면 `read_dir`을 생략한다([HG] `rust/hg-core/src/dirstate/status.rs:513-546`).
- **신뢰 경계를 파일시스템 시계로 정한다.** status를 시작할 때 `.hg` 안에 임시 파일을 만들어 그 mtime을 "지금"으로 쓴다. 시스템 시계를 쓰지 않는 이유는 파일시스템마다 시각 해상도가 달라서다([HG] `rust/hg-core/src/utils/files.rs:339-359`, `dirstate/status.rs:250-251`).
- 디렉터리 mtime이 이 경계와 같은 초에 있으면 캐시하지 않는다. 같은 초라도 나노초가 0이 아니고 경계보다 앞서면 믿는다. 하루 넘게 미래인 mtime은 시계 차이로 보고 믿는다([HG] `rust/hg-core/src/dirstate/entry.rs:108-151`). 캐시하지 않는 이유는 "read_dir 직후 같은 tick 안에 다시 바뀌는 경우"다(`dirstate/status.rs:906-930`). 주석은 "시계가 거꾸로 가면 같은 mtime이 다시 나올 수 있지만 드물다고 본다"며 남은 위험도 인정한다(`:931-946`).
- 나노초가 0인 값은 해상도가 낮은 출처로 보고, 비교할 때 초 단위로 낮추되 모호 표시가 있으면 다르다고 본다([HG] `rust/hg-core/src/dirstate/entry.rs:183-191`).
- ignore 패턴이 바뀌면 캐시한 디렉터리 mtime을 모두 버린다([HG] `rust/hg-core/src/dirstate/status.rs:497-511`).

### 2.3 gitstatusd: 요청마다 stat하는 메모리 캐시

- **들고 있는 것.** 저장소마다 libgit2 핸들, 파싱한 index와 그로부터 만든 디렉터리 트리, 디렉터리마다 마지막 `fstat` 결과와 index에 없는 이름 목록, HEAD oid를 키로 한 staged 개수, packed-refs로 만든 tag DB를 든다([GS] `src/index.cc:320-383`, `src/repo.cc:127-243`, `src/tag_db.cc:164-209`).
- **요청마다 다시 하는 것.**
  - 저장소 탐색(`git_repository_discover_ex`)을 매번 한다([GS] `src/repo_cache.cc:86-95`).
  - 설정은 `git_config_refresh`로 갱신한다([GS] `src/gitstatus.cc:56-59`).
  - HEAD는 매번 새로 읽는다([GS] `src/gitstatus.cc:62`).
  - index는 `git_index_read_ex(force=0)`로 다시 읽는다. libgit2가 파일이 바뀌었다고 판단하면 디렉터리 트리를 통째로 버린다. 그러면 디렉터리 캐시도 함께 사라진다([GS] `src/repo.cc:147-157`).
- **파일 판정.** `IsModified`는 ino, stage, size, mtime(나노초), mode를 비교하고 ctime은 비교하지 않는다. index의 ino가 0이면 ino를 비교하지 않는다([GS] `src/index.cc:61-104`). 여기서 걸러낸 것은 "dirty 후보"일 뿐이다. 후보만 libgit2 `git_diff_index_to_workdir`에 넘겨 내용으로 확정한다([GS] `src/repo.cc:265-327`). 그래서 잘못 걸러낸 후보는 느려질 뿐이고 결과가 틀리지는 않는다. 반대로 stat이 같아서 후보에서 빠진 변경은 놓친다.
- **racy 처리.** git의 런타임 검사(entry mtime ≥ index 파일 mtime이면 내용 확인, [G] `read-cache.c:491-509`, `:565-575`)를 gitstatusd는 하지 않는다. git이 index를 쓸 때 racy entry의 크기를 0으로 지우는 smudge([G] `read-cache.c:2587-2600`, `:2978-2979`)에 기대는 것으로 보인다(추정).
- **디렉터리 캐시와 그 정확성 조건.**
  - 저장소를 처음 열 때 백그라운드에서 `.git` 안에 임시 디렉터리를 만든다. 1초를 잔 뒤 하위 디렉터리와 파일을 만들어 부모 mtime이 바뀌는지 시험한다. 실패하면 디렉터리 캐시를 끈다([GS] `src/check_dir_mtime.cc:109-150`, `src/repo.cc:104-116`).
  - 디렉터리의 `fstat`(mtime 나노초, size, ino, mode)이 같으면 목록을 다시 읽지 않는다([GS] `src/stat.h:16-19`, `src/index.cc:231-243`).
  - 이때 이전 목록의 미추적 이름들을 다시 후보로 낸다(`:239`). ignore 판정은 매번 libgit2가 다시 하므로, **분류 결과가 아니라 원시 목록을 캐시**한 셈이다. 그래서 `.gitignore`가 바뀌어도 캐시를 버릴 필요가 없다.
  - rhg 같은 "경계 시각" 검사는 없다. read_dir과 같은 tick에 생긴 파일을 놓칠 여지가 소스상 남아 있다(추정).
- **packed-refs.** stat → read → fstat 순서로 읽고, 앞뒤 stat이 다르면 다시 읽는다. 읽는 도중 교체돼도 일관된 내용을 얻는다([GS] `src/tag_db.cc:178-203`).
- **수명.** 쓰지 않은 저장소는 `--repo-ttl-seconds`(기본 3600) 뒤에 닫는다([GS] `src/gitstatus.cc:208-209`, `src/repo_cache.cc:151-158`). 탐색이 실패하면 그 경로의 캐시를 지운다. 주석은 정규화·`.git` 파일·`GIT_DIR` 때문에 이것이 "quite correct가 아니다"라고 인정한다(`src/repo_cache.cc:92-94`).
- **속도를 위해 끈 검증.** index 체크섬 검증, 객체 해시 엄격 검증, index 경로 검증을 끈다([GS] `src/gitstatus.cc:191-194`).

### 2.4 Watchman: 이벤트 + 쿠키 동기화 + 재수집

- **들고 있는 것.** 감시 루트 전체의 트리, 각 파일의 stat, 바뀐 시점의 tick이다.
- **clock.** clock은 `(프로세스 시작 시각, pid, rootNumber, ticks)`다. 질의가 가져온 clock의 pid·시작 시각·rootNumber 중 하나라도 다르거나 ageout 이전이면 fresh instance로 답한다. 이때 클라이언트는 전체를 다시 봐야 한다([WM] `watchman/Clock.cpp:141-176`).
- **동기화.** 질의 전에 쿠키 파일을 만들고 그 이벤트가 도착할 때까지 기다린다. 그 시점까지의 이전 이벤트를 다 봤다고 가정한다([WM] `watchman/docs/sync.md:7-13`, `watchman/CookieSync.cpp:150-182`). 문서는 이 가정의 한계를 스스로 적는다.
  - Linux 커널 보장이 불분명하다.
  - Linux 5.3 inotify 회귀로 낡은 데이터를 본 적이 있다.
  - macOS는 "신뢰할 수 있는 동기화 방법이 없다"(`sync.md:15-29`, `:55`, `:79-87`).
  - 발산은 `watchmanctl audit`로 찾는다(`:93-97`).
- **overflow.**
  - Windows는 `ReadDirectoryChangesW` 버퍼(기본 16KiB)가 넘쳐 0바이트가 오거나 `ERROR_NOTIFY_ENUM_DIR`이 오면 루트 전체를 `DESYNCED|RECURSIVE`로 재수집한다([WM] `watchman/watcher/win32.cpp:132-136`, `:241-257`).
  - 재수집 중에는 걸려 있던 쿠키를 모두 취소한다. 쿠키가 실제 변경보다 먼저 보이는 경합을 피하려는 것이다([WM] `watchman/root/iothread.cpp:320-331`).
- **재수집의 변경 판정도 stat 비교다.** mode, size, nlink, dev, ino, uid, gid, mtime, ctime을 나노초까지 비교한다([WM] `watchman/root/iothread.cpp:799-840`). ino가 바뀌면 하위를 재귀로 다시 본다(`:1016-1021`). 이벤트 기반 시스템도 이벤트가 끊기면 결국 stat 비교로 돌아간다.

### 2.5 Sapling: clock과 상태를 함께 저장한다

- **저장 방식.** Watchman clock은 디스크의 treestate 메타데이터에 상태와 함께 저장한다. treestate를 갱신할 때만 clock을 바꾼다([SL] `eden/scm/lib/workingcopy/src/filesystem/watchmanfs/watchmanfs.rs:181`, `:346-348`).
- **clock을 버리는 조건.**
  - `fsmonitor.track-ignore-files` 설정이 바뀌거나, 무시 파일까지 필요한데 추적하지 않을 때 clock을 버린다. 그러면 Watchman이 fresh instance로 전체를 답한다(같은 파일 `:185-210`).
  - 바뀐 파일이 200개(`watchman-changed-file-threshold`)를 넘거나 fresh instance일 때만 clock을 앞당긴다(`:257-263`). 그 밖에는 이전 clock을 유지하고 `NEED_CHECK` 표시로 확인할 파일을 남긴다.
- **fresh instance 처리.** Watchman이 준 목록에 없는 추적 파일은 "그동안 지워진 것"으로 본다. 그래서 treestate 전체를 대조한다(`:588-620`).
- **파일 판정.**
  - size, 실행 비트, symlink가 다르면 바뀜으로 확정한다.
  - `NEED_CHECK`이거나 mtime이 다르면 "아마"로 분류해 내용을 비교한다. mtime이 같으면 깨끗하다고 본다([SL] `eden/scm/lib/workingcopy/src/filechangedetector.rs:173-226`).
- **racy 처리.** 쓰는 시점에 mtime이 `now` 이상인 항목의 mtime을 -1로 바꾸고 `NEED_CHECK`을 붙인다. git의 smudge와 같은 발상이다([SL] `eden/scm/lib/treestate/src/treestate.rs:528-560`).

### 2.6 EdenFS(Windows): 알림 내용을 믿지 않는다

- ProjFS 알림은 쓰기가 끝난 **뒤에** 비동기로 온다. 순서 보장도 없다(자식이 부모보다 먼저 오거나, 생성과 삭제가 뒤바뀐다). 알림을 그대로 적용하던 옛 구현은 `sl status`에서 파일을 빠뜨리거나 있는 파일을 지워졌다고 보고했다([SL] `eden/fs/docs/Windows.md:284-330`).
- 지금은 알림을 "이 경로 근처가 바뀌었다"로만 받는다. 실제 디스크 상태를 다시 확인해 내부 상태를 맞춘다(같은 문서 `:336-346`).
- 질의 전 동기화는 빈 알림을 큐에 넣고 처리되기를 기다리는 방식이다. 문서는 이것이 질의와 경합하는 쓰기까지는 보장하지 못한다고 적는다(`:262-282`).
- Windows에서는 꺼져 있던 동안의 쓰기와 비동기 알림 유실 때문에 시작할 때마다 FSCK가 필수다. FSCK는 "느리고 부정확했던" 역사가 있어 2022년에 다시 썼다([SL] `eden/fs/docs/WindowsFsck.md:5-30`).

### 2.7 Gitaly catfile: 감지를 포기하고 수명을 짧게 한다

- **들고 있는 것.** 장수 `git cat-file -Z --batch-command --buffer` 프로세스다([GL] `internal/git/catfile/object_reader.go:88-92`).
- **수명 규칙.**
  - TTL은 10초, 만료 검사는 1초마다다. 전체 100개, 저장소 키당 4개까지 든다([GL] `internal/git/catfile/cache.go:22-42`).
  - 키는 `(sessionID, storage, 상대 경로, objdir, altdir, MVCC manifest)`다(`:409-431`). 그런데 sessionID는 실제로 "현재 시각의 5분 버킷"이다(`:243-246`, `:260`). 사용자 격리를 말하는 주석(`:290-295`)은 이 구현과 맞지 않는다.
  - 환경과 feature flag는 키에 없다. 캐시된 프로세스가 바뀐 플래그를 한동안 유지할 수 있다고 주석이 인정한다(`:317-321`).
- **MVCC.** MVCC 저장소에서는 읽기 전용 RPC의 프로세스만 캐시한다. manifest가 같을 때만 재사용한다. 쓰기 RPC의 프로세스를 재사용하면 낡은 view로 읽고 쓰게 된다고 주석이 설명한다(`:262-288`).
- **재사용 조건과 정리.**
  - 요청이나 객체를 다 읽지 않은(dirty) 프로세스는 캐시로 돌려보내지 않고 죽인다(`:387-407`, `request_queue.go:64-76`).
  - 같은 키에서는 가장 최근에 반납된 것부터 꺼낸다. 그래야 순차 트래픽이 한 프로세스만 쓰고 나머지는 만료된다(`cache.go:488-503`).
  - 퇴출한 프로세스는 락 밖에서 먼저 cancel하고 close한다. 프로세스가 wedge돼도 캐시 전체가 멈추지 않는다(`:570-584`).
  - quarantine 객체 디렉터리가 옮겨진 뒤 퇴출된 프로세스가 남기는 "not a git repository" 오류는 로그에서 걸러낸다([GL] `internal/git/catfile/object_reader.go:233-247`).

### 2.8 비교 기준: git과 gix

- git의 racy 규칙(index 파일 시각 ≤ entry mtime이면 내용 확인)과 smudge는 [G] `read-cache.c:491-509`, `:565-575`, `:2587-2600`에 있다.
- fsmonitor 데몬은 이벤트 버퍼가 넘치면 강제로 다시 동기화한다([G] `compat/fsmonitor/fsm-listen-win32.c:555-570`). 토큰이 맞지 않으면 "trivial response"(전부 바뀐 것으로 보라)를 낸다([G] `builtin/fsmonitor--daemon.c:626`, `:694-856`).
- gix-status 0.38.0은 index timestamp로 racy entry를 판정하고 내용을 비교한다. 단 문서는 status가 index의 timestamp를 갱신해야 한다고 전제한다([GIX] `gix-status-0.38.0/src/index_as_worktree/function.rs:36-45`, `:333-371`). **우리 데몬처럼 index를 쓰지 않는 읽기 전용 처리에서는 racy 상태의 entry가 요청마다 계속 내용 비교 대상으로 남는다**(추정, 측정 필요).

### 2.9 정리: "모르면 전부 다시 확인"으로 돌아가는 조건

| 구현 | 전부 다시 확인하는 조건 |
|---|---|
| chg | 확장 로딩 실패, `mtimehash` 변경(서버 교체), `confighash` 불일치(다른 서버) |
| rhg/dirstate-v2 | 디렉터리 mtime이 경계 시각 이후거나 경계를 못 구함(`.hg`에 쓰기 불가), ignore 패턴 변경 |
| gitstatusd | index가 바뀜(디렉터리 트리 폐기), 시작 시 mtime 시험 실패(디렉터리 캐시 끔), 탐색 실패 |
| Watchman | overflow·`ERROR_NOTIFY_ENUM_DIR`(재수집), 프로세스 재시작·ageout(fresh instance) |
| Sapling | fresh instance, 설정 변경으로 clock 폐기, Watchman 오류("slow crawl"로 폴백, [SL] `watchmanfs.rs:455`) |
| EdenFS(Windows) | 매 시작 FSCK |
| Gitaly | 감지 자체를 안 한다. 10초 TTL과 5분 버킷으로 강제 교체 |

공통 원칙은 세 가지다.

1. **stat 비교의 근거를 "쓰는 쪽의 rename"이나 "시간 경계"에 둔다.** Mercurial은 쓰는 쪽에서 mtime을 앞당기고, rhg는 파일시스템 시계로 만든 경계를 쓰고, git·Sapling은 racy entry를 smudge한다.
2. **이벤트는 힌트로만 쓴다.** 끊기면 stat 재수집이나 전체 대조로 돌아간다(Watchman, EdenFS).
3. **값보다 원시 입력을 캐시한다.** gitstatus는 분류 결과가 아니라 디렉터리 목록을 캐시하고, chg는 설정 값이 아니라 "서버를 바꿀지"만 캐시한다.

## 3. 폴백

### 3.1 `rhg`: 미지원을 감지해 exec

- **판정 단계.**
  1. 인자 파싱 전에 `check_unsupported`를 돈다([HG] `rust/rhg/src/main.rs:159`, `:1111-1139`). 지원 목록 밖의 확장, `$HG_PENDING`, 서브저장소, 자동 업그레이드 대상 요구사항, `[encode]`·`[decode]` 설정을 걸러낸다(`:997-1055`, `:1077-1109`).
  2. 명령 단계에서 미구현 하위 명령, 그 명령의 `defaults`, `pre-`·`post-`·`fail-` hook, `.hgsub`를 걸러낸다(`:211-250`).
  3. 명령 안에서 걸러낸다. 예: `status.terse`, 진행 중인 merge가 있을 때의 `--verbose`, `--rev --rev`와 copies의 조합([HG] `rust/rhg/src/commands/status.rs:269-274`, `:325-330`, `:528-533`).
- **출력 전 판정인가.** 대부분 계산 전에 판정한다. 예외가 하나 있다. `status --rev A --rev B --copies`에서는 패턴 경고를 stderr에 먼저 쓴 뒤(`status.rs:515`) 미지원으로 폴백한다(`:528-533`). 그러면 폴백한 `hg`가 같은 경고를 다시 쓸 수 있다(추정, 실행하지 않음). stdout은 `BufWriter`로 모은다([HG] `rust/rhg/src/ui.rs:64-70`).
- **폴백 방식.**
  - `rhg.on-unsupported`가 `fallback`이면 `rhg.fallback-executable`을 원래 인자와 시작 cwd로 `exec`한다. 자식 프로세스가 아니라 exec인 이유는 시그널 처리 때문이라고 적혀 있다([HG] `rust/rhg/src/main.rs:597-670`).
  - 대상이 자기 자신이면 무한 재귀를 막으려고 중단한다(`:625-635`).
  - 기본값은 `abort`다(`:952-990`).
- **같은 결과의 보장.** 코드로 보장하지 않고 **시험 전체를 rhg로 다시 돌려서** 확인한다.
  - `run-tests.py --rhg`는 `rhg`를 `hg` 자리에 놓고 `RHG_ON_UNSUPPORTED=fallback`으로 Mercurial 시험 전부를 돌린다([HG] `tests/run-tests.py:677-680`, `:3637-3648`).
  - `--chg`도 같은 방식이다(`:667`).
  - README는 이름 해석, 무시되는 설정, 오류 메시지·인코딩·색 차이를 "rough edges"로 남긴다([HG] `rust/rhg/README.md:10-29`).

### 3.2 Sapling: 같은 프로세스 안에서 Python으로

- Rust 명령은 `fallback!()`으로 `FallbackToPython`을 낸다([SL] `eden/scm/lib/clidispatch/src/util.rs:29-31`, `errors.rs:27-36`). 디스패처는 cwd를 원래대로 돌리고 **같은 프로세스에서** 내장 Python 인터프리터를 원래 인자로 띄운다([SL] `eden/scm/lib/commands/src/run.rs:255-300`). Rust 명령표에 없는 명령도 같은 경로로 간다(`:262-268`). 새 프로세스는 생기지 않는다.
- Rust status의 폴백 조건은 모두 **출력 전**, 함수 첫머리에 있다([SL] `eden/scm/lib/commands/commands/cmdstatus/src/lib.rs:97-150`). 해당 조건:
  - `status.use-rust=false`
  - `--all`, `--change`, `--terse`, `--rev`가 `.` 이외의 값, `--clean`
  - git 형식에 `.gitmodules`가 있음
  - 진행 중인 작업
  - 지원하지 않는 패턴
- **부작용 중복 방지.** pre-hook을 이미 돌린 뒤 폴백하면 `already_ran_pre_hooks`를 넘겨 두 번 돌지 않게 한다([SL] `run.rs:293-299`). Python hook이 설정돼 있으면 처음부터 폴백한다(`clidispatch/src/hooks.rs:124`).
- **시험 장치.** `commands.force-rust`에 명령을 넣으면 폴백을 실패(`FailedFallbackToPython`, 종료 코드 197)로 바꾼다. Rust 경로가 실제로 처리하는지 확인하는 장치다([SL] `clidispatch/src/errors.rs:175-182`, `commands/src/run.rs:270-273`).
- **결과가 달랐던 흔적.** 경로 구분자에서 Rust status는 Python과 다르게 동작했다. 이 "BuggyRust" 동작을 `experimental.rust-status-slash`로 남겨 두었다([SL] `cmdstatus/src/print.rs:60-67`, `:94-121`, `cmdstatus/src/lib.rs:189-198`).

### 3.3 `chg`: 판정은 클라이언트 쪽, 실행도 클라이언트 쪽

- **연결 전 판정.** 클라이언트는 연결하기 전에 stdin·stdout·stderr 중 하나라도 없거나 `serve`와 `-d` 조합이면 진짜 `hg`를 exec한다. 주석은 "false positive는 있어도 false negative는 없다"고 적는다([HG] `contrib/chg/chg.c:436-486`, `:502-503`).
- **서버 쪽 판정.** 서버의 `validate`는 설정을 읽지 못하면 `exit N`을 지시한다. 클라이언트는 hg와 같은 종료 코드로 끝난다([HG] `mercurial/chgserver.py:544-556`).
- **자식 프로세스와 pager는 클라이언트가 띄운다.** 서버가 `S` 채널로 명령, cwd, 환경을 보내면 클라이언트가 자기 터미널과 환경에서 실행하고 종료 코드만 돌려준다([HG] `mercurial/chgserver.py:254-277`, `:320-371`, `contrib/chg/hgclient.c:253-283`). 출력이 stdout이 아니거나 리다이렉트 중이면 클라이언트가 그 상황을 모르므로 서버 쪽 실행으로 돌린다(`chgserver.py:255-266`). **chg도 "환경이 중요한 실행은 호출자 쪽에서"라는 원칙을 따른다.**

### 3.4 폴백이 없는 쪽

- **gitstatusd에는 폴백이 없다.** 오류가 나면 응답을 비우고 넘어간다([GS] `src/gitstatus.cc:197-215`). index가 `--dirty-max-index-size`보다 크면 계산을 포기하고 0을 낸다([GS] `src/repo.cc:214-226`, `src/gitstatus.cc:117-122`). 프롬프트라는 용도라서 근사치가 허용된다. git 출력과 바이트까지 같아야 하는 우리 기준과는 정반대다.
- **Gitaly**는 git CLI 자체를 쓰므로 결과 동등성 문제가 없다. 프로세스 상태 오류만 dirty 폐기로 처리한다.

### 3.5 우리 설계에 대한 시사점

- 폴백 판정은 출력 전에 끝나야 한다. 선례 중 Sapling이 가장 깔끔하다(함수 첫머리에 조건을 모음). rhg에는 stderr 경고 뒤 폴백하는 예외가 있다. 우리 설계의 "출력 전에 `{"fallback":true}`"는 맞는 방향이다. **경고나 진행 메시지도 버퍼에 모았다가 성공했을 때만 내보낸다**는 규칙을 더해야 한다.
- 동등성은 코드가 아니라 **전체 시험을 빠른 경로로 다시 돌려서** 지킨다(`--rhg`, `--chg`). 우리도 같은 git 호출열을 진짜 git과 데몬 경유로 돌려 바이트를 비교하는 모드를 상시로 둬야 한다. 폴백이 실제로 안 일어나는지 보는 "강제 모드"(Sapling `force-rust`)도 필요하다.

## 4. status를 빠르게 하는 기법

### 4.1 gitstatusd의 기법과 정확성 조건

| 기법 | 근거 | 정확성 조건 |
|---|---|---|
| index를 직접 읽어 디렉터리 트리 구성 | [GS] `src/index.cc:330-383` | index가 바뀌면 트리를 버린다([GS] `src/repo.cc:147-157`) |
| 병렬 스캔: 가중치(파일 수 + 하위 디렉터리 수)로 `16 × 스레드 수` 조각으로 나눠 스레드 풀에서 처리 | [GS] `src/index.cc:385-454` | 결과를 정렬하고 중복을 제거한다(`:450-452`). 읽기 전용이라 위험이 낮다 |
| `openat`/`fstatat`으로 경로 해석 줄이기. 열린 디렉터리 fd를 최대 5개 유지 | [GS] `src/index.cc:106-143`, `:160-219`, README `:395-416` | POSIX 전용 |
| 디렉터리 stat가 같으면 목록 생략(미추적 캐시) | [GS] `src/index.cc:231-243` | 시작 시 mtime 동작 시험([GS] `src/check_dir_mtime.cc:109-150`). 경계 시각 검사 없음 |
| stat로 후보만 고르고 libgit2로 확정 | [GS] `src/repo.cc:214-226`, `:265-327` | false positive는 성능 문제일 뿐이고, false negative는 stat 동등에 달려 있다 |
| 개수 상한(`--max-num-*`, 기본 1)에 닿으면 조기 종료, 큰 index는 포기 | [GS] `src/repo.cc:228-243`, `src/options.cc` | 출력 의미가 바뀐다. 우리 바이트 동등 기준과 안 맞는다 |
| HEAD와 index가 같으면 staged 결과 재사용 | [GS] `src/repo.cc:180-193` | index가 바뀌면 `head_`를 비워 무효화한다(`:150-152`) |

README의 프로파일 설명에 따르면 깨끗한 저장소의 반복 status는 "디렉터리 열기 → 디렉터리 `fstat` → 파일마다 `fstatat` → 닫기"뿐이다([GS] `README.md:417-432`). 즉 디렉터리 캐시가 없애는 것은 `readdir`이다. 파일마다 하는 stat은 남는다.

### 4.2 이벤트 계열(Watchman, fsmonitor)이 stat을 줄이는 방식

- 데몬이 OS 이벤트로 "바뀐 경로"를 모은다. 질의는 그 경로만 stat하고 나머지는 이전 결과를 믿는다. Sapling은 Watchman이 준 목록과 treestate의 `NEED_CHECK`만 검사한다([SL] `watchmanfs.rs:508-610`).
- **Windows의 제약.**
  - `ReadDirectoryChangesW` 버퍼 overflow → 전체 재수집([WM] `watcher/win32.cpp:241-257`).
  - 자식 항목 변경 때 부모 디렉터리 이벤트가 오지 않을 수 있어 직접 합성해야 한다(`:295-299`).
  - 이벤트를 30ms 모아서 처리한다. 재귀 삭제 중인 디렉터리를 들여다보면 그 삭제를 막을 수 있기 때문이다(`:206-212`). Windows에서는 열린 핸들이 삭제를 막는다.
  - 첫 `ReadDirectoryChangesW`가 성공하기 전에 초기화를 끝냈다고 알리면 쿠키를 놓친다(`:164-169`).
  - ProjFS 알림은 비동기이고 순서 보장이 없다([SL] `eden/fs/docs/Windows.md:290-296`).
  - Scalar는 디렉터리 mtime이 Windows에서 즉시 갱신되지 않는다는 이유로 untracked cache를 끈다([G] `scalar.c:167-180`).

### 4.3 우리 환경에서 가장 중요한 사실: Windows의 stat은 파일 열기다

- **std와 gix의 구현.** Rust std의 `fs::symlink_metadata`는 Windows에서 경로마다 `CreateFileW`(접근 권한 0, `FILE_FLAG_BACKUP_SEMANTICS|OPEN_REPARSE_POINT`)로 핸들을 연 뒤 속성을 읽는다([RS] `sys/fs/windows.rs:1484-1497`). gix-index는 Windows에서 이 함수를 쓴다([GIX] `gix-index-0.59.0/src/fs.rs:33-40`).
- **그 결과.** gix로 status를 하면 Windows에서 **추적 파일 수만큼 파일 열기**가 생긴다. 보안 프로그램이 열기마다 개입하는 환경에서는 이것이 비용의 본체가 된다(추정, 측정 필요).
- **대안 경로.** 디렉터리를 열거하면 항목마다 크기와 시각이 함께 온다.
  - Rust std 문서는 Windows에서 `DirEntry::metadata`가 "추가 시스템 호출이 없다"고 명시한다([RS] `fs.rs:2795-2799`).
  - Git for Windows의 `core.fscache`가 바로 이 방식이다. `NtQueryDirectoryFile`로 디렉터리 단위로 읽는다([GFW] `compat/win32/fscache.c:276-355`, `:601-645`). 설치 프로그램 기본값이 켜짐이다(R2b §표, R4 §2.4).
- **대안 경로의 대가.**
  - 디렉터리 항목의 메타데이터는 낡을 수 있다고 Rust std 주석이 적는다([RS] `sys/fs/windows.rs:1528-1529`). 쓰기 중인 파일에서 그럴 수 있다(추정).
  - 파일 ID(ino)가 없다.
  - Git for Windows도 같은 대가를 받아들였으므로 "기본 설정의 진짜 git과 같은 결과"라는 우리 기준은 유지된다(추정, 대조 시험 필요).

## 5. 환경과 설정의 전달: chg의 방식과 우리 폴백 판단의 평가

### 5.1 chg가 넘기는 것

| 항목 | 방법 | 근거 |
|---|---|---|
| 환경 변수 | 연결마다 `environ` 전체를 `setenv`로 보내 서버의 `os.environ`을 통째로 교체 | [HG] `contrib/chg/chg.c:536`, `mercurial/chgserver.py:614-627` |
| cwd | 연결 직후 `getcwd`를 `chdir`로 보냄 | [HG] `contrib/chg/hgclient.c:444-451`, `:549-550` |
| umask | `setumask2` | `hgclient.c:453-463` |
| stdin·stdout·stderr | Unix 소켓의 `sendmsg(SCM_RIGHTS)`로 fd 3개를 넘기고 서버가 `dup2` | `hgclient.c:401-442`, `chgserver.py:420-468` |
| 터미널·시그널 | 클라이언트가 SIGINT, SIGWINCH, SIGTSTP, SIGCONT를 서버 pid·pgid로 전달 | `contrib/chg/procutil.c:97-151` |
| 자식 실행·pager | `S` 채널로 클라이언트에 위임 | §3.3 |

### 5.2 그래도 남는 구멍

- **환경이 바뀌어도 효과가 없는 경우.** README와 `setenv` 주석이 "일부 환경 변수는 서버 생성 후 바꿀 수 없다", "모든 변수가 실행 중 프로세스에 효과를 내지는 않는다"고 적는다([HG] `contrib/chg/README:17-22`, `mercurial/chgserver.py:614-618`). 그래서 민감 변수는 `confighash`에 넣어 다른 서버로 보낸다.
- **환경 해시의 취약성.**
  - Python 3.7이 `LC_CTYPE`을 강제로 바꾸면 해시가 어긋나 서버 재시작이 반복됐다. 클라이언트가 원래 값을 따로 전달하는 우회를 넣었다([HG] `mercurial/chgserver.py:800-809`, `contrib/chg/chg.c:259-266`).
  - 환경을 바꾸는 래퍼가 있으면 리다이렉트가 반복된다. 10번에서 끊는다(`chg.c:539-551`).
  - 부하가 큰 시스템에서 `dup2`가 EBUSY를 낸 사례가 있다(issue6330, [HG] `mercurial/chgserver.py:495-506`).
- **Sapling은 chg를 버렸다.** Sapling 릴리스 트리에는 chg 관련 경로가 없다(`git ls-tree -r 3b4d56d | grep -i chg`가 무관한 파일 하나만 냄). 남은 `commandserver.py`는 파이프 기반 명령 서버다([SL] `eden/scm/sapling/commandserver.py:1-12`). 시작 비용은 네이티브 단일 바이너리와 프로세스 내부 폴백(§3.2)으로 줄였다. **제거 이유를 적은 문서는 찾지 못했다(미확인).**

### 5.3 평가: 우리 설계의 "데몬이 대신 실행하지 않고 호출자가 폴백"은 맞다

- **chg 방식을 Windows로 옮길 수 없다.** chg의 핵심은 fd 전달(`SCM_RIGHTS`)과 연결별 `fork()`다(§6). Windows에서 같은 일을 하려면 `DuplicateHandle`로 핸들을 복제하고 콘솔·시그널 의미를 새로 맞춰야 한다. 이 경로의 선례는 찾지 못했다(R1 §3(3)).
- **chg 스스로도 환경이 중요한 실행을 클라이언트에 맡긴다**(`S` 채널). 우리 폴백은 이 원칙을 "명령 전체" 단위로 적용한 것이다.
- **같은 계열의 후속 구현은 "환경 전달"이 아니라 "네이티브 빠른 경로 + 원래 구현으로 폴백"을 택했다**(rhg, Sapling). 우리 구조와 같다.

### 5.4 다만 지금 설계에는 보완이 필요하다

1. **"보내지 않는 조건"이 `GIT_*` 저장소 변수만으로는 좁다.** chg의 `confighash` 목록이 보여주듯 결과는 로캘(`LANG`, `LC_*`), 시간대(`TZ`), 설정 탐색 경로에도 좌우된다. git에서는 `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_PARAMETERS`(`-c`)가 여기에 든다. 예를 들어 `log --format=%ad`는 `TZ`에 따라 출력이 달라진다(git 동작에 대한 추정, 대조 시험 필요). 권고는 둘 중 하나다.
   - (a) 요청에 이 변수들의 값을 싣고, 데몬이 같은 값으로 처리할 수 없으면 폴백한다.
   - (b) 클라이언트가 이 변수들이 데몬을 띄울 때의 값과 다르면 보내지 않는다.

   (a)가 chg의 `confighash`에 해당한다. 이름이 `GIT_`로 시작하는 변수는 허용 목록(예: `GIT_OPTIONAL_LOCKS`)에 있는 것 말고는 모두 폴백 대상으로 넓히는 편이 안전하다.
2. **TTY 여부를 넘기거나 TTY면 폴백한다.** chg는 fd를 넘기므로 서버가 `isatty`를 그대로 안다(`chgserver.py:459-462`). 우리 데몬은 모른다. `color.ui=auto`, pager, 진행 표시가 TTY에 좌우되므로 `gitc`의 stdout이나 stderr가 터미널이면 폴백하거나 요청에 tty 플래그를 싣는다.
3. **"출력 전 판정"을 stderr까지 넓힌다**(§3.5).
4. **데몬은 무효화 신호를 받지 않는다.** 호출자가 폴백으로 진짜 git을 실행해도 데몬은 그 사실을 모른다. 모든 캐시는 매 요청 검증해야 한다. 이는 chg가 매 요청 `validate`하는 것과 같다.

## 6. 장수 git 프로세스 재사용(Gitaly)과 우리 데몬

- **효과.** cat-file 캐시가 기본이 된 시점은 CHANGELOG의 "Remove catfile cache feature flag"(1.55.0)다([GL] `CHANGELOG.md:6594`). 코드 주석은 16MiB까지는 버리고 새로 띄우는 것보다 drain하는 편이 빠르다고 적는다([GL] `cache.go:38-41`). 정량 수치는 소스와 CHANGELOG에서 찾지 못했다(미확인). R1의 단일 측정(Windows, 객체당 spawn 약 37ms 대 상주 약 0.76ms)이 유일한 수치다.
- **겪은 정확성 문제.** 모두 CHANGELOG 제목으로만 확인했고 영향 범위는 미확인이다.
  - 큐가 사용 중인 reader를 캐시로 돌려보냄(15.10.0, `CHANGELOG.md:2313`)
  - 큐 사용 중 dirty 판정 누락(16.4.0, `:1818`)
  - 다 읽은 객체의 dirty 판정 오류(15.1.0, `:2989`)
  - 읽기와 info 요청의 경합(14.5.0, `:3599`)
  - 퇴출이 멈출 수 있음(14.5.0, `:3611`)
  - 개행이 든 revision과 객체 이름 파싱(16.2.0, `:1986-1987`). 현재는 `-Z`로 NUL 구분을 쓴다
  - 락을 쥔 채 프로세스를 닫음(19.6.0, `:58`)

  dirty 프로세스가 재사용되면 다음 요청이 이전 요청의 잔여 바이트를 응답으로 읽을 수 있다(추정). 그래서 이 버그들은 단순 성능 문제가 아니라 잘못된 결과의 원인이 된다.

**우리 데몬에서 gix로 못 하는 읽기를 이것으로 메울 만한가.** 결론은 **M1에는 넣지 않는 것**이다. 근거는 다음과 같다.

1. **다루는 범위가 좁다.** `cat-file --batch-command`가 처리하는 것은 객체 내용과 정보다. 우리 측정 대상인 status, `log --format`, `diff --name-status`, `submodule status`의 본체(보행, 비교, 서식)는 처리하지 못한다. gix가 객체 읽기를 이미 하므로 메울 빈칸이 작다.
2. **환경 문제가 다시 생긴다.** 장수 프로세스는 데몬의 환경과 설정으로 뜬다. 설계가 피하려던 "데몬이 대신 git을 실행"을 다시 들이는 셈이다. Gitaly도 환경·플래그가 키에 없어 낡은 플래그를 유지한다고 인정한다(`cache.go:317-321`).
3. **Windows에서 정리 작업과 충돌할 수 있다.** 장수 프로세스는 pack 파일을 열어 둔다. Git for Windows는 사용 중인 파일을 지우지 못하면 "Unlink of file … failed. Should I try again?"을 묻는 재시도 루프를 탄다([GFW] `compat/mingw.c:838-857`). 사용자의 `git gc`가 우리 데몬 때문에 멈추거나 질문을 띄울 수 있다(추정. 열린 핸들과 매핑이 실제로 삭제를 막는지는 DESIGN의 검증 조건으로 남아 있다).
4. **넣는다면 지킬 규칙.** 측정에서 gix로 못 하는 객체 읽기가 많이 나올 때만 넣는다. 그때는 아래를 그대로 따른다.
   - 키: objdir, alternates, 환경 지문
   - TTL 약 10초, 키당 상한, newest-first
   - dirty면 폐기, 부분 읽기는 drain
   - 락 밖에서 cancel한 뒤 close
   - `-Z --batch-command --buffer`
   - 유휴 시 pack 핸들을 반납

## 7. Windows 지원 수준

| 구현 | 수준 | 이유(근거) |
|---|---|---|
| `chg` | 미지원 | README 첫 줄이 "running on Unix"([HG] `contrib/chg/README:4`). 연결별 `os.fork()`([HG] `mercurial/commandserver.py:719`), `SCM_RIGHTS` fd 전달(`chgserver.py:428-436`), Unix 소켓 bind와 rename(`:715-731`), 프로세스 그룹 시그널(`contrib/chg/procutil.c:97-151`)에 기댄다. Rust 판(`rust/chg/src/sendfds.c` 등)도 같은 구조다. 포기 이유를 명시한 문장은 찾지 못했다. 위 메커니즘이 Windows에 없다는 것이 소스상 이유다(추정) |
| `rhg` | 소스상 Unix 전용 | `std::os::unix`를 조건 없이 import하고 `CommandExt::exec`로 폴백한다([HG] `rust/rhg/src/main.rs:5-7`, `:666`). Windows 빌드 여부는 미확인 |
| Sapling | 지원 | 단일 Rust 바이너리에 Windows 전용 코드가 있다. 실행 파일 탐색에서 cwd 제외(`NoDefaultCurrentDirectoryInExePath`), 표준 핸들 상속 끄기([SL] `eden/scm/exec/hgmain/src/main.rs:88-95`, `:148-149`, `windows.rs:63-68`). 핸들 상속을 끄는 이유는 코드에 없다(미확인. R1의 jj 사례처럼 자식이 stdio를 물고 부모를 멈추게 하는 문제와 관련 있어 보임, 추정). 폴백이 같은 프로세스 안이라 Windows에서도 프로세스가 늘지 않는다 |
| EdenFS | 지원(ProjFS) | 비동기·무순서 알림, 매 시작 FSCK, 꺼진 동안의 쓰기 처리가 필요하다([SL] `eden/fs/docs/Windows.md`, `WindowsFsck.md`) |
| Watchman | 지원 | `ReadDirectoryChangesW`, 버퍼 16KiB(네트워크 경로는 64KiB로 재시도), overflow 시 재수집([WM] `watcher/win32.cpp:29`, `:132`, `:227-257`) |
| gitstatusd | 네이티브 미지원 | `openat`/`fstatat`/`dirent`, `mkdtemp`, `sleep`(POSIX). 지원 목록에 Cygwin·MSYS2만 있다([GS] `README.md:481`) |
| Gitaly | 해당 없음 | Linux 서버 |
| git fsmonitor | 지원 | `fsm-listen-win32.c`. overflow 시 강제 재동기화([G] `compat/fsmonitor/fsm-listen-win32.c:555-570`). 단 Scalar는 Windows에서 untracked cache를 끈다([G] `scalar.c:167-180`) |

## 8. 종합

### 8.1 우리 설계에 대한 권고: 캐시를 넣는 순서

전제는 세 가지다.

- 지금처럼 "캐시 없음, 요청마다 열기"로 기준 수치를 먼저 낸다.
- 아래 단계는 하나씩 켜고 끌 수 있게 하고, 단계마다 진짜 git 대조 시험을 통과해야 다음으로 간다.
- 우리 데몬은 git의 쓰기에 협조할 수 없다(Mercurial의 `avoidambig` 불가). 그래서 모든 판정은 "읽는 쪽 혼자서 안전한가"로 해야 한다.

**0단계: 캐시보다 먼저 둘 것.**
- **대조 모드.** rhg의 `--rhg`처럼 같은 호출열을 진짜 git과 데몬 경유로 모두 돌려 stdout, stderr, 종료 코드를 바이트 비교하는 모드를 상시로 둔다.
- **강제 모드.** Sapling의 `force-rust`처럼 폴백을 실패로 바꾸는 모드를 둔다.
- **audit 명령.** Watchman `audit`처럼 캐시를 끈 계산과 켠 계산을 같은 요청에서 비교하는 명령을 둔다.
- **환경 지문.** 요청에 §5.4의 환경 지문을 넣는다. 지문이 다르면 폴백한다.

**1단계: 객체 저장소 핸들(pack 색인, mmap) 재사용.** 위험이 가장 낮다. 객체는 내용으로 주소가 정해져서 캐시한 값이 틀릴 수 없다. DESIGN의 원칙과 같다.
- 키: `(commondir, objects 디렉터리, alternates 목록의 실제 내용)`. Gitaly의 objdir·altdir 키와 같은 발상이다.
- **"없음"은 캐시하지 않는다.** 객체는 언제든 새로 생긴다.
- 객체를 찾지 못하거나 pack이 사라져 읽기가 실패하면 출력 전에 핸들을 버리고 한 번 다시 연다. 그래도 실패하면 폴백한다.
- 유휴 N초(Gitaly는 10초)가 지나면 pack 핸들을 닫는다. Windows에서 외부 `git gc`가 막히지 않는지는 DESIGN의 기존 조건으로 시험한다.

**2단계: 같은 요청 안의 재사용과 stat 경로 교체.** 캐시가 아니므로 정확성 위험이 거의 없다.
- 한 요청 안에서는 index, 설정, ref를 한 번만 읽는다.
- Windows에서는 파일별 `symlink_metadata`(파일 열기) 대신 디렉터리 단위 열거로 stat을 얻는다(§4.3). `core.fscache`를 켠 진짜 git과 같은 조건이 된다.
- 이 단계는 열기 수를 "추적 파일 수"에서 "디렉터리 수"로 줄일 수 있어서, 우리 환경에서는 어떤 캐시보다 효과가 클 수 있다(추정, `N_open` 측정 필요).

**3단계: 파싱한 index 재사용.**
- git은 index를 항상 `index.lock`에 쓰고 rename으로 교체한다. 그래서 쓸 때마다 파일 식별자(ino 또는 Windows 파일 ID)가 바뀐다.
- 판정: `(파일 ID, 크기, mtime, ctime)`이 같고, 확인한 시각이 rhg식 경계(§2.2)를 지난 경우에만 재사용한다. Mercurial `cachestat`과 같은 판정이다.
- 식별자를 얻을 수 없는 파일시스템(ID 0)이면 캐시하지 않는다. Mercurial의 `cacheable()`과 같은 규칙이다.
- 우려: split index(`sharedindex.*`), `GIT_INDEX_FILE`(이미 폴백 대상), sparse index는 키에 넣거나 폴백한다.
- 효과는 index 파싱 시간만큼이다. 열기 1회(stat)는 남는다. 큰 index에서만 의미가 있으므로 수치를 보고 넣는다.

**4단계: "내용 확인 결과" 기억.** gix가 racy로 보고 내용을 비교한 entry의 결과를 기억한다.
- 키: `(경로, index entry의 stat과 oid, 작업 트리 파일의 stat)`.
- 재사용 조건: 다음 요청에서 작업 트리 stat이 같고, 그 mtime이 기록 당시 파일시스템 시각 경계보다 앞서야 한다. 경계는 rhg의 `filesystem_now`처럼 `.git` 안의 임시 파일 시각으로 정한다.
- 우리 데몬은 index를 쓰지 않으므로 racy entry가 영원히 racy로 남는다(§2.8). 이 기억이 없으면 그런 파일은 요청마다 다시 해싱된다.

**5단계: 설정과 ref는 캐시하지 않는다.** chg도 요청마다 설정을 다시 읽고(§2.1), gitstatusd도 설정 refresh와 HEAD 읽기를 매번 한다(§2.3).
- Windows에서 stat으로 검증하는 데도 열기 1회가 든다(§4.3). 작은 파일은 stat으로 확인하는 것과 다시 읽는 것의 비용이 비슷하다. 그래서 캐시의 이득이 작고, `includeIf "onbranch:"` 같은 의존성을 놓칠 위험만 생긴다.
- 예외로 packed-refs가 크면 gitstatusd의 "stat → read → fstat 재확인"([GS] `src/tag_db.cc:178-203`)을 쓴다.

**6단계(마지막, Windows는 보류): 미추적 디렉터리 캐시와 파일 감시.**
- 디렉터리 mtime 캐시는 Windows에서 Microsoft 자신이 신뢰할 수 없다고 결론 냈다([G] `scalar.c:167-180`). 넣는다면 저장소마다 gitstatusd식 동작 시험과 rhg식 경계 규칙을 모두 통과한 경우로 한정하고, ignore 분류가 아니라 원시 목록을 캐시한다.
- 파일 감시를 데몬 안에 두면 이 모두를 지켜야 한다.
  - overflow → 전체 재수집
  - 데몬 재시작 → fresh instance
  - 질의마다 쿠키 동기화
  - 알림은 "이 근처가 바뀜"으로만 처리
- 이것은 별도 이슈로 다룰 크기다.

### 8.2 파일 열기·stat 비용이 큰 환경에서 status 기법의 우선순위

| 순위 | 기법 | 효과(우리 비용 모델 `N_open`) | 정확성 위험 | 근거 |
|---|---|---|---|---|
| 1 | 프로세스 생성 제거(데몬) | `N_proc` 1 → 0 | 낮음 | DESIGN |
| 2 | 디렉터리 열거로 stat 얻기(Windows) | 추적 파일 수 → 디렉터리 수 | 낮음~중간(디렉터리 항목 메타데이터가 낡을 수 있음. git의 `core.fscache` 기본값과 같은 조건) | §4.3 |
| 3 | 병렬 stat·열거 | 열기 수는 같고 지연이 겹친다 | 낮음 | [GS] `index.cc:385-454`. 보안 프로그램이 병렬 열기를 직렬화하는지는 미확인 |
| 4 | 같은 요청 안의 중복 읽기 제거, 파싱한 index·객체 핸들 재사용 | index·pack 열기와 파싱 | 낮음(§8.1의 1·3단계 규칙) | §2.1, §2.7 |
| 5 | racy entry 내용 확인 결과 기억 | racy 파일 읽기 | 중간(경계 규칙 필수) | §2.2, §2.8 |
| 6 | 미추적 디렉터리 캐시 | 디렉터리 열거 생략 | 높음(Windows mtime 신뢰 불가) | §2.3, [G] `scalar.c:167-180` |
| 7 | 파일 감시(fsmonitor식) | 변경 경로만 stat | 중간~높음(overflow, 동기화, 재시작) | §2.4~2.6 |
| 제외 | 개수 상한·조기 종료(gitstatus) | 큼 | 출력 의미가 바뀌어 바이트 동등 기준과 맞지 않음 | §4.1 |

### 8.3 선례가 겪은 정확성 사고

| 사고 | 원인 | 근거 |
|---|---|---|
| Windows에서 untracked cache가 새 파일을 놓침(Scalar가 Windows에서 끔) | 새 파일을 만들어도 디렉터리 `lastModified`가 즉시 바뀌지 않음 | [G] `scalar.c:167-180` |
| git 2.98: 낡은 untracked cache 항목이 남음 | fsmonitor trivial response를 받은 index writer가 untracked cache를 파일시스템과 대조하지 않고 새 토큰을 저장 | [G] `Documentation/RelNotes/2.98.0.adoc:669-672` |
| Watchman이 낡은 데이터를 봄(Linux) | 커널 5.3 inotify 회귀. unlink 뒤 캐시 비우기 전에 이벤트가 옴 | [WM] `watchman/docs/sync.md:27-29` |
| Watchman 질의가 너무 일찍 풀림(macOS) | FSEvents는 쿠키 이벤트 뒤에 이전 변경 이벤트를 늦게 줄 수 있음. 실제 관측 사례 | [WM] `watchman/docs/sync.md:77-87` |
| EdenFS(Windows)의 `sl status`가 파일을 빠뜨리거나 있는 파일을 지워졌다고 표시 | ProjFS 알림의 순서를 믿고 그대로 적용 | [SL] `eden/fs/docs/Windows.md:302-330` |
| EdenFS FSCK가 "느리고 부정확" | 비동기 알림과 버퍼링한 overlay 쓰기로 상태 일부만 저장된 채 종료 | [SL] `eden/fs/docs/WindowsFsck.md:21-30` |
| Gitaly: dirty한 cat-file 프로세스 재사용 관련 버그 여러 건 | 큐 사용 중이거나 덜 읽은 상태를 dirty로 판정하지 못함. 경합 | [GL] `CHANGELOG.md:1818`, `:2313`, `:2988-2989`, `:3599` |
| Gitaly: 개행이 든 revision·객체 이름 처리 오류 | 줄 단위 프로토콜에 경로·이름이 그대로 실림 | [GL] `CHANGELOG.md:1986-1987`, 현재 `-Z` 사용 |
| gitstatus: 구분 바이트가 든 디렉터리 이름이 요청을 깨뜨림 | 0x1F/0x1E 구분 프로토콜에 경로를 그대로 실음 | [GS] 커밋 `039ac1b` 메시지 |
| Sapling Rust status의 경로 구분자 불일치 | Rust 구현이 Python과 다른 구분자 동작. 호환용 설정으로 남김 | [SL] `cmdstatus/src/print.rs:60-67`, `cmdstatus/src/lib.rs:189-198` |
| chg 서버 재시작 반복 | Python 3.7의 `LC_CTYPE` 강제 변경이 환경 해시를 바꿈 | [HG] `mercurial/chgserver.py:800-809` |
| Mercurial의 같은 초 재기록 | 크기와 mtime(초)이 같은 두 번째 쓰기. 쓰는 쪽에서 mtime을 앞당겨 막음 | [HG] `mercurial/util.py:2599-2652` |

공통 원인은 세 갈래다.

1. **시각의 해상도나 갱신 시점을 믿음**: Scalar, Mercurial, gitstatus의 경계 검사 부재.
2. **이벤트의 순서나 완전성을 믿음**: Watchman, EdenFS, git 2.98.
3. **경로를 구분자 기반 프로토콜에 실음, 또는 상태가 남은 장수 프로세스를 재사용함**: Gitaly, gitstatus.

우리 프로토콜은 이미 길이 접두 프레임이다(DESIGN). 1·2번을 피하는 것이 위 §8.1 순서의 목적이다.

## 9. 미확인 항목

- Gitaly cat-file 캐시의 정량 효과(소스·CHANGELOG에 수치 없음).
- Sapling이 chg를 제거한 시점과 이유(트리에 없다는 사실만 확인).
- `rhg`의 Windows 빌드 가능 여부(소스상 Unix 전용 import만 확인).
- Sapling `hgmain`이 Windows에서 표준 핸들 상속을 끄는 이유.
- gitstatusd에 디렉터리 캐시의 racy 경계 검사가 없어서 실제로 놓친 사례(소스상 가능성만 추정).
- rhg의 "stderr 경고 뒤 폴백"이 실제로 경고를 두 번 내는지(실행하지 않음).
- Windows에서 Rust `fs::symlink_metadata`(`CreateFileW`)와 디렉터리 열거가 보안 프로그램에 각각 어떤 비용을 내는지, 병렬 열기가 직렬화되는지(사내 측정 필요).
- 디렉터리 열거 메타데이터가 쓰기 중인 파일에서 얼마나 낡는지, 그것이 진짜 git(`core.fscache=true`)과 출력 차이를 내는지.
- 장수 프로세스나 gix가 연 pack 핸들·매핑이 Windows에서 외부 `git gc`의 삭제를 실제로 막는지(DESIGN의 기존 검증 조건).
- `TZ`, `LANG` 등이 우리 대상 명령(`log --format`, porcelain status)의 바이트 출력을 바꾸는 범위(대조 시험 필요).
