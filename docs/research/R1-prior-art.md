# R1. 선례 조사: git/VCS의 프로세스 시작 비용·파일 I/O 비용 회피 구조

- 조사일: 2026-12-10 (모든 "최신 상태"는 이 날짜 기준으로 `gh api`, GitLab API, PyPI/crates.io API, 웹 페이지에서 확인)
- 대상 질문: 상주 데몬·명령 서버·라이브러리 내장·장수 git 프로세스 재사용 등으로 프로세스 시작/파일 I/O 비용을 줄인 선례에서 무엇을 재사용하거나 배울 수 있는가.
- 이 문서의 우리 환경 가정: 사내 Windows PC에서 보안 프로그램 때문에 `pwsh.exe` 1회 실행에 약 1초. 가벼운 exe 비용은 미확인.

## 0. 읽는 법과 신뢰도

- 근거 URL이 없는 주장은 쓰지 않았다. 확인하지 못한 것은 "미확인"으로 표기했고, 내 해석은 "추정"으로 표기했다.
- 버전·날짜는 모두 이번 조사에서 API나 페이지로 확인한 값이다. 이 세계의 git은 안정판 2.56.1(2026-10-26, https://git-scm.com/), 다음 버전은 `Git 2.98-rc1` 커밋(2026-12-07, https://github.com/git/git/commits/master)으로 보인다. 번호가 점프한 이유는 미확인이다.
- 접근하지 못한 자료(우회하지 않음):
  - `repo.mercurial-scm.org`, `lore.kernel.org`는 Anubis 봇 차단(403/Access Denied)이라 직접 못 읽었다. Mercurial 소스는 PyPI의 `mercurial-7.2.6.tar.gz` sdist(https://files.pythonhosted.org/packages/source/m/mercurial/mercurial-7.2.6.tar.gz)에서 읽었다. git 메일링 리스트 글은 검색 결과 요약만 봤다고 표시한다.
  - JetBrains 블로그(https://blog.jetbrains.com/dotnet/2026/09/09/why-rider-and-resharper-were-slow-to-start-and-how-microsoft-helped-fix-the-problem/)는 403. 검색 결과 요약만 근거로 쓴다.
  - GitLab 2019 블로그(https://about.gitlab.com/blog/git-performance-on-nfs/)는 본문이 아니라 목록 페이지만 받아졌다. 검색 결과 요약만 근거로 쓴다.
- 읽은 웹 페이지 안에 에이전트에게 지시하는 문장이 하나 있었다(GitLab 에픽 페이지의 "glab 추천"). 자료일 뿐이라 따르지 않았다.

## 1. 한눈에 보는 표

"없애는 비용" 열: P=프로세스 생성, I=파일 I/O(lstat/디렉터리 스캔/객체 읽기), C=계산(파싱·diff 등).

| # | 선례 | 한 줄 요약 | 없애는 비용 | Windows | 상태(2026-12-10) |
|---|---|---|---|---|---|
| A | git `fsmonitor--daemon` + simple-ipc | 작업트리 변경 목록을 상주 데몬이 유지, git이 IPC로 질의 | I (P는 못 없앰) | 지원 | 활발. Linux 백엔드는 2.55.0에 추가 |
| B | `core.untrackedCache` | 디렉터리 mtime으로 untracked 스캔 생략 | I | Scalar가 신뢰성 문제로 Windows에서 끔 | git 내장, 유지 |
| C | Scalar / microsoft/git | 위 기능들을 한 번에 설정하는 도구 | I | 지원 (Windows 우선) | 활발 (`microsoft/git` 2026-12-09 pre-release) |
| D | VFS for Git | ProjFS로 작업트리 가상화 | I | Windows 전용 | 유지보수 성격. 신규 도입은 Scalar 권장 |
| E | Watchman + fsmonitor hook | 범용 파일 감시 데몬 + git hook | I (P는 오히려 늘림, 추정) | 지원 | 매우 활발(주간 릴리스) |
| F | `gix-fsmonitor(-daemon)` | Rust로 만든 git 호환 fsmonitor 데몬 | I | 코드는 있음, 실행 검증은 교차 컴파일만 | 신규, 0.1.0 |
| G | Mercurial `chg` / command server / `rhg` | Python 시작 비용 회피용 상주 서버 + 얇은 C 클라이언트, 그리고 Rust 네이티브 경로 | P(인터프리터 시작) | `chg`는 Unix 전용 | 유지 (Mercurial 7.2.6) |
| H | Sapling / EdenFS | 가상 파일시스템으로 status/checkout을 O(수정량)으로 | I | EdenFS는 ProjFS로 지원 | 활발 |
| I | GitLab Gitaly | RPC 서비스 + 장수 `git cat-file --batch-command` 캐시 | P | 서버용(Linux), 해당 없음 | 활발 |
| J | romkatv/gitstatus | 프롬프트용 상주 status 데몬(C++) | P, I, C | 네이티브 Windows 미지원(MSYS2/Cygwin은 지원) | 1.5.5(2024-03) 이후 릴리스 없음, 커밋은 2026-11까지 |
| K | jj, GitButler, gitui, lazygit, GitHub Desktop, VS Code | 라이브러리와 git CLI 분담 방식이 각각 다름 | 다양 | 모두 지원 | 모두 활발(gitui만 최근 2개월 조용) |
| L | JGit, go-git, Dulwich, isomorphic-git, libgit2 | in-process 재구현 | P | 지원 | 활발. 기능·hook 한계 있음 |
| M | 기타 (git 내부의 장수 프로세스 프로토콜, Oh My Posh, 개별 cat-file 상주 시도들, Gradle 데몬) | 다양 | P | 일부 | 다양 |

## 2. 항목별 상세

### A. git 내장 `fsmonitor--daemon`과 simple-ipc

**무엇을 하는가.** 작업트리 하나를 OS 파일 변경 통지로 감시하는 상주 데몬이다. `git status` 등이 "토큰 이후 바뀐 경로 목록"을 데몬에 물어서 전체 `lstat()` 스캔을 건너뛴다. 문서: "A daemon to watch the working directory for file and directory changes using platform-specific filesystem notification facilities", 클라이언트와는 "simple IPC interface instead of the slower hooks interface"로 통신한다 (https://git-scm.com/docs/git-fsmonitor--daemon).

**구조.**
- IPC: simple-ipc. Windows는 named pipe, 그 외는 Unix domain socket. 서버는 스레드 풀로 여러 클라이언트를 동시에 받는다. 요청 1개, 응답 1개, 끝에 flush 패킷(pkt-line)이고 "stateless HTTP REST request와 개념적으로 유사"하다 (https://git-scm.com/docs/api-simple-ipc). 같은 문서가 git의 `sub-process.c` 방식(LFS 필터처럼 포어그라운드 프로세스가 띄우고 stdin/stdout으로 그 프로세스만 서비스하다 같이 종료)과 구분해 둔다.
- 수명: `git config core.fsmonitor true`이면 `git status` 같은 명령이 필요할 때 데몬을 자동 시작한다. `start`/`run`/`stop`/`status` 서브커맨드가 있다 (https://git-scm.com/docs/git-fsmonitor--daemon). 유휴 종료 정책은 simple-ipc 문서상 애플리케이션 몫이며, 이 문서에서는 유휴 종료 여부를 확인하지 못했다(미확인).
- 캐시 무효화: GitHub 블로그에 따르면 토큰은 데몬 PID와 파일시스템 동기화 ID를 담는 불투명 값이다. 이벤트를 놓치면 데몬이 "declare bankruptcy"하고 "전부 바뀌었다"고 응답한다 (https://github.blog/2022-06-29-improve-git-monorepo-performance-with-a-file-system-monitor/ , 실제 본문은 https://blog.github.com/engineering/infrastructure/improve-git-monorepo-performance-with-a-file-system-monitor/ 로 리다이렉트).
- 백엔드: 소스에 `fsm-listen-win32.c`(Windows는 `ReadDirectoryChangesW`), `fsm-listen-darwin.c`, `fsm-listen-linux.c`가 있다 (https://github.com/git/git/tree/master/compat/fsmonitor). Linux 구현은 2.55.0 릴리스 노트의 "The fsmonitor daemon has been implemented for Linux" (https://github.com/git/git/blob/master/Documentation/RelNotes/2.55.0.adoc). 블로그는 도입 시점을 2.37.0, 플랫폼을 macOS/Windows로 적었다.

**어떤 비용을 없애는가.** 파일 I/O만. `git.exe` 프로세스 생성은 그대로다. 오히려 명령마다 git이 데몬에 named pipe로 접속하는 IPC가 추가된다.

**공개 수치(출처·조건).** GitHub 블로그, `git status`, 깨끗한 작업트리, OS는 대부분 미표기(preload 수치만 "4코어 Windows 노트북"):

| 작업트리 | FSMonitor 없음(preload) | FSMonitor + untracked cache |
|---|---|---|
| Chromium(약 40만 파일) | 17.6 s | 0.827 s |
| 합성 100만 파일 | 41.1 s | 0.590 s |
| 합성 200만 파일 | 85.1 s | 0.750 s |

데몬 질의 자체는 0.002~0.017 s. 글 안에 표 사이 불일치(0.519 s와 0.83 s)가 있어 일부 수치는 신뢰도가 낮다. Watchman 대 내장 데몬 비교 수치는 없다.

**Windows 지원과 한계.**
- 네트워크 마운트 저장소는 기본 거부(`fsmonitor.allowRemote`로 해제, 실험적). 서브모듈은 모른다. Unix socket은 NTFS/FAT32/네트워크 FS에서 불가해서 소켓 위치(`fsmonitor.socketDir`) 설정이 필요할 수 있다 (같은 문서).
- 이 문서(`git-fsmonitor--daemon`)는 안티바이러스와의 상호작용을 다루지 않는다. 안티바이러스 하에서의 측정치는 확인하지 못했다(미확인).
- 자동 시작이 부작용을 낳은 사례: jj가 `core.fsmonitor=true`인 환경에서 `git fetch --git-dir ...`가 데몬 자동 시작 때문에 macOS에서 무한 대기하는 문제를 만났다 (https://github.com/jj-vcs/jj/issues/6440 , jj CHANGELOG "Work around a git issue that could cause subprocess operations to hang if the core.fsmonitor gitconfig is set", https://github.com/jj-vcs/jj/blob/main/CHANGELOG.md). 이슈 댓글의 추정은 "데몬이 완전히 분리되지 않았거나 stdio fd를 상속"이다(원인 확정은 안 됨).
- 캐시 무효화 버그가 지금도 고쳐지고 있다: 2.98 릴리스 노트는 "FSMonitor trivial response를 받으면 untracked cache를 파일시스템과 대조하도록 index writer를 고쳤다. 그렇지 않으면 `git add` 같은 명령이 새 토큰을 저장하면서 낡은 untracked cache 항목을 남길 수 있다"고 적는다 (https://github.com/git/git/blob/master/Documentation/RelNotes/2.98.0.adoc).

**성숙도·활동성.** git/git 마지막 푸시 2026-12-09 (https://github.com/git/git). 내장 기능이라 별도 릴리스가 없고 git 버전에 묶인다.

**우리에게 주는 교훈.**
1. git 스스로가 "상주 데몬 + 단순 요청/응답 IPC + named pipe"를 이미 만들었고, 토큰 기반 "모르면 전부 바뀐 것으로 간주"(fail-safe)가 핵심 설계다. 우리 데몬의 캐시 무효화도 같은 원칙을 써야 한다.
2. 이 구조는 git.exe 생성 비용을 못 없앤다. 프로세스 생성이 1초라면 fsmonitor만으로는 한계가 명확하다(추정). 이 점이 "얇은 클라이언트가 git 자체를 대신하는" 우리 후보와의 근본 차이다.
3. 자동 시작 데몬은 부모 프로세스 stdio 상속으로 부모를 멈추게 할 수 있다(jj 사례). 데몬 분리 시 핸들 상속 차단이 필수다.

### B. `core.untrackedCache`

- 무엇: 디렉터리 mtime을 기록해 mtime이 안 바뀐 디렉터리의 읽기와 stat을 생략한다. 전제는 "OS와 파일시스템이 디렉터리 안 파일의 추가/수정/삭제 때 디렉터리 `st_mtime`을 바꾼다"이고, `--test-untracked-cache`로 검증하라고 한다 (https://git-scm.com/docs/git-update-index).
- 구조: 인덱스 확장으로 untracked 검색 결과를 저장 (GitHub 블로그 위 URL). FSMonitor가 없으면 캐시 검증에 디렉터리 `lstat()`이 여전히 든다. FSMonitor와 같이 쓰면 이를 회피한다.
- 수치: 같은 블로그에서 untracked cache 단독 약 2배, FSMonitor와 결합 시 약 10배라고 주장. Chromium 기준 untracked 구간 5.1 s에서 2.3 s로(블로그 표).
- **Windows 함정(중요):** Scalar 소스에는 이렇게 적혀 있다. "Scalar's Functional Tests demonstrated that the untracked cache feature is unreliable on Windows ... freshly created files seem not to update the directory's `lastModified` time immediately ... we disable this very useful feature on Windows." (https://github.com/git/git/blob/master/scalar.c). git 문서의 Scalar 항목도 Windows에서 `core.untrackedCache=false`라고 적는다 (https://git-scm.com/docs/scalar).
- 교훈: mtime 기반 캐시는 Windows에서 신뢰 불가라는 Microsoft 자체의 기능 테스트 결론이 있다. 우리 캐시는 mtime에 의존하지 말고 변경 통지(ReadDirectoryChangesW)나 매번 재검증을 써야 한다. 또한 Windows 보안 프로그램이 mtime 갱신 시점에 영향을 주는지는 확인하지 못했다(미확인).

### C. Scalar와 microsoft/git

- 무엇: git 설정을 대형 저장소에 맞게 일괄 적용하고 백그라운드 `git maintenance`를 등록하는 도구. 부분 클론, 스파스 체크아웃, 파일시스템 모니터, commit-graph, multi-pack-index, incremental repack, 백그라운드 prefetch를 묶는다 (https://github.com/microsoft/scalar README, https://git-scm.com/docs/scalar).
- 구조: `scalar.c`가 `core.fsmonitor=true`를 지원 플랫폼에서 설정하고(`have_fsmonitor_support()`) `git fsmonitor--daemon start`를 직접 호출한다. 이밖에 `index.version=4`, `index.threads=true`, `status.aheadBehind=false`, `core.untrackedCache`(비 Windows만 true), `gc.auto=0` 등 (https://github.com/git/git/blob/master/scalar.c).
- 즉 Scalar는 새 데몬이 아니라 "설정 프리셋 + 기존 데몬 기동기"다. `microsoft/scalar` 저장소는 "Scalar has moved!"로 README를 바꾸고 `microsoft/git`로 옮겼다고 밝히며, 마지막 릴리스는 v21.03.185.1(2021-03-24)이다 (https://github.com/microsoft/scalar).
- `microsoft/git`: 2026-12-09에 `v2.98.0-rc0.vfs.0.2`(pre-release), 2026-11-30에 `v2.56.1.vfs.0.3`(pre-release 표시), 마지막 정식(non-prerelease) 표시 릴리스는 `v2.56.1.vfs.0.1`(2026-11-11) (https://github.com/microsoft/git/releases). 활동성 높음.
- 수치: Scalar 자체 성능 수치는 이번 조사에서 확인하지 못했다(미확인).
- 교훈: (1) Windows 우선 대형 저장소 팀이 택한 답이 "프로세스를 없앤다"가 아니라 "git이 하는 일을 줄이는 설정 + 백그라운드 유지보수"였다. 우리의 "git 설정 튜닝" 후보는 이 프리셋을 A/B의 기준선으로 삼을 수 있다(`scalar run config` 또는 위 키들). (2) 설정 중 `status.aheadBehind=false`, `index.version=4`, `index.threads` 등은 프로세스 시작 비용과 무관한 계산 비용 절감이라 별도 효과를 분리해 측정해야 한다.

### D. VFS for Git (microsoft/git)

- 무엇: 파일시스템 밑단을 가상화해 필요한 객체만 받고, git이 보는 파일 집합을 제한한다. README: "for new deployments, we strongly recommend you consider Scalar instead of VFS for Git" (https://github.com/microsoft/VFSForGit).
- 구조: Windows는 ProjFS(프로젝티드 파일시스템). 2017년에는 GVFlt 필터 드라이버였다 (https://devblogs.microsoft.com/bharry/the-largest-git-repo-on-the-planet/). FAQ는 macOS 버전이 KAUTH 커널 확장 폐기로 막혔다고 설명하고, 투자의 중심이 Scalar로 옮겨갔으며 VFS for Git은 필요가 있는 한 지원한다고 한다 (https://github.com/microsoft/VFSForGit/blob/master/docs/faq.md).
- 활동성: 마지막 릴리스 v2.0.26281.1(2026-10-08), 푸시 2026-12-08, 스타 6150 (https://github.com/microsoft/VFSForGit , gh api).
- 수치(2017, Windows 코드베이스 약 350만 파일, 약 300GB): clone 80퍼센타일 127초(Redmond), status는 "O(modified)" 개선 후 "almost 5X faster"이나 목표인 1초 미만은 미달. 표 본체는 이미지라서 확인 못함 (위 devblogs 글).
- 교훈: 파일시스템 필터를 얹는 방식은 대형 저장소에는 맞지만 도입·운영 비용이 크고, 사내 보안 프로그램이 이미 파일 필터를 쌓은 PC에서는 ProjFS가 어떻게 상호작용할지 미확인이다. 우리 프로젝트가 가정하는 "작은~중간 저장소"에는 과하다(추정).

### E. Watchman과 fsmonitor hook

- 무엇: Meta의 범용 파일 감시 서비스. git에는 `core.fsmonitor`에 hook을 지정해 연결한다 (https://git-scm.com/docs/githooks). 저장소는 `facebook/watchman`에서 `meta/watchman`으로 옮겨졌고(API 리다이렉트), 릴리스는 `v2026.12.07.00`(2026-12-07)처럼 주간 단위, Windows zip 에셋 포함 (https://github.com/meta/watchman/releases). 문서상 Windows 10 이상 지원, Windows 7은 커뮤니티 패치 (https://meta.github.io/watchman/docs/install).
- hook 프로토콜: v1은 시간(ns) 기반, v2는 토큰(watchman의 clock id) 기반이며 "논리는 포괄적이어야 하고 놓치면 안 된다". 실패 시 git은 전체 검증으로 되돌아간다 (https://git-scm.com/docs/githooks). GitHub 블로그는 v1이 경합 조건이 있어 쓰지 말라고 한다.
- **프로세스 비용 관점(추정):** 샘플 hook은 Perl 스크립트이고 `watchman clock`을 `qx//`로, `watchman -j --no-pretty`를 `open2`로 띄운다 (https://github.com/git/git/blob/master/templates/hooks/fsmonitor-watchman.sample). 따라서 git 명령 1회당 hook 인터프리터와 watchman 클라이언트 프로세스가 추가로 생긴다. 프로세스 1개가 1초인 환경이라면 hook 방식은 이득보다 손해일 가능성이 크다. 내장 데몬이 hook 대신 IPC를 만든 이유와 일치한다(블로그, 위 URL).
- 정합성 위험: Watchman 문서는 macOS에서 질의 동기화가 신뢰할 수 없고, 쿠키 파일 방식이 inotify에서도 커널 보장이 불확실하며, Linux 5.3 inotify 회귀로 낡은 데이터를 본 적이 있다고 직접 적는다. `watchmanctl audit`로 스캔과 비교해 발산을 찾는다 (https://github.com/meta/watchman/blob/main/watchman/docs/sync.md). 
- 부작용 사례: Watchman은 질의마다 `.git` 안에 쿠키 파일을 만든다. VS Code는 이 쿠키 이벤트가 `.git` 변경 감시를 계속 깨워서 일부러 필터링한다 (https://github.com/microsoft/vscode/blob/main/extensions/git/src/repository.ts 의 `DotGitWatcher`, "watchman fsmonitor hook ... cookie files" 주석).
- 수치: Watchman 대 내장 데몬 비교 수치 없음(GitHub 블로그가 명시). 
- 교훈: "범용 감시 서비스 + 얇은 hook"은 이미 있지만 Windows 사내 PC에서는 hook이 프로세스를 늘린다. 쓸 만한 것은 데몬 쪽 설계(토큰, 쿠키 동기화, 발산 감사 도구)이고, 우리 데몬도 `audit` 같은 자가검증 명령을 갖는 편이 좋다.

### F. `gix-fsmonitor` / `gix-fsmonitor-daemon` (gitoxide 내부, 이번 조사의 새 발견)

- 무엇: Git의 hook v2와 simple-ipc 네이티브 프로토콜을 모두 말하는 독립 Rust 데몬(`gix-fsmonitor` 바이너리)과 임베드용 서버/클라이언트 라이브러리 (https://github.com/GitoxideLabs/gitoxide/blob/main/gix-fsmonitor-daemon/README.md , https://github.com/GitoxideLabs/gitoxide/blob/main/crate-status.md).
- 구조: Unix socket과 Windows named pipe 둘 다, Windows는 `ReadDirectoryChangesW` 기반 소유 백엔드, "bounded multi-client token history, recovery", 링크드 워크트리별 독립 감시. README는 "git이 준비 시간 초과 시 정체불명 데몬을 남기는 것과 달리, 시작 실패 시 자식을 kill하고 회수한다"고 적고, IPC 처리는 단일 스레드, 원격 작업트리는 `fsmonitor.allowRemote` 없이는 거부한다.
- 성숙도: crates.io `gix-fsmonitor` 0.1.0(2026-11-22 게시, crates.io API). `gix-fsmonitor-daemon` 크레이트는 crates.io에 아직 없다(API "does not exist"). 최근 커밋 2026-12-02 (`gh api` 커밋 목록). crate-status는 "Windows runtime validation (cross-compilation only)", "Windows delivery synchronization"은 미체크로 표기한다. 즉 Windows에서의 실행 검증은 아직 이뤄지지 않았다.
- 같은 crate-status에서 `gix-hook`(hook 탐색·실행)과 fsmonitor/untracked-cache 소비(big-repo accelerators)도 전부 미체크다. 이는 사용자가 이미 아는 "라이브러리 commit은 hook이 안 돈다"가 gix에서 아직 현재형이라는 뜻이다.
- 수치: 성능 수치 미확인(README에 없음).
- 교훈: 우리 프로젝트와 같은 기술 스택(Rust, Windows named pipe)에서 "git 호환 프로토콜을 말하는 데몬"을 구현하려는 동료 시도가 이미 있다. 그대로 가져다 쓰기보다 설계 체크리스트(경계 있는 이벤트 큐, 감시 손실 시 전체 재검증, 다중 클라이언트 토큰, 감시 수명과 IPC 엔드포인트 분리)로 참고할 가치가 크다. 단, 신규(0.1.0)이고 Windows 실측이 없으므로 의존성으로 삼기엔 이르다.

### G. Mercurial `chg`, command server, `rhg`

**무엇.** `hg`는 Python 인터프리터 시작과 모듈 로딩이 느리다. Mercurial 위키 OxidationPlan: 시작과 모듈 로딩이 "several dozen milliseconds", 확장이 많으면 "well over 100ms", 테스트 하네스 실행 시간의 10-18%가 인터프리터 시작이며 "git은 10ms 미만" (https://wiki.mercurial-scm.org/OxidationPlan). 그래서 command server와 얇은 C 클라이언트 `chg`가 나왔다 — 프로세스 시작 비용 회피의 고전 선례다.

**구조(7.2.6 소스 기준).**
- command server(pipe 모드 또는 `--address` Unix 소켓 모드, 소켓 모드는 연결마다 fork, Unix 전용): 채널 `o/e/r/d/I/L`과 `runcommand` 프로토콜 (https://wiki.mercurial-scm.org/CommandServer).
- `chg`는 이 서버를 확장한다. 명령: `attachio`(클라이언트의 stdio fd를 `sendmsg()`로 넘김), `chdir`, `setenv`(os.environ 통째로 교체), `setumask2`, `validate`(설정 다시 읽어 서버가 최신인지 확인). 설정 `[chgserver] idletimeout = 3600`(초)과 `skiphash` (https://files.pythonhosted.org/packages/source/m/mercurial/mercurial-7.2.6.tar.gz 안의 `mercurial/chgserver.py`).
- 무효화는 두 갈래다(같은 `chgserver.py`). (a) `confighash`: `alias`, `extensions`, `merge-tools` 등 민감 설정 섹션과 환경 변수의 해시. 해시가 다르면 서버가 그 클라이언트를 받지 않고 새 서버로 리다이렉트하되, 사용자가 서로 다른 설정을 동시에 쓸 수 있으므로 기존 서버를 종료시키지는 않는다. (b) `mtimehash`: 확장 모듈, `__version__.py`, Python 바이너리의 크기+mtime(`os.stat`) 해시. 이 값이 바뀌면 서버는 즉시 "낡음"으로 보고 서비스를 중단한다. 주석이 "내용을 읽지 않으므로 100% 신뢰할 수 없다"고 인정한다. 설정 파일은 자동 재로딩(`contrib/chg/README`).
- 환경 한계: README는 "일부 환경 변수는 서버 생성 후 바꿀 수 없다"고 적는다. command server 위키의 알려진 문제에는 `--config`로 확장 로드/언로드 불가, 별칭이 영구 적용, 서버가 hgrc 변경을 모름, 확장이 아무 데나 출력하면 채널 스트림이 깨짐이 있다.
- 클라이언트: `contrib/chg`는 C, `rust/chg`는 Rust 이식본이다 (sdist 내 파일 목록. 이식 계획은 https://wiki.mercurial-scm.org/ChgPortingPlan).
- `rhg`: Python 없이 Rust만으로 `hg` 일부 명령을 처리하고, 설정(`rhg.on-unsupported = fallback`)에 따라 미지원 명령은 Python `hg`로 넘기는 "네이티브 빠른 경로 + 폴백" 클라이언트. README는 일부 설정 무시, 페이저 미구현, 오류 메시지 차이 같은 "rough edges"를 경고하지만 "수년간 프로덕션에서 성공적으로 사용"되었다고 한다 (`rust/rhg/README.md`, 같은 sdist).

**없애는 비용.** 프로세스 내부 시작 비용(Python 인터프리터와 import). 프로세스 생성 자체는 남는다: `chg`도 프로세스 1개는 띄운다.

**Windows.** `contrib/chg/README`: "A fast client for Mercurial command server running on Unix." OxidationPlan은 Windows 프로세스 생성이 POSIX의 약 10배 비싸다고 적는다. 즉 chg의 서버 모델은 Windows로 이식되지 않았다(작성 시점 기준 README 문장 외 Windows 이식 증거는 확인 못함).

**공개 수치.** 2011년 제안 메일(작성자 Yuya Nishihara): "about 50-100msec on each command exection(원문 오탈자)", `LANG=C`에서 `hg stat` 0.155 s 대 `chg stat` 0.090 s, `ja_JP.utf-8`에서 0.195 s 대 0.105 s. 한 대의 개인 머신 단일 예시 (https://lists.mercurial-scm.org/pipermail/mercurial/2011-December/041265.html).

**성숙도·활동성.** Mercurial 7.2.6이 2026-12-03 PyPI 게시 (https://pypi.org/project/mercurial/ , PyPI JSON API). chg는 "contrib" 위치다. 위키 CHg 페이지는 2023-02 마지막 편집된 아카이브다.

**Sapling 쪽 메모(추정 수준).** `facebook/sapling` 현재 트리에는 `chg`라는 이름이 든 경로가 없고 `commandserver.py`와 Rust `eden/scm/exec/hgmain`이 있다 (`gh api repos/facebook/sapling/git/trees/HEAD?recursive=1`). 이것만으로 "chg 제거"를 단정할 수 없다(미확인). 다만 Mercurial 계열이 "상주 서버로 Python 시작을 숨긴다"에서 "네이티브 바이너리로 시작 비용 자체를 줄인다"로 이동하는 흐름은 OxidationPlan으로 확인된다.

**교훈.**
1. 선례 중 "프로세스 시작 비용 회피"를 목적으로 가장 오래·널리 쓰인 구조. 핵심 설계 4가지가 우리에게 그대로 적용된다: (a) 얇은 클라이언트가 cwd, env, 터미널 fd를 서버에 넘긴다, (b) 서버 재사용 조건을 설정·환경 해시로 판정하고 서버 자신의 바이너리/확장 변경은 stat 기반 해시로 감지해 스스로 물러난다(그리고 이 stat 기반 감지가 불완전하다는 점을 코드가 인정한다), (c) 유휴 타임아웃(3600초), (d) 서버가 모르는 환경 변화는 무효화 대신 클라이언트가 전달한다.
2. 호환성의 구멍(확장 로드 불가, 출력 오염, hgrc 변경 미감지)은 "상주 프로세스가 원래 CLI와 100% 같지 않다"는 비용을 보여준다. git에서는 hook, 환경 변수(`GIT_*`), 자격증명 helper, 터미널 프롬프트가 같은 구멍이다.
3. 이 모델은 Unix의 fd 전달(`sendmsg`)에 기대고 있어 Windows로 직접 옮길 수 없다. 우리는 Windows에서 stdio를 named pipe 바이트 스트림으로 중계해야 한다.
4. 비-상주 대안 `rhg` 패턴(작은 네이티브 exe가 흔한 명령만 처리하고 나머지는 진짜 CLI로 폴백)은 우리 "프로세스 없는 클라이언트/라이브러리 내장" 후보와 구조가 같고, 폴백 비용(내장 경로가 못 하는 명령은 원래 비용을 다 낸다)을 보여준다.

### H. Sapling과 EdenFS

- 무엇: Meta의 VCS. 서버/가상 파일시스템과 함께 쓰면 "수천만 파일·커밋·브랜치"로 확장된다고 주장한다. Git 저장소는 `.git` 모드와 `.sl` 모드로 쓴다 (https://sapling-scm.com/docs/introduction/ , https://sapling-scm.com/docs/git/git_support_modes).
- EdenFS 구조: 가상 파일시스템. Linux는 FUSE, macOS는 NFSv3, Windows는 Microsoft ProjFS. status와 checkout을 빠르게 하고 Watchman으로 변경 통지를 전달한다 (https://github.com/facebook/sapling/blob/main/eden/fs/docs/Overview.md).
- Windows 특이사항: ProjFS의 파일 변경 통지가 비동기라서, 종료 중 변경을 놓칠 수 있고 종료 중 파일이 수정될 수 있어 시작 시 FSCK가 Windows에서는 선택이 아니라 필수다. FSCK는 "느리고 부정확하다"는 역사가 있어 2022년 여름에 재작성했다 (https://github.com/facebook/sapling/blob/main/eden/fs/docs/WindowsFsck.md). Windows 대안 검토도 공개되어 있다: WinFSP가 유망하고, Microsoft NFS 클라이언트는 2023년 조사에서 파일 핸들을 모두 닫으면 데이터를 캐시하지 않아 PrjFS보다 느렸다 (https://github.com/facebook/sapling/blob/main/eden/fs/docs/Windows.md).
- Git 연동: `.git` 모드에서 `sl goto`는 "runs git checkout under the hood"이고 clone/push/pull도 git을 쓴다고 문서가 적는다. 즉 Sapling도 git 호환은 git CLI에 위임한다. LFS, 서브모듈은 부분 지원이다 (위 두 sapling-scm 문서).
- Sapling 클라이언트의 status는 Watchman 기반 `watchmanfs.rs`를 쓴다 (`eden/scm/lib/workingcopy/src/filesystem/watchmanfs/`, gh api 트리 확인).
- 수치: 공개 벤치마크는 확인 못함(미확인). EdenFS 문서에는 `stats` 디렉터리가 있으나 읽지 않았다.
- 활동성: Sapling 최신 릴리스 `0.2.20261103-145137+6282ac56`(2026-11-04), 푸시 2026-12-09 (https://github.com/facebook/sapling).
- 교훈: (1) 가상 파일시스템은 가장 강력하지만 Windows에서 비동기 통지 → 시작 시 전체 검증이라는 비용이 따라온다. (2) 변경 통지에 의존하는 모든 설계는 "데몬이 꺼져 있던 동안의 변경"을 반드시 따로 처리해야 한다(Eden FSCK, git fsmonitor 토큰, Watchman fresh instance). 우리 데몬이 재시작될 때마다 전체 검증 경로가 필요하다.

### I. GitLab Gitaly

- 무엇: GitLab의 Git 저장소 접근 서비스(gRPC). 모든 git 접근이 Gitaly를 통한다. 프로젝트 마지막 활동 2026-12-09, 최근 태그 `v19.6.3` 등 2026-12-08 (GitLab API `gitlab-org/gitaly`, https://gitlab.com/gitlab-org/gitaly).
- 구조(핵심: 장수 `git cat-file` 재사용, 현재 소스 기준): `internal/git/catfile/cache.go`
  - 캐시 TTL 10초(`defaultBatchfileTTL`), 만료 점검 1초, 최대 100 엔트리, 저장소(key)당 최대 4프로세스.
  - key = (시간 버킷 sessionID(5분 반올림), 저장소 경로, objdir, altdir, MVCC manifest). 환경 변수는 key에 없어서 "캐시된 프로세스가 바뀐 플래그를 한동안 유지할 수 있다"고 코드 주석이 인정한다.
  - 낡음 처리: ref/객체 변경을 감지하지 않는다. 대신 TTL, 시간 버킷, MVCC 스냅샷 매니페스트(MVCC 저장소는 매니페스트가 "pins the view"), dirty/closed 프로세스 폐기.
  - 동시성: 목록은 mutex 하나, 체크아웃은 가장 새 프로세스부터, 반납 시 만료 갱신, 퇴출된 프로세스 `close()`는 락 밖에서(wedge되면 무한 대기 가능하다는 경고 주석).
  - 캐시 가능 조건: sessionID가 있어야 하고, MVCC 백엔드에서는 읽기 전용 RPC만 캐시한다(주석 "we only cache processes for read-only RPCs"). 캐시 불가능하면 요청 종료 때 프로세스를 바로 닫는다. 중간에 읽기를 멈추면 `MaxDrainSize`=16MiB까지 비워서 재사용한다. "이 크기 객체를 drain하는 것이 새 프로세스를 띄우는 것보다 빠르다"는 주석이 있다.
  - (위: https://gitlab.com/gitlab-org/gitaly/-/blob/master/internal/git/catfile/cache.go)
  - 객체 읽기는 "long-lived `git cat-file --batch-command` process such that we do not have to spawn a new process for each object" (https://gitlab.com/gitlab-org/gitaly/-/blob/master/internal/git/catfile/object_reader.go). 과거 이슈는 캐시 엔트리마다 `--batch`와 `--batch-check` 2개를 띄우는 문제(https://gitlab.com/gitlab-org/gitaly/-/issues/3763)였고, git 2.36의 `--batch-command` 도입이 이를 1개로 줄일 계기로 거론됐다(검색 결과 요약). 현재 코드는 1개를 쓴다.
- 역사: cat-file 캐시는 NFS에서 Rugged(in-process libgit2)가 저장소 일부를 메모리에 유지하던 동작을 대체하려고 도입. GitLab 11.11에 기능 플래그로 나왔고 12.1에서 기본 활성화(검색 결과 요약 + 에픽 https://gitlab.com/groups/gitlab-org/-/epics/1190 의 "Caching/process pooling cat-file" 항목: 11.11, 완료).
- **in-process 라이브러리를 버린 이력(중요):** (a) go-git 기반 FindCommit을 시도했다가 "didn't perform as we'd hoped"로 기능 플래그째 제거(MR 764, 2018-06, https://gitlab.com/gitlab-org/gitaly/-/merge_requests/764). (b) libgit2(git2go)는 병합 등 메모리 내 연산에 써 왔으나 "mainline git이 libgit2보다 기능이 빠르다"(SHA-256, partial clone, split index, reftable 미지원)를 이유로 에픽을 열어 제거했다. 에픽은 libgit2의 장점으로 "일부 메모리 내 연산이 더 빠르고 연산마다 새 git 프로세스를 띄우지 않아도 된다"를 인정했다 (https://gitlab.com/groups/gitlab-org/-/epics/9092 , https://gitlab.com/gitlab-org/gitaly/-/issues/3314). 마지막 단계 MR "Drop gitaly-git2go command and its infrastructure"는 2023-09-01에 열림, 병합 시점은 페이지에서 확인 못함(https://gitlab.com/gitlab-org/gitaly/-/merge_requests/6317).
- Windows: 서버 제품이라 해당 없음(Linux 중심). Windows 수치 없음.
- 공개 수치: cache.go 주석 외에 정량 수치는 확인하지 못했다(2019 블로그 본문 미열람, 미확인).
- 교훈: 이 항목이 우리 후보 "장수 `git --batch` 프로세스 재사용"의 가장 직접적인 선례다.
  1. 읽기 전용 질의(cat-file)만 풀링하고 변경 연산은 풀링하지 않는다.
  2. 낡음 문제를 "감지"하지 않고 "수명(TTL 10초)과 스냅샷 격리"로 푼다. 우리도 TTL을 짧게 하거나 ref 해시를 key에 넣어야 한다.
  3. 프로세스 수 상한(저장소당 4개), 퇴출 시 wedge 방지, 부분 소비한 스트림의 drain 규칙.
  4. 대규모 서비스가 라이브러리 내장(Rugged, go-git, libgit2)에서 CLI + 프로세스 재사용으로 돌아왔다는 반대 방향 이력.
  5. 한계: Gitaly는 "프로세스 생성 + NFS I/O" 문제를 풀었고 hook 문제는 별도 서비스(hook 실행 경로)로 풀었다. 클라이언트 PC의 commit/status 명령 대체와는 목적이 다르다.

### J. romkatv/gitstatus (`gitstatusd`)

- 무엇: zsh/bash 프롬프트용 상주 status 데몬(C++). 패치한 libgit2 fork를 쓰고 멀티스레드 스캔, 디렉터리별 메모리 내 상태 유지. 출력은 `git status`와 같은 데이터지만 형식이 다르고 드롭인 대체가 아니다 (https://github.com/romkatv/gitstatus).
- 구조: 셸 바인딩이 `gitstatusd`를 백그라운드로 띄우고 stdin/stdout 파이프로 통신한다. 요청에는 ID와 디렉터리가 있고, 필드 구분자 0x1F, 레코드 구분자 0x1E 프로토콜이다 (README, 2026-11-08 커밋 메시지 https://github.com/romkatv/gitstatus/commits/master 가 이 구분자를 설명).
- 수명 관리: `-p/--parent-pid`(요청이 1초 없을 때 부모 PID에 signal 0을 보내 실패하면 종료), `-l/--lock-fd`(fd 잠금이 풀리면 종료), `-r/--repo-ttl-seconds`(기본 3600초, 사용 안 한 저장소는 닫아 메모리·fd를 반납, 닫힌 저장소의 다음 요청은 "much slower") (https://github.com/romkatv/gitstatus/blob/master/src/options.cc). 스레드 수 기본 1, 문서상 "경험적으로 vCPU의 2배가 최대 성능".
- 캐시 무효화: README는 디렉터리별 "untracked cache 유사" 메모리 내 상태를 유지해 변경 없는 디렉터리 재열거를 건너뛴다고 설명한다. 파일 변경 통지(inotify 등)를 쓰는지, 요청마다 stat으로 재검증하는지는 README에 없고 소스도 확인하지 않았다(미확인). 응답을 일부러 불완전하게 한다: 변경 개수를 `--max-num-*`로 상한(기본 1)해 조기 종료하고, 인덱스가 크면(`--dirty-max-index-size`) 아예 계산을 포기한다.
- 없애는 비용: P(프롬프트마다 git 프로세스 생성), I(멀티스레드와 `fstatat`/`openat`), C(libgit2보다 효율적인 자료구조).
- 수치(README): Intel i9-7900X, Ubuntu 18.04, ext4/M.2 SSD, 깨끗한 chromium(약 30만 파일, 2.5만 디렉터리). `status` 콜드/핫: gitstatus 291/30.9 ms, git(untracked cache on, fsmonitor off) 876/295 ms, libgit2 예제 `lg2` 1730/1310 ms. `describe`는 4.04/0.0345 ms 대 18.0/14.5 ms 대 185/45.2 ms. 작성자는 git 핫 실행값이 295~730ms로 크게 흔들려 최저값을 표에 썼다고 적는다. "깨끗한 저장소" 조건이라 dirty 단축 경로가 안 걸린다.
- Windows: 지원 플랫폼 목록에 Linux, macOS, FreeBSD, Android, WSL, Cygwin, MSYS2가 있고 네이티브 Windows는 없다 (README).
- 성숙도·활동성: 최신 릴리스 v1.5.5(2024-03-30), 그러나 2026-11-08에도 커밋이 있다. README는 "VERY LIMITED SUPPORT", 신규 기능 없음, 대부분 버그 수정 안 함이라고 경고. 라이선스 GPL-3.0.
- 교훈: (1) 프롬프트용 상주 status 데몬은 실제로 10배 빠르지만 libgit2 fork와 git 비호환 출력이라는 대가를 치렀고, 개발자는 이 비용 때문에 유지보수를 최소화했다. (2) "부모 PID 생존 확인 + 저장소별 TTL + 고정 프로토콜" 수명 관리는 그대로 가져올 만하다. (3) Windows 네이티브가 없다는 점 자체가 공백이다. (4) 구분자 바이트가 경로에 들어간 프로토콜 주입 버그(2026-11-08 수정)는 우리 IPC 프레이밍도 길이 접두어를 쓰는 편이 안전하다는 근거다.

### K. jj, GitButler, gitui, lazygit, GitHub Desktop(dugite), VS Code: git CLI와 라이브러리 분담

| 도구 | 로컬 읽기/쓰기 | 원격(fetch/push), hook, 기타 | 근거 |
|---|---|---|---|
| Jujutsu (jj) v0.48.0 (2026-12-03) | in-process: gix 0.90.0 (`Cargo.toml`). libgit2 경로는 0.30에서 제거됨 | fetch/push/clone은 `git` 서브프로세스. `git.executable-path` 설정. 문서: "Hooks: No."(지원 안 함), LFS·.gitattributes 미지원. colocated 저장소는 명령마다 import/export하며 ref가 많으면 느려짐 | https://github.com/jj-vcs/jj , CHANGELOG("The old libgit2 code path for fetches and pushes has been removed"), http://docs.jj-vcs.dev/latest/git-compatibility/ |
| GitButler 0.23.5 (2026-11-20) | in-process: gix 0.91.0 + git2 0.21.0 | hook은 직접 구현: `git2-hooks` 크레이트(pre-commit 등)와, post-checkout은 `git hook run`(git ≥ 2.36 필요, 낮으면 조용히 건너뜀) 서브프로세스. 자격증명용 askpass 소켓 서버(Windows 전용 구현 포함) | https://github.com/gitbutlerapp/gitbutler (`Cargo.toml`, `crates/but-core/src/hooks.rs`, `crates/gitbutler-repo/src/hooks.rs`, `crates/gitbutler-git/src/executor/`) |
| gitui v0.28.1 (2026-03-24, 최근 커밋 2026-10-06) | in-process: git2 0.21 + gix 0.84 | hook(pre-commit, commit-msg, post-commit, prepare-commit-msg)을 `git2-hooks` 크레이트로 자체 구현. 알려진 한계: git-lfs 없음, sparse 저장소 미지원, https `credential.helper`는 명시 설정 필요. Linux 커널 저장소(90만+ 커밋) 파싱 24초 대 lazygit 57초 대 tig 4분 20초(작성자 RustBerlin 발표, 조건 미상세) | https://github.com/gitui-org/gitui , `asyncgit/Cargo.toml` |
| lazygit v0.67.0 (2026-12-02) | 전부 git CLI. `go.mod`에 go-git·libgit2 의존성이 없다 | `oscommands` 패키지가 외부 프로세스 실행 | https://github.com/jesseduffield/lazygit/blob/master/go.mod , `docs/dev/Codebase_Guide.md` |
| GitHub Desktop 3.7.2 (2026-12-04) / dugite v3.3.3 (2026-11-10) | 전부 git CLI. dugite는 "same command line interface that core Git offers"로 git 바이너리를 동봉하는 Node 바인딩 | status는 `--no-optional-locks status ...` 형태로 호출 | https://github.com/desktop/dugite , https://github.com/desktop/desktop/blob/development/app/src/lib/git/status.ts |
| VS Code 1.150.0 (2026-12-09) 내장 git 확장 | 전부 git CLI. 명령마다 `cp.spawn`. status는 `GIT_OPTIONAL_LOCKS=0`과 `-uall`/`-uno`. 파일 감시로 `.git` 변화를 감지해 갱신을 스로틀 | 장수 git 프로세스는 이 파일에서 확인되지 않음(`cat-file -s`를 매번 exec). Watchman 쿠키 이벤트를 걸러냄 | https://github.com/microsoft/vscode/blob/main/extensions/git/src/git.ts , `repository.ts` |

**교훈.**
- 점유율이 큰 도구(VS Code, GitHub Desktop, lazygit)는 모두 "명령마다 git 프로세스 spawn"을 그대로 쓰고 있다. 즉 상주 데몬이나 장수 프로세스를 쓰는 주류 GUI/IDE 선례를 이번 조사에서 찾지 못했다(미확인이 아니라 코드로 확인한 부재: VS Code `git.ts`의 `spawn` 호출 지점, lazygit `go.mod`).
- 라이브러리를 쓰는 도구(jj, GitButler, gitui)는 예외 없이 hook을 직접 재구현하거나 포기했고(jj "No", GitButler/gitui는 `git2-hooks` 또는 `git hook run`), 원격 통신은 안정성 때문에 CLI로 돌아갔다(jj는 libgit2 SSH 한계로 서브프로세스 기본 → libgit2 경로 삭제).
- "읽기는 in-process, 쓰기/원격은 CLI" 분업이 수렴한 패턴이다(jj, GitButler). 우리 시제품의 "라이브러리 내장" 후보도 이 분업이 현실적이다.
- 자동화된 `--no-optional-locks`/`GIT_OPTIONAL_LOCKS=0`은 백그라운드 `git status`가 사용자 명령과 index.lock 경합하지 않게 하는 관용구다. 우리 데몬이 백그라운드 status를 돌린다면 필수다.

### L. in-process 재구현과 호환성 한계

| 구현 | 상태 | 알려진 한계(근거) |
|---|---|---|
| JGit (`v8.0.0.202612020050-r` 태그, 푸시 2026-12-09) | 활발 | README: 부분/shallow clone, credential helper, git-worktree, SHA-256, multi-pack index, split index 등 미지원. hook은 소스에 `PreCommitHook`, `CommitMsgHook`, `PostCommitHook`, `PrePushHook`, `PostReceiveHook`만 존재(https://github.com/eclipse-jgit/jgit/tree/master/org.eclipse.jgit/src/org/eclipse/jgit/hooks). fsmonitor/untracked cache 소비 코드는 검색 결과에 없음(추정, 코드 전수 확인 안 함) |
| go-git (v5.19.4, 2026-12-02. v6.0.0-beta.2 존재) | 활발 | `COMPATIBILITY.md`: `rebase`, `stash`, `gc`, `lfs` 미지원, merge는 fast-forward만, `add`는 단순형만. Gitea 이슈에서 SHA-256, 메모리, 속도 문제 언급, Gitaly는 2018년에 성능 불만으로 제거(위 I항) |
| Dulwich (1.2.22, 2026-11-24) | 활발 | 순수 Python이라 속도 희생, 선택적 Rust 확장으로 보완. `docs/c-git-compatibility.txt`에 지원 여부 목록 (https://github.com/jelmer/dulwich) |
| isomorphic-git (v1.45.7, 2026-12-09) | 활발 | 문서 색인에 `rebase`, `gc` 없음. hook은 일반 명령이 아니라 `onPrePush`, `onPostCheckout` 같은 콜백(https://isomorphic-git.org/docs/en/alphabetic) |
| libgit2 (v1.9.7, 2026-08-13) / git2-rs | 활발 | hook을 직접 실행하지 않는다. 이슈 #964 답변: "라이브러리는 사용자가 `git commit` 의미로 커밋을 만드는지 알 수 없다 … pre-push만 콜백이 있다"(https://github.com/libgit2/libgit2/issues/964). 동작 차이(예: Windows junction을 심볼릭 링크로 취급)를 `docs/differences-from-git.md`가 명시. Gitaly는 SHA-256, partial clone, split index 미지원을 이유로 제거 |
| gitoxide (v0.62.0, 2026-11-22) | 활발 | crate-status: `gix-hook`, rebase, stash, big-repo accelerators(split-index, fsmonitor 소비, untracked cache 등) 대부분 미체크(https://github.com/GitoxideLabs/gitoxide/blob/main/crate-status.md) |

**교훈.** 공통 한계는 (1) hook, (2) 큰 저장소 가속 기능(split index, untracked cache, fsmonitor 소비), (3) 최신 git 기능(SHA-256, partial clone, reftable), (4) 고수준 명령(rebase, stash, gc). 사용자가 이미 아는 "라이브러리 commit은 hook이 안 돈다"는 이 표 전체에 일관되게 적용된다. 라이브러리 내장은 hook을 우리가 직접 호출하는 어댑터(`git hook run <name>`처럼 CLI 위임)를 필수 부속으로 요구한다. 단 `git hook run` 자체가 프로세스 생성 1회 이상이라 핵심 이득(프로세스 제거)을 일부 상쇄한다(추정).

### M. 그 밖의 시도와 주변 자료

1. **git 자신의 장수 프로세스 프로토콜.**
   - long-running process protocol(필터 등): 한 git 명령 수명 동안 외부 프로세스와 pkt-line으로 대화. "git이 시작하고 git이 끝나면 같이 끝난다"는 점에서 데몬과 다르다 (https://github.com/git/git/blob/master/Documentation/technical/long-running-process-protocol.adoc , simple-ipc 문서의 대비 설명).
   - `git credential-cache--daemon`: Unix socket 기반 상주 데몬으로 자격증명 캐시, 타임아웃 설정. 문서에 Windows 언급이 없다. Windows 지원 여부는 미확인 (https://github.com/git/git/blob/master/Documentation/git-credential-cache.adoc).
   - `git cat-file --batch`, `--batch-command`(2.36+), `--stdin` 계열: git이 장수 사용을 의도해 제공한 인터페이스. Gitaly가 의존.
2. **Oh My Posh "native git" (2026-08-03 블로그).** 프롬프트가 `git status --porcelain=2`를 spawn하는 대신 index, refs, gitignore, 객체 저장소를 직접 읽는 자체 구현 `native_status`를 추가했다. 블로그의 수치: "Windows에서 프로세스 spawn만 22-25ms, segment 렌더 시간의 약 70%". Windows 1.1k 파일 3.4 ms 대 38 ms, 12.5k 파일(무시 2k) 12 ms 대 47 ms, Linux 1k 파일 1.0 ms 대 4.0 ms, 10k 파일(packed) 10 ms 대 21 ms. 기기 사양, 안티바이러스 여부는 미표기. 사용 라이브러리는 블로그에 없음(자체 구현으로 읽힘) (https://ohmyposh.dev/blog/studio-native-git-and-a-leaner-binary). 우리 "라이브러리 내장" 후보와 가장 닮은 최신 선례. 단, 안티바이러스가 없는 일반 Windows 환경 수치라서 "프로세스당 1초" 환경으로 일반화할 수 없다.
3. **개별 도구의 cat-file 상주 시도들(2025-2026).**
   - GitRevenge PR #90(2026-10-28): Windows, 20커밋 저장소에서 `git cat-file -t` 객체당 spawn 37,138,916 ns(약 37 ms) 대 상주 reader 757,132 ns(약 0.76 ms), 약 49배 (https://github.com/risadams/GitRevenge/pull/90). 개인 프로젝트의 단일 측정이고 기기 사양은 미표기.
   - Gitea 이슈 #33952(2025-03 제안, 마지막 댓글 2025-04, 미결): per-repo `cat-file --batch` 풀(저장소당 10개, 유휴 5분 회수), 우려는 복잡도, 메모리·핸들, 멈춘 프로세스, 저장소가 바뀔 때의 정합성. Gitaly 선례를 참조하며 go-git 유지 개발자가 v6에서 지원을 제안했다 (https://github.com/go-gitea/gitea/issues/33952). 구현 합의는 이뤄지지 않았다(제안 상태).
4. **Windows 비용에 관한 자료.**
   - Magit 매뉴얼: "that operating system is exceptionally slow at starting processes", status 갱신에 git을 "a few dozen times" 실행한다. 대책은 최신 Git for Windows, `core.preloadindex`, `core.fscache`, `gc.auto` 조정, 안티바이러스 확인 (https://docs.magit.vc/magit/Essential-Settings.html). Git for Windows 진단 문서는 `core.fscache`와 `core.ignoreStat`(후자는 `git status`가 수정 파일을 더는 식별하지 못하는 대가)을 제시 (https://gitforwindows.org/diagnosing-performance-issues).
   - bitsnbites 2017 벤치마크: 프로그램 실행(fork+exec/CreateProcess)은 Linux가 macOS보다 약 10배, Windows보다 20배 넘게 빠르고, Windows 결과는 Defender 등에 매우 민감. 수치는 막대그래프(이미지)로만 제공(https://www.bitsnbites.eu/?p=503). 저자의 "git과 CMake가 느린 이유일 것"은 추측이지 측정이 아님.
   - Dev Drive: Defender "performance mode"(비동기 스캔)와 ReFS로 "up to 30% better performance for overall build times", Surface Laptop 4, 시나리오별 %는 이미지. 최소 필터 드라이버만 붙는 점이 caveat (https://blogs.windows.com/windowsdeveloper/?p=56804 , 정식 URL은 https://blogs.windows.com/windowsdeveloper/2023/06/01/dev-drive-performance-security-and-control-for-developers/). 사내 보안 프로그램이 별도 제품이면 Dev Drive 효과는 미확인.
   - JetBrains(검색 결과 요약): Defender ETW 로그로 일부 도구가 시작 시 30초 넘게 스캔되는 것을 확인, Rider 설치 시 Defender 제외 항목을 `Add-MpPreference`로 자동 추가. 직접 열람 못해 세부는 미확인.
   - Windows에서 fsmonitor/untracked cache 조합의 성능 위험을 다룬 git 메일링 리스트 스레드("core.useBuiltinFSMonitor without core.untrackedcache - performance hazard?")가 있다는 사실만 검색 결과로 확인했고 본문은 봇 차단으로 못 읽었다(https://lore.kernel.org/all/nycvar.QRO.7.76.6.2106111122010.57@tvgsbejvaqbjf.bet/T/). 같은 이유로 "Bug: Git spawns subprocesses on windows"(https://lore.kernel.org/all/CAF6dN-oEy-svp+6Bw_NAeOMrWc61ObcZ4Q2huVj9PPK1EQHquw@mail.gmail.com/T/)도 본문 미확인.
5. **비-VCS 상주 도구(구조 비교용).** Gradle 데몬: JVM 시작 제거와 캐시로 반복 빌드 "15-75% faster", 유휴 3시간 후 종료, JVM 인자·Java 버전·Gradle 버전이 같아야 재사용하고 다르면 새 데몬을 띄우며 `gradle --stop`으로 정지 (https://docs.gradle.org/current/userguide/gradle_daemon.html). 호환성 키로 재사용 여부를 판정하는 방식은 chg의 설정 해시와 같은 계열이다.
6. **검색했지만 찾지 못한 것.** "git command server", "persistent git process", "git daemon to avoid process spawn" 류로 git 전체를 상주 서버로 대체하려는 공개 프로젝트는 찾지 못했다(검색 2회 + 확장 검색 1회). 검색이 `git daemon`(프로토콜 서버, 이름만 같고 무관)이나 위 cat-file 풀링 사례로만 수렴했다. 이름이 다른 비공개/소규모 프로젝트는 놓쳤을 수 있다. 실패하거나 버려진 시도로 확인된 것은 Gitaly의 go-git 시도 제거(2018), libgit2 제거 에픽, Gitea cat-file 풀 제안의 정체, VFS for Git의 신규 도입 비권장, gitstatus의 지원 최소화다.

## 3. 종합

### (1) 우리 목적에 가장 가까운 선례 3개

1. **Mercurial chg (+ rhg)**
   - 이유: 목적(프로세스 시작 비용 회피)이 우리와 같고, 얇은 클라이언트와 상주 서버, 설정 해시 기반 서버 재사용, 유휴 타임아웃, cwd/env/stdio 전달, 서버가 낡았을 때의 `validate`까지 우리가 설계해야 할 전부가 이미 14년간 운영된 코드로 있다. 단 Unix `sendmsg` 의존이라 Windows 이식 시 stdio 중계는 새로 만들어야 한다. `rhg`는 "작은 네이티브 exe + 미지원 시 폴백" 후보의 직접 선례다.
2. **GitLab Gitaly의 catfile 캐시**
   - 이유: "장수 `git cat-file --batch-command` 재사용" 후보의 실사용 구현이며 TTL, 프로세스 수 상한, 스냅샷 키, drain 규칙까지 공개되어 있다. 라이브러리(go-git, libgit2)를 버리고 CLI + 프로세스 재사용으로 간 이력은 우리의 "라이브러리 내장" 후보 평가에 직접적인 반례 자료다. 한계는 읽기 전용 객체 접근에 한정된다는 점이다.
3. **git 내장 `fsmonitor--daemon` + simple-ipc (보조로 `gix-fsmonitor-daemon`)**
   - 이유: Windows named pipe 포함 "단순 요청/응답 IPC 상주 데몬"의 공식 구현이다. 토큰과 "전부 바뀐 것으로 간주" 규칙은 캐시 무효화의 모범이다. `gix-fsmonitor-daemon`은 같은 Rust 스택에서 같은 문제를 푸는 최신 시도(Windows 실행 검증 전)다. 한계는 파일 I/O만 줄이고 프로세스 생성은 줄이지 않는다는 점.
   - 차점: Oh My Posh native git(프로세스 없는 클라이언트의 수치 선례), gitstatus(상주 status 데몬, 수명 관리).

### (2) 선례들이 공통으로 피한(또는 겪은) 함정

- **캐시 무효화.**
  - 모두 "감지 못 하면 전부 다시 검증"으로 안전하게 퇴행한다: git fsmonitor 토큰 bankruptcy, Watchman fresh instance, Eden FSCK(Windows 필수), gitstatus repo TTL, chg 설정 해시.
  - 그래도 버그는 난다: git 2.98의 untracked cache와 fsmonitor 상호작용 수정, Watchman의 Linux 5.3 inotify 회귀와 macOS 동기화 불확실성, Scalar의 Windows untracked cache 신뢰 불가 결론.
  - Gitaly는 감지를 포기하고 TTL로 푼다.
- **hook.** 라이브러리 계열은 모두 hook을 안 돌린다(libgit2 이슈 #964, gix-hook 미체크, jj "No", isomorphic-git은 콜백). 쓰는 쪽이 `git2-hooks`나 `git hook run`으로 재구현·위임한다(GitButler, gitui). 데몬 + git CLI 계열(Gitaly, fsmonitor)은 hook이 git 안에서 그대로 돈다.
- **동시성.**
  - 단일 장수 프로세스는 직렬이라 풀과 상한이 필요하다(Gitaly: key당 4개, newest-first, Gitea 제안: 저장소당 10개).
  - 백그라운드 status와 사용자 명령의 index.lock 경합은 `--no-optional-locks`로 회피한다(VS Code, GitHub Desktop).
  - 멈춘 프로세스의 close가 무한 대기할 수 있어 락 밖에서 닫는다(Gitaly).
- **호환성.**
  - 상주 서버가 CLI와 100% 같지 않다: chg의 환경·확장·출력 오염 한계, gitstatus의 비호환 출력, Sapling `.git` 모드에서 sl과 git 혼용 문제.
  - 라이브러리는 신기능(SHA-256, partial clone, reftable)이 늦다(Gitaly, go-git, JGit).
  - 원격 통신은 결국 CLI로 간다(jj).
- **수명·분리.** 자동 시작 데몬이 부모의 stdio를 물고 있어 부모를 멈추게 한다(jj 이슈 6440), git은 시작 준비 시간 초과 시 정체불명 데몬을 남기고 gix 구현은 이를 정리한다고 명시한다. 프로토콜 구분자 주입(gitstatus 2026-11-08 수정).

### (3) 아무도 안 했거나 실패한 영역 (이번 조사에서 확인한 범위)

- **안티바이러스가 프로세스 생성을 1초로 만드는 환경에서의 측정.** 선례의 Windows 수치는 spawn 22-25 ms(Oh My Posh), git spawn 37 ms(GitRevenge), 상대 비교(bitsnbites)뿐이다. 프로세스당 1초 환경의 공개 측정은 찾지 못했다. 가벼운 exe가 이 보안 프로그램에서 얼마인지는 우리 R2(실측)가 채워야 하는 공백이다.
- **Windows에서 "git CLI 전체를 대체하는 상주 데몬 + 얇은 클라이언트".** chg는 Unix 전용이고 gitstatus는 네이티브 Windows 미지원, Gitaly는 서버용이다. Windows named pipe로 stdio를 중계하는 chg형 구현은 찾지 못했다.
- **주류 GUI/IDE의 장수 git 프로세스 재사용.** VS Code, GitHub Desktop, lazygit은 spawn-per-command다. Gitea가 제안했으나 구현 합의 전이다.
- **fsmonitor + 안티바이러스 + 명령당 프로세스 비용을 함께 다룬 측정.** Windows에서 내장 fsmonitor 데몬의 실효를 사내 보안 환경에서 측정한 공개 자료는 없다.
- **실패 또는 철회로 확인된 것.** Gitaly의 go-git 시도(2018), Gitaly의 libgit2 제거, Scalar의 Windows untracked cache 비활성화, VFS for Git의 신규 도입 비권장(Scalar로 대체), gitstatus의 지원 최소화, jj의 libgit2 fetch/push 경로 제거.
- **라이브러리 내장 + hook 호환을 한 번에 해결한 사례.** GitButler(git2-hooks + `git hook run`), gitui(`git2-hooks`)는 부분 해결이고, `gix-hook`은 미구현이다.

## 4. 우리 프로젝트에 대한 시사점 (R1 한정의 제안, 결정은 아님)

- 후보 간 상쇄 관계를 벤치에서 분리해 측정할 것: 프로세스 생성(P)을 줄이는 후보(상주 클라이언트, in-process)와 파일 I/O(I)를 줄이는 후보(fsmonitor, untracked cache)는 서로 다른 비용을 건드린다. 선례 표의 "없애는 비용" 열을 그대로 A/B 설계의 가설 열로 쓸 수 있다.
- 기준선으로 `scalar run config` 프리셋(`core.fsmonitor=true`, `index.version=4` 등, untracked cache는 Windows에서 끔)을 추가하라: "git 설정 튜닝" 후보를 공정하게 만든다.
- 데몬 설계 체크리스트(선례 합집합): 토큰 + "모르면 전부 다시 검증", 유휴 타임아웃과 부모 PID 생존 확인, 저장소별 TTL, 설정·환경 해시로 서버 재사용 판정, 프로세스 수 상한과 wedge 방지, 데몬 분리 시 핸들 상속 차단, 길이 접두어 프레이밍, 자가검증(`audit`) 명령, 읽기 전용 질의만 캐시, 쓰기 경로는 CLI 위임 + hook 보존.

## 5. 미확인 항목 요약

- 사내 보안 프로그램에서 가벼운 exe 1회 실행 비용, Defender 외 제품의 파일 mtime·ProjFS·named pipe 영향.
- git `fsmonitor--daemon`의 유휴 종료 동작과 Windows 안티바이러스 하 실측치, 내장 데몬 대 Watchman 비교 수치.
- Gitaly cat-file 캐시의 공개 정량 수치(2019 GitLab 블로그 본문 미열람).
- Sapling에서 chg 제거 여부(트리에 chg 경로가 없다는 사실까지만), EdenFS 벤치마크 수치.
- gitstatus가 변경을 감지하는 정확한 방식(소스 미확인).
- Scalar 자체의 성능 수치, VFS for Git 2017 표의 본체(이미지).
- `git credential-cache--daemon`의 Windows 지원.
- git 메일링 리스트의 Windows fsmonitor 관련 스레드 본문(봇 차단), JetBrains 블로그 본문(403).
- `gix-fsmonitor-daemon`의 Windows 실행 성능과 정합성(crate-status상 교차 컴파일 검증만 표기).
- git 버전이 2.56.1에서 2.98-rc로 점프한 이유.
