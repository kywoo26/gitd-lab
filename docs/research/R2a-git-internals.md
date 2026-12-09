# R2a: git/git 소스 분석 — 프로세스 생성 지점과 데몬화 가능성

작성일 2026-12-10. 대상 환경은 사내 Windows PC다. 보안 프로그램 때문에 프로세스 하나 띄우는 데 약 1초가 들고 파일 열기에도 비용이 붙는다. 이 문서의 질문은 하나다. **git의 어느 부분을 데몬으로 옮기면 프로세스 생성 수가 가장 많이 줄어드는가.**

## 0. 기준과 방법

| 항목 | 내용 |
|---|---|
| 소스 | `https://github.com/git/git` clone (`.scratch/r2a/git`). master = `dbf0ae4b03` = 태그 `v2.98.0-rc1` (2026-12-07). 최신 정식 릴리스는 `v2.56.1`이다. 2.56 다음 버전 번호가 2.98로 뛰었는데, 릴리스 노트는 이를 "Git 3.0 직전의 antepenultimate release"라고 설명한다 (`Documentation/RelNotes/2.98.0.adoc:4-5`). |
| 줄번호 표기 | 특별한 표기가 없으면 master `dbf0ae4b03` 기준이다. `v2.56.1:파일:줄`은 릴리스 태그 기준이다. `git.c`의 디스패치 부분은 두 버전에서 줄번호까지 같다 (`git diff v2.56.1 master -- git.c`에 변경 없음). |
| 실측 | 이 머신의 `git version 2.56.0`. Linux(WSL2), ext4, `/bin/sh` = dash. 전역 설정은 임시 HOME과 `GIT_CONFIG_NOSYSTEM=1`로 격리했다. |
| 세는 방법 | `GIT_TRACE2_EVENT`를 기록한 뒤 `.scratch/r2a/bench/t2sum.py`로 집계한다. **git 프로세스 수**는 `version` 이벤트를 낸 sid의 수다. **child_start**는 어떤 git 프로세스든 자식을 띄울 때 남기는 이벤트이므로, hook·sh·pager·ssh처럼 git이 아닌 자식도 여기에 잡힌다. 측정한 모든 명령에서 `exec` 이벤트는 0건이었다. |
| 재현 | `.scratch/r2a/bench/run.sh`가 저장소 구성(bare 원격, 서브모듈 2개, hook, fake ssh, fake gpg)부터 측정까지 한 번에 한다. 결과는 `.scratch/r2a/bench/work/result.tsv`, 원본 trace는 `work/t/*.json`에 있다. 서브모듈 셸 스크립트 안의 비-git 실행은 PATH 앞에 로깅 래퍼를 두어 셌다. |
| 측정 한계 | strace를 쓸 수 없었다(설치 불가). 그래서 셸 스크립트 안의 **서브셸 fork**와 비-git 자식이 다시 띄우는 손자 프로세스는 세지 못했다. Windows(MSYS2 sh)의 fork 비용도 직접 재지 못했다. |

---

## 1. 명령별 자식 프로세스 지도

### 1.1 `git.c` 디스패치: builtin, dashed external, alias

`cmd_main()`(`git.c:922-1016`)은 `setup_path()`(`git.c:984`, `exec-cmd.c:333-345`)로 **`GIT_EXEC_PATH`를 PATH 맨 앞에 붙인 뒤** `run_argv()`를 반복한다. `run_argv()`(`git.c:842-920`)는 다음 순서로 명령을 찾는다.

1. **builtin**이면 같은 프로세스에서 `run_builtin()`을 부르고 `exit()`한다 (`git.c:754-791`, `470-531`). builtin 표는 `git.c:533` 이하의 `commands[]`다.
2. builtin이 아니면 **dashed external**을 시도한다. `git-<cmd>`를 `run_command`로 띄우는데 trace2 class는 `dashed`다 (`git.c:793-834`). 찾지 못해 ENOENT가 나면 돌아와서 다음 단계로 간다.
3. 그다음에 **alias**를 펼친다 (`git.c:372-468`).
   - `!`로 시작하는 shell alias는 `sh -c`로 자식을 띄우고 그 종료 코드로 exit한다 (`git.c:388-409`, class `shell_alias`).
   - 일반 alias는 argv를 바꾼 뒤 루프를 다시 돈다. 이때 `done_alias`가 켜져 있으면 builtin이라도 **in-process로 실행하지 않는다.** 대신 `git <args>`를 자식 프로세스로 띄운다 (`git.c:859-902`, class `git_alias`). 소스 주석에는 "NEEDSWORK: if we can figure out cases where it is safe to do, we can avoid spawning a new process"라고 적혀 있다 (`git.c:859-867`).

그 결과 **alias 하나를 쓸 때마다 dashed 탐색 실패 1회와 자식 git 1개가 더해진다** (1.3 표의 alias 행에서 실측). Windows에서는 dashed 탐색이 `path_lookup()`/`lookup_prog()`(`compat/mingw.c:1714-1760`)로 이루어지는데, PATH의 디렉터리마다 `<cmd>.exe`와 `<cmd>`에 `_waccess()`를 호출한다. 보안 프로그램이 이 호출에도 개입하는지는 미확인이다.

`git-<cmd>` 형태로 직접 실행하는 경우(`git.c:949-955`)는 builtin만 처리하고 dashed나 alias 단계로 가지 않는다.

### 1.2 아직 스크립트로 남은 명령 (master, `Makefile:727-749`. v2.56.1도 `Makefile:731-` 이하로 같은 목록)

| 종류 | 명령 | 개발 흐름 영향 |
|---|---|---|
| sh | `git-submodule.sh` | **큼.** `git submodule <모든 하위명령>`이 sh 스크립트를 거친다. 스크립트는 `git-sh-setup`을 source하고 `git rev-parse` 등을 부른 뒤 `git submodule--helper <sub>`로 넘긴다 (`git-submodule.sh:22-24`, `152-638`). |
| sh | `git-mergetool.sh`, `git-difftool--helper.sh`, `git-merge-octopus.sh`, `git-merge-resolve.sh`, `git-merge-one-file.sh`, `git-filter-branch.sh`, `git-quiltimport.sh`, `git-request-pull.sh`, `git-web--browse.sh` | 중간. mergetool·difftool은 대화형이고, octopus 병합은 드물다. |
| sh 라이브러리 | `git-sh-setup`, `git-sh-i18n`, `git-mergetool--lib` | 위 스크립트들이 source한다. |
| perl | `git-send-email`, `git-svn`, `git-cvs*`, `git-archimport` | 일상 흐름과 무관하다. |
| python | `git-p4` | 무관하다. |
| 독립 C 프로그램 | `daemon`, `http-backend`, `imap-send`, `shell`, `sh-i18n--envsubst` (`Makefile:793-797`). 원격 헬퍼 `git-remote-http(s)` (`Makefile:1820-1821`) | fetch·push가 https면 `git-remote-https` 프로세스가 반드시 하나 뜬다. |

### 1.3 명령별 프로세스 지도 (실측: git 2.56.0)

- "git 프로세스 수"는 최상위 프로세스를 포함한다.
- "비-git 자식"은 child_start 중 hook·sh·pager·editor·ssh·gpg·credential helper처럼 git이 아닌 것이다.
- 근거 줄번호는 master 기준이다.

