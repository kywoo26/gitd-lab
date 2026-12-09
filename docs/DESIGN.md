# 설계

## 문제

보안 프로그램이 프로세스 생성과 파일 열기에 끼어드는 Windows에서는 `git` 호출의 비용이 "일의 양"이 아니라 "프로세스 수와 파일 열기 수"로 정해진다. 그래서 줄일 대상은 호출당 프로세스 수다.

native git 2.56.0 기준선([R5](research/R5-target-repos-baseline.md))에서 본 것:

- `status`, `log`, `diff`, `show`, `rev-parse`, `blame`, `switch`는 자식 프로세스가 0개다. 호출 1번에 프로세스 1개(Windows 래퍼를 거치면 2개, [R2b](research/R2b-git-for-windows.md))다.
- `submodule status`는 서브모듈 10개인 rust repo에서 자식이 41개다. `pull`은 9개, `fetch`는 4~6개, `stash` 왕복과 hook 있는 `commit`은 3개다.

따라서 이득이 나는 곳은 둘이다.

1. 호출자가 프로세스를 띄우지 않고 데몬에 붙는 경우. 읽기 명령의 프로세스 1개가 0개가 된다. Electron(Node) 앱, 셸 함수, 에이전트가 여기에 든다.
2. git이 자식을 여럿 띄우는 명령을 데몬 안에서 한 번에 처리하는 경우. `submodule status`가 대표다.

얇은 exe 클라이언트는 그 자체가 프로세스 1개라서 읽기 명령에서는 이득이 없다. 이 점을 숨기지 않고 비교군으로 잰다.

## 구조

```
호출자 ──(로컬 소켓)── gitd ──┬─ gix로 직접 처리 (프로세스 0개)
 gitc.exe / Node / 셸 함수     └─ 진짜 git 실행 (그대로 넘김)
```

- **gitd**: 사용자당 하나 뜨는 상주 데몬. Linux는 Unix domain socket, Windows는 named pipe로 듣는다. 연결마다 스레드 하나를 쓰고 async 런타임은 쓰지 않는다.
- **요청**: git CLI와 같은 인자를 그대로 받는다. `{"cwd": "...", "argv": ["status", "--porcelain=v2"]}`.
- **라우터**: 인자가 "직접 처리하는 형태" 목록과 정확히 맞으면 gix로 처리하고, 아니면 진짜 git을 같은 인자로 실행해 출력을 그대로 넘긴다. 그래서 모든 git 명령이 동작하고, 빨라지는 것은 직접 처리하는 형태뿐이다.
- **직접 처리의 기준**: 진짜 git과 출력 바이트가 같아야 한다. 그래서 사람용 출력이 아니라 도구가 쓰는 기계용 형태(`--porcelain`, `--format`)부터 넣는다.
- **쓰기와 네트워크**: commit, checkout, fetch, push, stash, submodule update는 진짜 git으로 넘긴다. hook, 서명, credential, LFS가 그대로 동작한다([R3](research/R3-rust-git-libs.md)).
- **exe 클라이언트는 넘길 것을 데몬에 보내지 않는다**: `gitc`가 데몬을 거쳐 git을 띄우면 `gitc`와 git 두 프로세스가 떠서 git을 직접 부르는 것보다 나빠진다([R2a](research/R2a-git-internals.md)). 그래서 "직접 처리하는 형태인가"를 판정하는 함수를 라이브러리에 두고, `gitc`는 맞으면 데몬에 보내고 아니면 자기 자리에서 진짜 git으로 바뀐다(Unix는 exec, Windows는 spawn 후 대기). 프로세스 없는 클라이언트는 넘길 것도 데몬에 보낸다. 이때는 git 1개만 뜬다.

### 프로토콜

Node, pwsh, zsh가 의존성 없이 말할 수 있게 단순하게 둔다.

- 요청: JSON 한 줄.
- 응답: 프레임의 나열. 프레임은 JSON 헤더 한 줄과, 헤더가 `len`을 가지면 그 길이의 원시 바이트다.
  - `{"stream":"stdout","len":123}` 뒤에 123바이트
  - `{"stream":"stderr","len":45}` 뒤에 45바이트
  - `{"exit":0}` 으로 끝난다.
- git 출력에는 UTF-8이 아닌 경로가 올 수 있어서 본문은 JSON 문자열에 넣지 않는다.

### 캐시와 무효화

원칙은 "내용으로 주소가 정해지는 것만 캐시하고, 바뀔 수 있는 상태는 요청마다 다시 읽는다"이다. Windows에서는 파일 시각에 기댄 캐시를 믿기 어렵다는 것이 선례의 공통 결론이다([R1](research/R1-prior-art.md)).