| 명령 (조건) | git 프로세스 수 | 비-git 자식 | 띄운 자식 | 생성 지점 근거 |
|---|---:|---:|---|---|
| `status` / `status --porcelain` / `-uall` | 1 | 0 | — | builtin. `status`는 기본적으로 pager를 쓰지 않는다(tty에서도 0, 실측). |
| `status` (서브모듈 2개) | 3 | 0 | 서브모듈마다 `git status --porcelain=2` | `submodule.c:1881-1906` `is_submodule_modified()` |
| `status --ignore-submodules=all` (서브모듈 2개) | 1 | 0 | — | 같은 함수 경로를 건너뛴다 |
| `diff` (서브모듈 2개) | 3 | 0 | 서브모듈마다 `git status --porcelain=2` | 위와 같음 |
| `log`, `log -p`, `diff`, `show`, `branch`, `rev-parse` (stdout이 파이프일 때) | 1 | 0 | — | builtin |
| `log`/`diff` (tty) | 1 | **1** | pager(`less` 등, `sh -c` 경유) | `pager.c:150-152`. `GIT_PAGER=cat`이면 띄우지 않는다 (`pager.c:113`). |
| alias `st = status` | **2** | 0 | 실패한 dashed `git-st` + `git status` | `git.c:793-834`, `git.c:859-902` |
| alias `sst = !git status` | **2** | 1 (sh) | dashed 실패 + `sh -c 'git status'` | `git.c:388-409` |
| `add` | 1 | 0 | — | builtin |
| `commit -m` | **2** | 0 | `git maintenance run --auto --quiet --detach` | `builtin/commit.c:1964` → `run-command.c:1956-1993`. 설정과 무관하게 **매 commit마다** 뜬다. |
| `commit` (`-c maintenance.auto=false`) | 1 | 0 | — | `run-command.c:1961-1967` |
| `commit` (editor) | 2 | 1 | editor(`sh -c`) | `builtin/commit.c:1124`, `editor.c:93-94` |
| `commit` (hook 4종) | 2 | 4 | pre-commit, prepare-commit-msg, commit-msg, post-commit | `builtin/commit.c:780,1116,1133,1965`, `hook.c:788-837` |
| `commit -S` | 2 | 1 | `gpg --status-fd=2 -bsau ...` | `gpg-interface.c:1008-1030` |
| `switch -c` / `checkout` | 1 | 0 | — | builtin |
| `checkout` (post-checkout hook) | 1 | 1 | hook | `hook.c:788-837` |
| `stash push` | **3** | 0 | `git update-index -z --add --remove --stdin`, `git reset --hard` | `builtin/stash.c:1423` (`stash_working_tree`), `:1781` (`do_push_stash`). 서브셸 프로세스를 쓰던 셸 시절 구현이 남은 것이다. |
| `stash list` | 2 | 0 | `git log -g` | `builtin/stash.c:917-920` |
| `stash pop` | 1 | 0 | — | |
| `merge --no-edit` (non-ff) | **3** | 0 | `git stash create`, maintenance | `builtin/merge.c:341-356`, `:1782` (`save_state`), `:509` |
| `rebase` (merge backend, 2.56) | 2 | 0 | `git notes copy --for-rewrite=rebase` | `sequencer.c:5355-5368`. master에서는 maintenance가 더해진다 (`builtin/rebase.c:768-773`, 커밋 `2d1fa0323f`, v2.56.1에는 없음). |
| `rebase -i` | 2 | 1 | sequence editor | `editor.c:93-94` |
| `rebase --exec X` | 2 | exec 줄마다 1 | `sh -c X` | sequencer |
| `cherry-pick` (2.56) | 1 | 0 | — | master에서는 maintenance가 더해진다 (`builtin/revert.c:282`) |
| `fetch` (file://, 새 객체 있음) | **6** | 0 (+전송 1) | upload-pack(원격 쪽), upload-pack이 띄운 pack-objects, `unpack-objects` 또는 `index-pack`, `rev-list` 연결성 검사, maintenance | 아래 "fetch 근거" 참조 |
| `fetch` (이미 최신) | **4** | 0 | upload-pack, `rev-list` (quickfetch), maintenance | `builtin/fetch.c:1399-1435` `check_exist_and_connected()` |
| `fetch` (ssh, 이름이 ssh가 아닌 명령) | 4 | **2** | `ssh -G` 변형 탐지 + ssh 본체 + 위 목록 | `connect.c:1428-1436`. 명령의 basename이 `ssh`/`plink`/`tortoiseplink`(.exe)면 탐지를 건너뛴다 (`connect.c:1258-1266`). |
| `pull --no-rebase` | **10** | 0 | `fetch`(앞의 6개 묶음), `merge`, `stash create`, maintenance×2 | `builtin/pull.c:388-458` `run_fetch`, `:525-570` `run_merge` |
| `pull --rebase` | **10** | 0 | `merge-base --fork-point`, fetch 묶음, `rebase`, `notes copy` | `builtin/pull.c:646-667`, `:750-787` |
| `push` (file://) | **7** | 0 | receive-pack, pack-objects, `unpack-objects`/`index-pack`, `rev-list`, `for-each-ref`(rev-list가 띄움), 원격 쪽 maintenance | 아래 "push 근거" 참조 |
| `push` (ssh) | 7 | 2 | 위 목록 + `ssh -G` + ssh | 위와 같음 |
| `ls-remote origin` | 2 | 0 | upload-pack | `connect.c:1538` |
| `clone` (로컬 경로) | 2 | 0 | upload-pack(ref 광고용) | 객체는 hardlink로 복사한다 (`builtin/clone.c:399-408`) |
| `clone file://` | 5 | 0 | upload-pack, pack-objects, index-pack, rev-list | |
| `clone --recurse-submodules` (서브모듈 2개) | **27** | sh 1 + 비-git 실행 5 | `git submodule update` (sh 스크립트), `submodule--helper`×5, 서브모듈마다 clone/upload-pack/checkout, `rev-parse`×5, rev-list×5 | `builtin/clone.c:751` |
| `credential fill` (helper 2개) | 1 | 2 | helper마다 `sh -c` | `credential.c:444-452`, `:520`. 성공하면 `store`가 helper마다 한 번 더 (`:561`), 실패하면 `erase` (`:574`). |
| `submodule status` (서브모듈 2개) | **16** | sh 1 + 비-git 5 | sh 스크립트 → `rev-parse`×5, `--exec-path` 질의 1, `submodule--helper` 1, **서브모듈마다 `describe` 4회** | `builtin/submodule--helper.c:179-206` `compute_rev_name()` (bare, `--tags`, `--contains`, `--all --always`를 차례로 시도) |
| `submodule foreach true` | 8 | sh 1 + 서브모듈마다 sh 1 + 비-git 5 | | |
| `submodule update` (변경 없음) | 8 | sh 1 + 비-git 5 | 셸 스크립트에 드는 고정 비용만 7개 | `git-submodule.sh:394` |
| `submodule update --init --recursive` | 10 | sh 1 + 비-git 5 | | `builtin/submodule--helper.c:2938-2955` (병렬 실행) |
| `fetch --recurse-submodules=yes` (서브모듈 2개) | **12** | 0 (+전송 3) | 서브모듈마다 `fetch`, upload-pack, rev-list, maintenance (4개씩) | `submodule.c:1827-1865` `fetch_submodules()`. **`-j4`를 줘도 프로세스 수는 같다**(벽시계 시간만 줄어든다). |
| `gc --auto` (발동 시) | 7 | 0 | pack-refs, reflog expire, worktree prune, rerere gc, repack, pack-objects | `builtin/gc.c:277,334,344,393` |
| `gc` | 9 | 0 | 위 목록 + pack-objects×2, prune | |
| `status` (`core.fsmonitor=<hook>`) | 1 | **1** | status마다 hook을 `sh -c`로 | `fsmonitor.c:168-178` |
| `status` (`core.fsmonitor=true`, 첫 호출) | 3 | 0 | `fsmonitor--daemon start` → `run --detach` | `fsmonitor-ipc.c:58-70`, `:105-112`, `builtin/fsmonitor--daemon.c:1535-1540` |
| `status` (`core.fsmonitor=true`, 이후) | 1 | 0 | — (IPC만 사용) | |

**fetch 근거**

- 전송: `connect.c:1534-1538`. class는 `transport/ssh` 또는 `transport/file`이다.
- 받은 pack 처리: `fetch-pack.c:960-1043` `get_pack()`. 객체 수가 `fetch.unpackLimit`(기본 100, `fetch-pack.c:43`)보다 적으면 `unpack-objects`, 많으면 `index-pack`.
- 연결성 검사: `connected.c:121-161` (`rev-list --objects --stdin --not --all`), 호출은 `builtin/fetch.c:1262` `store_updated_refs()`.
- maintenance: `builtin/fetch.c:3006`.
- 원격 쪽 pack-objects: master에서는 `odb/source-files.c:1153`.

**push 근거**

- pack-objects: `send-pack.c:99` (`odb_generate_pack`).
- 받는 쪽: `object-file.c:1434` (unpack-objects), `:1455` (index-pack). 연결성 검사는 `builtin/receive-pack.c:2062-2095`.
- quarantine 디렉터리가 원래 저장소를 alternate로 갖기 때문에, `--alternate-refs`가 `for-each-ref`를 하나 더 띄운다 (`odb.c:159-174`).
- maintenance: `builtin/receive-pack.c:2665-2668`.
- hook: `pre-receive`/`update`/`post-receive`/`post-update` (`builtin/receive-pack.c:917-988`, `:1698-1720`).

### 1.4 관찰

1. **로컬 읽기 명령(status/log/diff/show/branch)은 이미 프로세스 1개다.** 여기에 프로세스가 더해지는 원인은 네 가지뿐이다.
   - pager (tty에서 log·diff·show).
   - alias.
   - 서브모듈 (서브모듈마다 `git status` 1개).
   - fsmonitor hook 방식.

   데몬이 줄일 수 있는 것은 "git.exe를 띄우는 1회" 자체다.
2. **쓰기 명령에는 "보이지 않는" 자식이 붙는다.**
   - `maintenance run --auto`: commit, merge, fetch, am, receive-pack이 매번 띄운다. master에서는 rebase, cherry-pick, revert도 띄운다.
   - stash의 내부 git 호출, merge의 `stash create`, rebase의 `notes copy`.

   `maintenance.auto=false` 한 줄로 commit·merge·fetch마다 1개씩 줄어든다. 그 대신 maintenance를 다른 방법으로 돌려야 한다(2b.4 참조).
3. **네트워크 명령은 구조적으로 3~7개가 든다.** 전송 프로세스, pack-objects/index-pack/unpack-objects, rev-list 연결성 검사, maintenance다. 원격이 로컬(file://)이어도 마찬가지다. https면 `git-remote-https`가 하나 더 뜬다. credential helper는 helper마다, 동작(get/store/erase)마다 하나씩 뜬다.
4. **pull은 fetch + merge/rebase를 자식 git으로 띄우는 오케스트레이터다.** 최소 10개다.
5. **서브모듈이 가장 비싸다.**
   - `git submodule <x>`는 sh 스크립트를 거치므로 고정 비용이 git 7개 + sh 1개 + 비-git 5개다. 서브셸 fork는 측정하지 못했다.
   - 여기에 서브모듈 수에 비례하는 비용이 붙는다: status에서 describe 4개, fetch에서 4개, 슈퍼프로젝트 status·diff에서 1개.
   - 병렬 옵션(`-j`, `submodule.fetchJobs`)은 프로세스 수를 줄이지 않는다.
6. 1초 = 1프로세스로 단순 환산하면 다음과 같다.

   | 명령 | 환산 시간 |
   |---|---|
   | `commit` | 2초 |
   | `pull` | 10초 |
   | `push` | 4~7초 (원격이 회사 서버면 receive-pack 쪽은 서버 비용) |
   | 서브모듈 2개 `submodule status` | 22초 이상 |

   앞의 1.4-2의 설정만으로도 상당 부분 줄일 수 있다.

---

## 2. 기존 상주·IPC 기반

### 2.1 simple-ipc

- **API** (`simple-ipc.h`)
  - 클라이언트: `ipc_client_try_connect` (`:89`), `ipc_client_send_command` (`:117`).
  - 서버: `ipc_server_init_async`/`start_async`/`stop_async`/`await` (`:186-214`), `ipc_server_run` (`:238`).
  - 애플리케이션은 `ipc_server_application_cb(app_data, request, len, reply_cb, reply_data)` 하나만 구현한다 (`:143-146`).
  - 콜백이 `SIMPLE_IPC_QUIT`를 반환하면 서버가 종료한다.
  - 서버 옵션은 `nr_threads`와 `uds_disallow_chdir` 둘뿐이다 (`:160-168`).
- **전송과 프레이밍**
  - Unix는 Unix domain socket(`compat/simple-ipc/ipc-unix-socket.c`), Windows는 named pipe(`compat/simple-ipc/ipc-win32.c`, 이름은 `\\.\pipe\<경로 변환>`, `:21-45`)를 쓴다.
  - 요청과 응답은 pkt-line으로 싸고 flush packet으로 끝을 표시한다 (`ipc-unix-socket.c:513-536`). 패킷 하나는 최대 65520바이트다 (`pkt-line.h:233-234`).
  - **연결 한 번에 왕복 한 번**만 한다 ("Simple-IPC only contains one round trip", `ipc-win32.c:470-474`).
- **스레드**
  - Unix는 accept 스레드 1개와 worker 스레드 N개가 FIFO를 공유한다 (`ipc-unix-socket.c:282-291`, `:881-909`).
  - Windows는 스레드마다 overlapped pipe 인스턴스를 하나씩 갖는다 (`ipc-win32.c:735-836`).
- **빌드 조건**
  - Windows는 `USE_WIN32_IPC` (`v2.56.1:config.mak.uname:510`, `:722`).
  - Unix는 pthread와 Unix socket이 둘 다 있을 때만 켜진다 (`v2.56.1:Makefile:2091-2115` 부근).
- **범용 명령 서버로 쓸 수 있는가? 전송 계층으로는 쓸 수 있지만 그 이상은 아니다.**
  - payload는 불투명한 바이트이고 응답을 여러 조각으로 보낼 수 있다 (`Documentation/technical/api-simple-ipc.adoc:31-32`).
  - 다음 기능이 없다:
    - stdin/stdout 스트리밍.
    - fd 전달.
    - exit code와 stderr 채널. 문서에도 "Clients do not have access to the stdin/stdout of the server process"라고 적혀 있다 (`api-simple-ipc.adoc:52-55`).
    - 대화형 왕복.
  - 콜백은 "임의의 worker 스레드"에서 불린다. 그런데 git builtin은 전역 상태와 `die()`를 쓰므로 콜백 안에서 builtin을 돌릴 수 없다(4장 참조).
  - 결국 범용 명령 서버를 만들려면 simple-ipc 위에 직접 프레이밍(argv, cwd, env, exit code, stderr)을 설계해야 하고, 실행 엔진도 git이 아닌 다른 것이어야 한다.

### 2.2 `fsmonitor--daemon`

- **구조** (`builtin/fsmonitor--daemon.c`)
  - IPC 스레드 풀(기본 8개, `:37`), 파일시스템 listener 스레드, health 스레드를 띄운 뒤 `ipc_server_await`에서 기다린다 (`:1207-1263`).
  - listener 구현은 OS별이다: `compat/fsmonitor/fsm-listen-{win32,darwin,linux}.c`.
  - health 스레드가 실제로 일하는 것은 Windows뿐이다. 60초마다 worktree 루트의 file ID가 바뀌었는지 보고 바뀌었으면 종료한다 (`fsm-health-win32.c:12`, `:89-172`).
- **프로토콜**
  - 요청은 pkt-line 메시지 하나다: `quit`, `flush`, V1 타임스탬프, 또는 V2 토큰 `builtin:<token_id>:<seq>` (`:700-743`).
  - 응답은 새 토큰 다음에 NUL로 구분한 변경 경로 목록이다 (`:816-922`).
  - 토큰이 오래되었으면 경로 자리에 `/`만 보내서 "전부 다시 검사하라"는 뜻을 전한다 (`:824-856`, 클라이언트 쪽 `fsmonitor.c:546`).
  - 응답 전에 쿠키 파일(`<gitdir>/fsmonitor--daemon/cookies/<pid>-<seq>`)을 만들어 listener가 그 시점까지 따라잡았는지 확인한다 (`:158-244`).
- **캐시 내용**: 토큰별 **변경 경로 배치**만 메모리에 둔다 (`:369-382`). stat 데이터나 index를 캐시하지 않는다.
- **수명**
  - 클라이언트가 연결에 실패하면 `git fsmonitor--daemon start`를 한 번 띄운다 (`fsmonitor-ipc.c:58-70`, `:105-112`). 그 프로세스가 다시 `run --detach`를 띄운다 (`:1535-1540`). 그래서 **자동 시작에는 2개가 든다**(실측과 일치).
  - `start`는 `fsmonitor.startTimeout`(기본 60초) 안에 상태가 LISTENING이 될 때까지 폴링한다 (`:39-40`, `:1485-1504`).
  - 끝내는 방법은 `stop`(`quit` 요청), worktree 삭제나 이동(Windows health 스레드), Linux의 `IN_UNMOUNT`/`IN_Q_OVERFLOW` (`fsm-listen-linux.c:347-350`)다.
- **hook 방식 비교**: `core.fsmonitor=<경로>`면 index를 refresh할 때마다 hook을 `sh -c`로 띄운다 (`fsmonitor.c:168-178`). **우리 환경에서는 hook 방식이 오히려 해롭다**(status마다 2초).

### 2.3 그 밖의 상주 요소

| 요소 | 상주? | 프로토콜 / 특징 | 근거 |
|---|---|---|---|
| `credential-cache--daemon` | 예 | Unix socket에 credential 형식 key=value. simple-ipc를 쓰지 않는다. | `builtin/credential-cache--daemon.c:233-238`, `:104-130` |
| `git daemon` | 예 (TCP) | 연결마다 fork해서 `upload-pack` 등을 띄운다. 명령 서버가 아니다. | `daemon.c:368`, `:452-460`, `:1125` |
| long-running process protocol | 호출자가 살아 있는 동안만 | filter driver(`filter.<d>.process`) 등에 쓴다. 명령 하나에 helper 하나다. | `sub-process.c`, `Documentation/technical/long-running-process-protocol.adoc` |
| `cat-file --batch*` 등 | 호출자가 유지 | 3장 참조 | |

### 2.4 "명령 서버 / 상주 git" 시도 여부

- **소스 트리 안**: 범용 명령 서버나 "모든 명령의 batch 모드" 설계 문서는 찾지 못했다. 관련 언급은 다음이 전부다.
  - `api-simple-ipc.adoc:4-55`: fsmonitor를 예로 든 일반 IPC 설명.
  - `Documentation/technical/partial-clone.adoc:283`: fetch용 장수 프로세스를 future work로 언급.
- **메일링 리스트·웹**
  - Mercurial의 command server / chg 같은 git 쪽 제안은 **찾지 못했다(미확인, 전수 검색 아님).** Mercurial 쪽은 https://wiki.mercurial-scm.org/CommandServer 에 있다.
  - git 쪽에서 실제로 들어간 상주 기능은 내장 FSMonitor뿐이다. v2.36.0에 들어왔다 (커밋 `16d9d6175b`; GitHub 블로그 https://github.blog/engineering/improve-git-monorepo-performance-with-a-file-system-monitor/ , 2022-06-29).
  - 프로세스 생성 비용을 줄이려는 실제 흐름은 셸 스크립트를 builtin으로 바꾸는 것(rebase, stash, add -i, submodule 대부분)이었다. 다만 Git for Windows 메인테이너의 정량 측정 자료는 미확인이다.

---

## 2b. (추가 요청) 내장 상주·백그라운드 기능의 활용도

- 근거는 `v2.56.1` 태그 기준이다. 실측은 이 머신(Linux, 2.56.0)에서 했다.
- "우리 환경"은 프로세스 생성과 파일 열기에 건당 비용이 붙는 Windows를 뜻한다.

### 2b.1 `fsmonitor--daemon` (내장 FSMonitor)

| 항목 | 내용 |
|---|---|
| (1) 지원 | **Windows**: `v2.56.1:config.mak.uname:503`, `:715` (`FSMONITOR_DAEMON_BACKEND = win32`), IPC는 named pipe (`:510`, `:722`). **macOS**: `:193` (darwin, FSEvents). **Linux**: `:77` (linux, inotify). Linux 백엔드는 **v2.55.0에 처음 들어왔다** (커밋 `ce48de8b2c` 2026-04-15, `Documentation/RelNotes/2.55.0.adoc:48`). Unix에서는 Unix socket이 있어야 한다 (`:76`, `:192` `ifndef NO_UNIX_SOCKETS`). bare 저장소, 원격 파일시스템(`fsmonitor.allowRemote`로 허용 가능), VFS for Git, Unix socket을 지원하지 않는 FS(NTFS·FAT32 위의 Unix socket)는 사용 불가로 판정한다 (`v2.56.1:fsmonitor-settings.h:19-23`). |
| (2) 줄이는 비용 | **파일 I/O**(index 엔트리마다 lstat, untracked 탐색의 디렉터리 stat·opendir). 프로세스 생성은 줄이지 않는다. 오히려 첫 호출에 자동 시작용 2개가 붙는다. hook 방식에 비하면 status마다 hook 1개를 없앤다. |
| (3) 켜는 법·부작용 | `core.fsmonitor=true`. `core.untrackedCache=true`와 같이 써야 untracked 탐색까지 줄어든다 (`fsmonitor.c:660-683`, `dir.c:2555-2556`). 부작용: 저장소마다 상주 프로세스 1개(스레드 8개 이상), `<gitdir>/fsmonitor--daemon/cookies` 쓰기, 첫 응답은 trivial(전체 검사)이다. 재부팅하거나 worktree를 이동하면 다시 자동 시작(2개)한다. 시작 대기 시간은 최대 60초다. |
| (4) 우리 목적 | **그대로 쓸 수 있는 범위**: status·diff·add·commit의 index refresh에서 파일 stat 수를 크게 줄인다. 파일 열기 비용이 큰 환경이라면 체감 효과가 크다. **못 미치는 부분**: 클라이언트 쪽 git.exe 1개는 그대로다. 줄이는 것은 lstat/opendir이고 파일 열기(index, pack, config 읽기)는 아니다. Windows 보안 제품이 ReadDirectoryChangesW나 named pipe에 어떻게 반응하는지는 미확인이다. Scalar 문서는 Windows에서 untracked cache를 신뢰할 수 없다고 적고 있다(2b.5). |

**이 머신에서 실측** (임시 저장소, 파일 10,000개, 디렉터리 50개, `.scratch/r2a/bench/fsm/`, 스크립트 `bench/fsm_stats.sh`)

- 켜기 전: `git fsmonitor--daemon status` 출력은 "fsmonitor-daemon is not watching ..."이고 rc=1이었다.
- `git config core.fsmonitor true`(+`core.untrackedCache true`) 후 첫 `git status`: git 프로세스 3개. child는 `fsmonitor:git fsmonitor--daemon`(start)과 `background:git fsmonitor--daemon`(run)이었다. 이후 `status` 출력은 "fsmonitor-daemon is watching ..."이고 rc=0, `.git/fsmonitor--daemon.ipc` 소켓이 생겼다. **2.56.0 Linux에서 실제로 켜지는 것을 확인했다.**
- 두 번째 `status`: git 프로세스 1개, child 0개.
- 파일 2개를 바꾼 뒤 `status`: 변경이 올바르게 보고되었다(` M d7/f7`, `?? d9/new.txt`). trace2 perf에는 `fsm_client query/response-length:61`, `fsmonitor apply_count:2`가 찍혔다. IPC 질의에 걸린 시간은 약 0.26ms였다.
- stat 수 (trace2 perf, `status --porcelain`):

  | 설정 | `preload/sum_lstat` | untracked `opendir` | 20회 평균 |
  |---|---:|---:|---:|
  | fsmonitor off, untrackedCache off | 10000 | (51개 디렉터리 탐색) | 4.36 ms |
  | fsmonitor off, untrackedCache on | 10000 | 0 | 2.87 ms |
  | fsmonitor on, untrackedCache on | **1** | 0 | 2.86 ms |

  Linux ext4에서는 lstat이 싸서 시간 차이가 작다. lstat 10000→1 감소가 Windows와 보안 제품 환경에서 얼마나 효과를 내는지는 R3 실측이 필요하다(미확인).

### 2b.2 `credential-cache--daemon`

| 항목 | 내용 |
|---|---|
| (1) 지원 | Linux와 macOS에서 동작한다 (Unix socket; 빌드 대상 `v2.56.1:Makefile:1419-1420`). **Windows는 v2.45.0부터 실행 시점에 판단한다.** afunix 서비스가 있으면 동작한다 (커밋 `2406bf5fc5` "Win32: detect unix socket support at runtime", `v2.56.1:compat/mingw.c:3837-3845`, `builtin/credential-cache--daemon.c:315-316`). 없으면 "unavailable; no unix socket support"로 die한다. 사내 PC에서 실제로 되는지는 미확인이다. |
| (2) 줄이는 비용 | 사람의 입력과 외부 helper(GCM, 키체인 등)를 다시 부르는 비용. **프로세스 수는 줄지 않는다.** credential 조회마다 `git credential-cache get`이 `sh -c` helper로 뜨기 때문이다 (`credential.c:444-452`). 첫 사용 때는 daemon도 하나 뜬다 (`builtin/credential-cache.c:71-90`). |
| (3) 켜는 법·부작용 | `credential.helper=cache --timeout=<초>`. 비밀번호가 메모리에 timeout 동안 남는다. |
| (4) 우리 목적 | 효과가 거의 없다. Git for Windows의 기본 helper(GCM, 외부 .exe)와 비교하면 helper exe가 git.exe(credential-cache)로 바뀔 뿐 건수는 같다. 진짜로 줄이려면 credential을 **우리 데몬이 직접 처리**해야 한다(예: helper를 우리 얇은 클라이언트로 지정). 하지만 그것도 helper 프로세스 1개는 남는다. |

### 2b.3 `git daemon` (git:// 서버)

| 항목 | 내용 |
|---|---|
| (1) 지원 | 세 OS 모두 빌드된다 (`PROGRAM_OBJS += daemon.o`, `Makefile:793`). Windows에서는 `NO_POSIX_GOODIES`(`v2.56.1:config.mak.uname:519`, `:729`) 때문에 `--user`, `--group`, `--detach` 같은 권한 관련 기능이 빠진다 (`v2.56.1:daemon.c:1189-`). |
| (2) 줄이는 비용 | 없음. 서버 쪽 TCP 리스너일 뿐이고, 연결마다 `upload-pack`/`receive-pack`을 자식으로 띄운다 (`daemon.c:368`, `:452-460`). |
| (3) 켜는 법·부작용 | `git daemon --base-path=... --export-all`. 인증과 암호화가 없다. |
| (4) 우리 목적 | **해당 없음.** 클라이언트 쪽 프로세스(fetch, rev-list, index-pack...)는 그대로이고, 로컬에서 쓰면 서버 쪽 프로세스까지 우리 PC 몫이 된다. 범용 명령 서버로 재활용할 구조(연결당 fork/exec)도 아니다. |

### 2b.4 `git maintenance` (스케줄러 연동)

| 항목 | 내용 |
|---|---|
| (1) 지원 | `resolve_scheduler()` (`v2.56.1:builtin/gc.c:2932-2955`): macOS는 launchctl, Windows는 schtasks (`:2212`), Linux는 systemd timer(`:2559`)가 있으면 그것을, 없으면 crontab(`:2414`)을 쓴다. 스케줄 작업은 `git --exec-path=... for-each-repo --config=maintenance.repo maintenance run --schedule=<hourly/daily/weekly>`를 실행한다 (`:2354`, `:2510`). |
| (2) 줄이는 비용 | **포그라운드 프로세스 생성**: `git maintenance register`/`start`는 그 저장소에 `maintenance.auto=false`를 쓴다 (`v2.56.1:builtin/gc.c:1728-1729`). 이후 commit·merge·fetch(master는 rebase·cherry-pick 포함)마다 뜨던 `maintenance run --auto` 자식이 사라진다(실측 2→1). **파일 I/O와 계산**: commit-graph(log와 merge-base가 빨라짐), loose 객체 정리, incremental repack(열어야 할 pack 수 감소), prefetch를 백그라운드로 미리 해 둔다. |
| (3) 켜는 법·부작용 | `git maintenance start` (`register` + 스케줄러 등록). Windows에서는 schtasks.exe를 호출하고 작업 스케줄러에 작업이 등록된다. 백그라운드 작업도 매번 git 프로세스를 여러 개 띄운다(for-each-repo, maintenance, 그 자식들). 사용자가 기다리는 시간은 아니지만 보안 제품의 부하는 같다. 사내 정책이 schtasks 등록을 막을 수 있다(미확인). |
| (4) 우리 목적 | **바로 쓸 만하다.** 포그라운드 프로세스를 명령마다 1개 줄이는 가장 싼 방법이다. 스케줄러 등록이 막혀 있으면 `maintenance.auto=false`만 걸고 우리 데몬이 한가할 때 `git maintenance run`을 돌리는 방식으로 대신할 수 있다. 못 미치는 부분: 프로세스 생성의 핵심(명령 자체, 전송, 연결성 검사)은 건드리지 않는다. |

### 2b.5 Scalar

| 항목 | 내용 |
|---|---|
| (1) 지원 | 세 OS 모두 빌드된다 (`OTHER_PROGRAMS += scalar`, `Makefile:918`). fsmonitor 설정은 플랫폼이 지원할 때만 넣는다 (`v2.56.1:scalar.c:127-130`, `:196-200`). 따라서 2.55 이상의 Linux에서도 켜진다(앞의 2b.1). |
| (2) 줄이는 비용 | 설정 묶음과 상주 요소 활성화. (a) **프로세스**: `gc.auto=0`, `receive.autoGC=false`, maintenance 등록(→ `maintenance.auto=false`). (b) **파일 I/O**: `core.fsmonitor=true`와 fsmonitor daemon 시작(`:259-264`), `index.version=4`, `index.skipHash`, `index.threads`, `core.untrackedCache`(Windows는 false). (c) **계산**: `commitGraph.changedPaths`, `pack.usePathWalk`, `status.aheadBehind=false`, `fetch.showForcedUpdates=false` (`v2.56.1:scalar.c:140-183`). |
| (3) 켜는 법·부작용 | `scalar register` 또는 `scalar clone`. sparse-checkout과 partial clone이 기본값이 될 수 있다(clone). `fetch.unpackLimit=1`이라 fetch할 때마다 index-pack을 쓴다. Windows에서 `core.untrackedCache=false`로 둔다는 것은 Scalar 기능 테스트에서 "Windows에서 신뢰할 수 없다"고 판단한 결과다 (`v2.56.1:scalar.c:167-180` 주석). 사용자 전역 설정이 아니라 저장소 설정을 바꾼다. |
| (4) 우리 목적 | **설정 출발점으로 쓸 만하다.** 우리 목적에 맞는 것은 maintenance 분리, fsmonitor, index v4와 skipHash다. 못 미치는 부분: 명령마다 git.exe가 뜨는 구조는 그대로다. Windows에서는 untracked cache가 꺼지므로 untracked 탐색의 I/O가 남는다. `status.aheadBehind=false`는 출력 내용을 바꾼다. |

**2b 요약**: 다섯 가지 중 **프로세스 생성을 실제로 줄이는 것은 maintenance 분리(명령당 -1)뿐이다.** fsmonitor와 Scalar 설정은 파일 I/O를 줄인다. credential-cache와 git daemon은 우리 목적에 거의 효과가 없다. 어느 것도 "git.exe 1회 실행"을 없애지 못한다.

---

## 3. 장수 프로세스로 쓸 수 있는 모드

`.scratch/r2a/bench/coproc.py`로 요청 하나를 쓴 뒤 **stdin을 닫지 않은 채** 2초 안에 응답이 오는지 확인했다(2.56.0). 응답이 오면 코프로세스(요청을 계속 받는 장수 프로세스)로 쓸 수 있다.

| 모드 | 추가 버전 | EOF 전 응답 | 할 수 있는 일 | 근거 |
|---|---|---|---|---|
| `cat-file --batch` / `--batch-check` | 오래됨 | 예 | 객체 내용과 정보 읽기 | `builtin/cat-file.c` |
| `cat-file --batch-command [--buffer]` | 2.36 (`440c705ea6`) | 예 (`flush`) | `contents`/`info`/`flush`. 2.56부터 `remote-object-info <remote> <oid>...` (`0ae93f56ec`) | `Documentation/git-cat-file.adoc:143-200` |
| `cat-file --batch --filters` | | (예) | smudge filter를 적용한 worktree 내용 | `git-cat-file.adoc:79-81`, `:116`, `:134` |
| `update-ref --stdin [-z] [--batch-updates]` | 1.8.5 (`c750ba9519`) | 예 (`start: ok`) | ref 트랜잭션: `start`/`prepare`/`commit`/`abort`, `symref-update` | `Documentation/git-update-ref.adoc:13`, `:139-154` |
| `check-attr --stdin` | | 예 (속성을 지정할 때. `-a`에 속성이 없으면 출력이 없다) | `.gitattributes` 판정 | `builtin/check-attr.c:98`, `:202` |
| `check-ignore --stdin -v -n` | | 예 | `.gitignore` 판정 | `builtin/check-ignore.c:148`, `:196` |
| `check-mailmap --stdin` | | 예 | mailmap | `builtin/check-mailmap.c:74-80` |
| `diff-tree --stdin [-p --format]` | 오래됨 | 예 | 커밋이나 트리 쌍의 diff (show와 log -p의 본문) | `builtin/diff-tree.c:221` |
| `diff-pairs -z` (NUL로 flush) | 2.50 (`5bd10b2adc`) | 예 | 임의 blob 쌍의 patch | `Documentation/git-diff-pairs.adoc:11-20` |
| `merge-tree --stdin` | 2.39 (`ec1edbcb56`) | 예 | worktree 없이 3-way 병합해서 tree와 충돌 정보 계산 | `builtin/merge-tree.c:650` |
| `hash-object --stdin-paths [-w]` | 오래됨 | 예 | worktree 파일 해시(clean filter 포함)와 blob 쓰기 | `builtin/hash-object.c:35` |
| `mktree --batch` | | 예 | tree 객체 만들기 | `builtin/mktree.c:200` |
| `fast-import` | 오래됨 | 예 (`ls`, `cat-blob`, `get-mark`, `checkpoint`) | commit, tree, blob 생성과 ref 갱신 | `Documentation/git-fast-import.adoc:1081-1316` |
| `name-rev --annotate-stdin` | | **아니오**(2.56.0 실측, 원인 미확인. master 코드는 줄마다 flush한다, `builtin/name-rev.c:888-895`) | | |
| `rev-list --stdin`, `for-each-ref --stdin` (2.41), `update-index --stdin`/`--index-info`, `pack-objects --stdin` | | **아니오**(EOF까지 읽고 한 번 실행) | 한 번에 일괄 처리 | 실측 |
| `fsmonitor--daemon` | 2.36 | (IPC) | 변경 경로 | 2.2 |
| 원격 헬퍼 프로토콜 (`git-remote-*`) | | 예 | fetch·push 전송 대행. **git이 헬퍼를 띄우는 방향**이다. | `Documentation/gitremote-helpers.adoc` |

**새 프로세스 없이(장수 코프로세스만으로) 조립할 수 있는 개발 흐름 작업**

- **log, show, blame 일부**: commit 객체를 `cat-file --batch`로 읽어 데몬이 직접 걷는다. diff 본문은 `diff-tree --stdin`과 `diff-pairs`로 만든다. 다만 commit-graph와 bitmap을 쓰는 git의 rev-walk 최적화는 쓰지 못한다.
- **ref 목록과 조회**: 데몬이 `refs/`, `packed-refs`, reftable을 직접 읽어야 한다. 장수 모드로는 `for-each-ref`가 불가능하다. `update-ref --stdin`의 `verify`는 쓸 수 있다.
- **ref 갱신, 브랜치 생성과 삭제**: `update-ref --stdin` 트랜잭션.
- **index를 거치지 않는 commit 생성** (예: `commit -a`를 흉내 내기): `hash-object --stdin-paths -w` → `mktree --batch` → commit 객체(`fast-import`로) → `update-ref --stdin`. 또는 `fast-import` 하나로 처리한다. **index 파일은 갱신되지 않는다.**
- **merge 계산**: `merge-tree --stdin`. 결과를 worktree와 index에 반영하는 일은 불가능하다.
- **ignore/attr 판정**: `check-ignore`와 `check-attr` 코프로세스.

**불가능한 작업** (장수 모드가 없다)

- **index 읽기와 쓰기 전체**: `status`의 index↔worktree 비교, `add`, `reset`, `checkout`/`switch`, `stash`, `restore`. `update-index --stdin`과 `ls-files`는 EOF까지 읽는 한 번짜리라 매번 프로세스가 뜬다.
- **worktree 갱신**: checkout, merge·rebase 결과 반영, smudge 적용. 반영은 `cat-file --filters`로 내용을 받아 데몬이 직접 쓸 수는 있다. 하지만 index의 stat 정보를 갱신할 방법이 없다.
- **fetch, push, clone 전송**: 장수 모드가 없다. `remote-object-info`는 객체 정보 조회만 한다.
- **hook 실행, 서명, editor**: 본질적으로 외부 프로세스다.
- **서브모듈 재귀**: 서브모듈마다 별도 코프로세스 묶음이 필요하다.

---

## 4. git 본체를 in-process 데몬으로 만들기 어려운 이유

1. **`die()`와 exit가 오류 처리의 기본이다.**
   - `die()`(`usage.c:201-212`)는 `die_routine`을 부른 뒤 `exit(128)`로 끝난다. `BUG()`도 `exit`한다 (`usage.c:349-353`).
   - master `*.c`에 `die(` 호출이 약 3,233줄 있다(v2.56.1은 약 3,211줄; `git grep -c` 합계라 대략치). `builtin/`에는 `exit(`이 약 91줄 있다.
   - longjmp 같은 복구 장치가 없다. 트리 안의 `longjmp`는 vendored 테스트 프레임워크 `t/unit-tests/clar`뿐이다.
   - `set_die_routine`을 바꾸는 곳(fast-import, daemon, http-backend, run-command의 child·async)도 결국 프로세스나 스레드를 끝낸다 (`run-command.c:795`, `:1245-1246`).
   - 정리 작업은 프로세스가 끝날 때 일어난다. lockfile과 tempfile은 `atexit`와 시그널 핸들러로 지운다 (`tempfile.c:117-118`, `lockfile.c:83`, `sigchain.c:11`). 요청 단위로 정리하는 개념이 없다.
2. **전역 상태**
   - `the_repository`는 전역이다 (`repository.c:28-32`). 이를 직접 쓰는 파일은 `USE_THE_REPOSITORY_VARIABLE`로 표시한다 (`repository.h:250-251`, v2.46에서 도입, `RelNotes/2.46.0.adoc:198-200`). 그런 파일이 master에 **247개**, v2.56.1에 258개 있다(직접 센 값). 줄어들고는 있지만 속도는 느리다.
   - `the_hash_algo`도 `the_repository->hash_algo` 매크로다 (`hash.h:273`).
   - `environment.c:44-77`에 설정 전역이 다수 있다 (`default_abbrev`, `auto_crlf`, `comment_line_str` 등). `config.c:75`의 `protected_config`도 정적이다.
   - git 안에서 여러 저장소나 여러 요청을 동시에 처리하면 이 상태들이 섞인다.
3. **스레드 안전성**: 객체 읽기 lock(`odb.c:302-314`)을 켰을 때 병렬로 부를 수 있는 함수는 `odb_read_object` 계열 몇 개뿐이다 (`odb.h:456-485`). repository, config, refs, index에는 전역 lock이 없다. 스레드 안전성을 감사하지는 않았다(미확인).
4. **누수**
   - `UNLEAK()`는 2017년에 도입(`0e5bba53af`)되었고 2024-11에 사용처가 모두 정리된 뒤 매크로가 제거되었다 (`52c7dbd036`).
   - CI에 `linux-leaks` 잡이 있고 (`ci/lib.sh:419-420`, `.github/workflows/main.yml:415-418`), 테스트별 `TEST_PASSES_SANITIZE_LEAK` 표시는 사실상 사라졌다(전체가 leak-clean인 것을 전제로 한다고 보인다; 직접 돌려 보지는 않았다, 미확인).
   - 따라서 "의도된 누수"는 예전보다 큰 장애물이 아니다. 하지만 정적 캐시(packed_git 목록, commit-graph, config 캐시 등)가 프로세스 수명을 전제로 한다는 점은 남는다. 이 캐시들을 전수 조사하지는 않았다(미확인).
5. **libification 진행 상황**
   - 전용 기술 문서는 없다. RelNotes에 the_repository 축소 작업이 계속 기록되어 있다 (`2.47.0.adoc:89` … `2.53.0.adoc:112`, `2.56.0.adoc:508`, `2.98.0.adoc:559`).
   - 2.98에는 플러그인 가능한 ODB source 구조(`odb/source-files.c`)가 보인다. 이 구조의 범위와 의도는 미확인이다.
6. **`contrib/libgit-sys`, `contrib/libgit-rs`** (master와 v2.56.1 모두 있음, 커밋 `e7f8bf125c`)
   - 공개 함수는 **7개뿐이다**: configset alloc/free/add_file/get_int/get_string과 user_agent 두 개 (`contrib/libgit-sys/public_symbol_export.h:4-16`).
   - README는 "Proof-of-concept"라고 적고 있다.
   - repository, odb, refs, revwalk, index API는 없다. **우리 목적의 엔진으로는 쓸 수 없다.**
7. **Rust 도입**
   - 트리 최상위에 `Cargo.toml`(crate `gitcore`, staticlib)과 `src/{csum_file,hash,loose,varint}.rs`가 있다. 대부분 C 구현을 대체하거나 C에서 호출하는 내부 모듈이다.
   - 빌드 스위치: meson `rust` 옵션은 기본 enabled다 (`meson_options.txt:84-85`). Makefile은 `NO_RUST`/`WITH_RUST`, `-DWITH_RUST` (`Makefile:491-505`, `:1612-1614`).
   - compat hash(SHA-1과 SHA-256 상호운용)는 Rust가 있어야 한다 (`repository.c:202-208`).
   - 공개된 계획 (`Documentation/BreakingChanges.adoc:174-217`): 2.52에서 Meson 자동 감지, 2.55에서 기본 활성화, **3.0에서 필수**. 3.0 직전 버전을 LTS로 지정한다. 다운스트림 영향이 크면 필수화를 늦출 수 있다.
   - 즉 Rust는 **git 내부 구현 언어**로 들어오는 것이다. 외부에서 쓸 Rust API(libgit-rs)는 여전히 PoC 수준이다.
8. **외부 in-process 대안** (참고, 상세는 다른 조사): gitoxide의 상태는 https://github.com/GitoxideLabs/gitoxide/blob/main/crate-status.md 에 있다. status, diff, rev-walk, fetch는 상당 부분 갖췄고 push는 미완이다. libgit2는 조사하지 않았다(미확인).

**정리**: git 본체를 "한 프로세스가 여러 요청을 처리하는" 서버로 만들려면 die와 exit, 전역 상태, 프로세스 수명을 전제로 한 캐시와 정리를 모두 바꿔야 한다. 현실적으로 가능한 길은 두 가지다. (a) **요청마다 fork하는 방식**: Windows에는 fork가 없어 해당이 없다. (b) **git이 이미 제공하는 장수 모드를 코프로세스로 붙잡는 방식**: 3장의 방법이다.

---

## 5. 결론: 끼어들 지점과 혼합 설계의 제약

### 5.1 데몬이나 대체 exe가 끼어들 수 있는 지점

| 지점 | 메커니즘 | 장점 | 단점과 위험 |
|---|---|---|---|
| **`git` 자체를 대체** (PATH의 `git.exe`를 얇은 클라이언트로) | 사용자, IDE, 스크립트가 부르는 모든 `git` | 가장 넓다. 읽기 명령을 데몬에서 처리하면 git.exe 생성 1회를 IPC 1회로 바꾼다. 처리하지 못하는 명령은 진짜 git으로 넘긴다. | 얇은 클라이언트 exe도 프로세스다. **"1초→0초"가 아니라 "git.exe 1회 → client.exe 1회"다.** 보안 제품이 새 exe를 git.exe보다 무겁게 볼 수도 있다(미확인). 대체 exe로 넘기면 1+1회가 된다. 출력 호환(색, pager, 종료 코드, 로케일)을 맞춰야 한다. |
| **`GIT_EXEC_PATH` / `--exec-path`** | `setup_path()`가 PATH 맨 앞에 붙인다 (`exec-cmd.c:333-345`). **내부 자식 git(`git_cmd=1`)은 `"git"`을 PATH에서 찾는다** (`exec-cmd.c:352-367`, `run-command.c:421-422`). | git이 내부에서 띄우는 자식(maintenance, stash의 update-index, pull의 fetch·merge, submodule describe 등)을 우리 exe로 가로챌 수 있다. dashed external(`git-<x>`)도 같은 경로로 가로챈다. | 우리 exe가 그 일을 직접 하지 못하면 진짜 git을 다시 띄워야 해서 이득이 없다. 데몬이 처리할 수 있는 자식은 maintenance 무시, describe, rev-parse 같은 조회 정도다. builtin을 in-process로 부르는 경로(`git status`의 대부분)는 가로챌 수 없다. |
| **alias** | `alias.x` | 설정만으로 된다. | alias 자체가 **추가 프로세스를 만든다**(1.1, 실측 2개). 해결책이 아니라 비용이다. |
| **fsmonitor hook 프로토콜** (`core.fsmonitor=<exe>`, V2 토큰) | refresh마다 hook 실행 (`fsmonitor.c:168-178`) | 우리 데몬의 변경 감지를 git에 주입할 수 있다. | **status마다 프로세스 +1** (`sh -c` 경유, `use_shell=1`이라 Windows에서는 sh.exe까지 뜰 수 있다; 미확인). 내장 IPC(`core.fsmonitor=true`)보다 나쁘다. 내장 daemon을 쓸 수 없을 때만 고려한다. |
| **내장 fsmonitor IPC 프로토콜 흉내** | `<gitdir>/fsmonitor--daemon.ipc` (named pipe, Unix socket)에 우리 데몬이 응답 (프로토콜은 2.2) | git.exe가 프로세스를 띄우지 않고 우리 데몬에게서 변경 목록을 받는다. 우리 데몬이 이미 파일 감시를 하고 있다면 중복을 없앤다. | 비공개 내부 프로토콜이라 버전마다 바뀔 수 있다. 쿠키 동기화를 정확히 흉내 내야 하고, 틀리면 status가 틀린다. |
| **hook** (`core.hooksPath`) | commit, checkout, push 등 | 이벤트를 데몬에 알려 캐시를 무효화하는 데 쓴다. | hook 자체가 프로세스다. **줄이려면 hook을 없애야 한다.** |
| **credential helper** | `credential.helper=<우리 client>` | 데몬이 토큰을 캐시하고 GCM 호출을 줄인다. | helper 1개는 남는다(조회마다 `sh -c` 경유 가능). |
| **원격 헬퍼** (`git-remote-<scheme>`, `url.<x>.insteadOf`) | fetch, push 전송 | 데몬이 연결과 인증을 유지하는 전송 대행자가 될 수 있다. | helper 프로세스 1개는 남는다. index-pack과 rev-list는 git 쪽에 남는다. |
| **설정으로 자식 제거** (`maintenance.auto=false`, `gc.auto=0`, `submodule.recurse`/`--ignore-submodules`, `GIT_PAGER=cat`/`pager.<cmd>=false`, alias 사용 금지, ssh 명령 이름을 `ssh.exe`로) | — | 코드 없이 즉시 프로세스 1~4개를 줄인다. | maintenance를 따로 돌려야 한다. 서브모듈 상태 표시를 잃는다. |

### 5.2 "읽기는 데몬에서, 쓰기와 미지원은 진짜 git으로" 혼합 설계의 제약

1. **index가 경계다.** 장수 모드로 index를 읽고 쓸 수 없다(3장). 결국 다음 중 하나를 골라야 한다.
   - 데몬이 index 형식(v2/v3/v4, 확장 `UNTR`/`FSMN`/`link`/`sdir`, `index.skipHash`)을 **직접 파싱**한다.
   - git에 위임한다.

   데몬이 status를 직접 계산하려면 git의 racy-clean 규칙, `core.trustctime`/`checkStat`, untracked cache, fsmonitor 토큰 확장까지 맞춰야 결과가 같아진다.
2. **쓰기는 lock 파일로 직렬화된다** (`index.lock`, `<ref>.lock`, `tempfile.c`/`lockfile.c`). 진짜 git이 쓰는 동안 데몬이 index를 캐시하고 있으면 캐시가 낡는다. 무효화 신호로 쓸 수 있는 것은 hook(프로세스 비용 있음), 파일 감시(fsmonitor 방식), index의 mtime·크기·체크섬 확인이다.
3. **ref 저장 형식이 여러 가지다**: files, packed-refs, reftable. 2.98은 `--ref-storage-format`을 `<format>://<payload>`로 확장했다 (`RelNotes/2.98.0.adoc`). 데몬이 직접 읽으려면 형식을 모두 지원하거나, 지원하지 않는 형식이면 위임해야 한다.
4. **설정의 의미를 그대로 재현해야 한다**: `includeIf`, `GIT_CONFIG_*` 환경변수, `safe.directory`, 저장소 탐색(`GIT_DIR`, `GIT_WORK_TREE`, `GIT_CEILING_DIRECTORIES`), worktree와 `commondir`, 서브모듈의 `.git` 파일. 하나라도 다르면 진짜 git과 결과가 갈린다.
5. **Windows 고유 동작**: `core.autocrlf`와 clean/smudge 필터(필터 프로세스는 long-running 프로토콜로 **명령마다** 뜬다. 예: git-lfs), 대소문자 무시, 8.3 경로, `core.fscache`(Git for Windows 전용, 이 트리에는 없다; 미확인).
6. **진짜 git으로 넘기는 비용**: 데몬이 처리하지 못한 명령은 "client.exe + git.exe"로 오히려 1회 늘어난다. 넘기는 비율이 높으면 손해다. 그래서 대상 명령은 **실측 빈도가 높고 데몬이 완전히 처리할 수 있는 읽기 명령**으로 좁혀야 한다. 후보는 status(fsmonitor와 함께), log, show, diff(커밋 간), branch 목록, rev-parse, `submodule status`다.
7. **가장 큰 절감 대상은 쓰기 쪽의 "부수 자식"이다.** 설정으로 없앨 수 있는 것(maintenance auto, alias, pager)을 먼저 없애야 한다. 그다음 큰 덩어리는 git 구조상 데몬으로 옮기기 어려운 서브모듈 재귀, pull, fetch/push다. 이 덩어리를 줄이려면 git을 대체하는 구현(gitoxide 등의 in-process 엔진)이 필요하다. git의 장수 모드만 조립해서는 부족하다.

---

## 부록: 미확인 항목

- Windows(MSYS2 sh)에서 `git-submodule.sh`의 서브셸 fork 수와 비용. strace를 못 써서 Linux에서도 fork는 세지 못했다.
- 보안 제품이 `_waccess` PATH 탐색, named pipe, ReadDirectoryChangesW, 새로 만든 exe에 붙이는 비용.
- 사내 PC에서 afunix 서비스(credential-cache)와 schtasks 등록이 허용되는지.
- `name-rev --annotate-stdin`이 2.56.0에서 EOF 전에 응답하지 않는 원인.
- 2.57~2.97 RelNotes가 없는 이유. 2.56 다음이 곧 2.98이다(`Documentation/RelNotes/` 목록 기준).
- git 커뮤니티의 범용 명령 서버나 상주 git 제안 존재 여부(lore 전수 검색 안 함). Git for Windows 메인테이너의 프로세스 생성 비용 정량 자료.
- repository, config, refs의 스레드 안전성 전수 감사. 정적 캐시 목록 전수.
- libgit2의 기능 범위.