- 캐시하는 것: 저장소 경로별 gix `ThreadSafeRepository`(열린 객체 저장소와 pack 매핑). 요청마다 스레드 로컬 핸들을 얻는다.
- 요청마다 다시 읽는 것: index, HEAD, ref. 설정 파일은 시각이 바뀌면 저장소를 다시 연다.
- 진짜 git으로 넘긴 명령이 끝나면 그 저장소의 캐시를 버린다.
- 저장소를 일정 시간 안 쓰면 핸들을 닫는다. Windows에서 mmap된 pack이 `git gc`의 삭제를 막지 않게 하기 위해서다.

### 수명

- 클라이언트가 연결에 실패하면 데몬을 띄우고 다시 붙는다.
- 데몬은 일정 시간 요청이 없으면 스스로 끝난다. 서비스 설치는 하지 않는다.
- 소켓은 현재 사용자만 접근할 수 있어야 한다.

## 비교군

| 기호 | 구성 | 호출당 프로세스 |
|---|---|---|
| A0 | 진짜 git을 직접 실행 | 1 + git의 자식 |
| A0w | Windows 래퍼(`cmd\git.exe`)를 거쳐 실행 | 2 + git의 자식 |
| A1 | A0에 설정 튜닝과 git 내장 데몬: `maintenance.auto=false`, `core.fsmonitor=true`, `core.untrackedCache=true` | 1 + git의 자식(줄어듦) |
| B | `gitc`(얇은 exe) → gitd | 1 (+ 넘긴 경우 git) |
| C0 | Node 프로세스 안에서 git을 spawn | 1 + git의 자식 |
| C1 | Node 프로세스 안에서 소켓으로 gitd에 요청 | 0 (+ 넘긴 경우 git) |
| E | 데몬 없이 같은 라우터를 한 번 실행 | 1 |

C0 대 C1이 Electron 앱의 실제 상황에 가장 가깝다. E는 데몬의 효과와 라이브러리의 효과를 가른다.

## 지연 모사

비용 모델은 `T ≈ N_proc × c_proc + N_open × c_open + 순수 실행 시간`이다([R4](research/R4-windows-interception.md)). 구조 비교는 `N_proc`와 `N_open`이 결정하므로, 모든 결과에 시간과 함께 프로세스 수를 싣는다.

- **Linux**: `LD_PRELOAD` 라이브러리가 모든 프로세스의 시작 시점에 지연(평균과 난수 폭 설정)을 넣고, 설정하면 파일 열기에도 건당 지연을 넣는다. 프로세스 수와 열기 수를 세어 기록한다. 데몬도 이 라이브러리 아래에서 띄워 데몬이 실행하는 git이 같은 비용을 내게 한다.
  - R4는 커널 수준인 fanotify 권한 이벤트를 주 도구로 권했지만, 이 머신에는 비밀번호 없는 sudo가 없어서 쓸 수 없다. `LD_PRELOAD`는 정적 링크와 libc를 거치지 않는 바이너리를 놓치는데, 측정 대상(git, sh, node, 우리 Rust 바이너리)은 모두 glibc 동적 링크다. 이 한계는 보고서에 적는다.
- **Windows**: GitHub Actions 러너는 이미지가 Defender 실시간 감시를 끄고 `C:\`와 `D:\`를 제외해 둔다. 그래서 기본 상태를 "보안 개입 없음" 대조군으로 쓰고, 프로브 단계에서 Defender를 다시 켤 수 있는지 확인해 되면 두 번째 조건으로 잰다. 안 되면 그 사실을 결과에 적는다.
- **투영**: Windows에서는 측정한 시간과 프로세스 수에 `c_proc`를 곱해 더한 예상 시간을 함께 낸다. 이 계산이 맞는지는 Linux에서 실제로 지연을 넣은 측정과 대조해 확인한다.
- 지연 값은 0, 100ms, 300ms, 1s로 바꿔 가며 잰다. 사내의 실제 값은 측정 프로브로 따로 잰다.

## 측정 대상

개발 흐름에서 자주 쓰이거나 프로세스를 많이 띄우는 것부터 한다.

- 읽기: `status --porcelain=v2 -b`, `rev-parse HEAD`, `log -n 20 --format=...`, `diff --name-status`, `submodule status`
- 쓰기(넘김): `add` + `commit`(hook 유무), `stash` 왕복, 로컬 미러 `fetch`와 `pull`
- 합성: 개발 루프(status → diff → add → commit → status), 에이전트 루프(읽기 명령 반복)

수치는 진짜 git과 출력이 일치할 때만 유효하다.

## crate

| crate | 내용 |
|---|---|
| `crates/gitd` | 프로토콜, 라우터, 데몬 (lib + bin) |
| `crates/gitc` | 얇은 클라이언트 exe |
| `crates/spawn-tax` | 지연 주입 `LD_PRELOAD` 라이브러리 (Linux 전용, `unsafe` 허용) |
| `crates/gitd-bench` | 벤치 하니스 |
| `clients/` | Node, pwsh, zsh 클라이언트 |

## 하지 않는 것

- 사람용 출력(`git status`의 긴 형식 등)의 재구현.
- 라이브러리로 하는 commit, push, checkout.
- 서비스 등록, 자동 업데이트, 설정 파일.
