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
 gitc.exe / Node / 셸 함수     └─ fallback: 호출자가 진짜 git 실행
```

- **gitd**: 사용자당 하나 뜨는 상주 데몬. Linux는 Unix domain socket, Windows는 named pipe로 듣는다. 연결마다 스레드 하나를 쓰고 async 런타임은 쓰지 않는다.
- **요청**: git CLI와 같은 인자를 그대로 받는다. `{"v": 2, "cwd": "...", "argv": ["status", "--porcelain=v2"], "env": {...}}`.
- **라우터**: 인자가 "직접 처리하는 형태" 목록과 맞고 저장소 조건도 지원 범위면 gix로 처리한다. 아니면 출력을 내기 전에 `{"fallback":true}`로 답하고, 호출자가 자기 환경에서 진짜 git을 실행한다. 그래서 모든 git 명령이 동작하고, 빨라지는 것은 직접 처리하는 형태뿐이다.
- **왜 데몬이 대신 실행하지 않는가**: 데몬은 호출자의 환경 변수, stdin, 터미널을 모른다. 같은 `rev-parse HEAD`도 호출자의 `GIT_DIR`에 따라 답이 다르다. 호출자가 직접 실행하면 이 문제가 없고 데몬 쪽 코드도 줄어든다. 첫 뼈대(#2)의 데몬 쪽 실행은 `GITD_RUN_GIT=1`로 켜는 전송 시험용으로만 남았다.
- **호출자가 데몬에 보내지 않는 경우**: 저장소 해석을 바꾸는 `GIT_*` 변수가 있을 때, stdin이 필요한 명령일 때, 경로나 인자가 UTF-8이 아닐 때. 프로세스형 클라이언트는 stdout이 터미널일 때도(pager).
- **환경 일치**: 설정과 출력을 바꿀 수 있는 변수(`HOME`, `GIT_*`, `LC_*`, `TZ` 등)는 요청에 싣고, 데몬은 자기 환경과 다르면 fallback으로 답한다. 데몬은 처음 띄운 호출자의 환경으로 살기 때문이다(chg의 `confighash`, [R6b](research/R6b-vcs-daemons.md)).
- **명령 모듈**: `gitd-proto`의 `form`이 "직접 처리하는 형태" 표이고 클라이언트와 데몬이 같이 쓴다. 데몬의 `native/`에는 명령마다 모듈 하나가 "인자(form) → 저장소 조건 → 출력"의 순서로 출력 전체를 메모리에 만든 뒤 보낸다. 조건 하나라도 어긋나면 아무것도 보내기 전에 fallback이다. 저장소 조건에는 설정도 든다. git은 설정을 읽으면서 값을 검증하고 거부하면 죽으므로, 데몬은 그 명령이 읽는 절의 키가 모두 허용 목록에 있고 값이 그 종류의 좁은 정규형(수는 선행 0 없는 십진수, 불리언과 열거값은 정한 철자 그대로 등)일 때만 직접 처리한다(`native/config/`). 목록의 모든 키를 종류별 값 말뭉치로 진짜 git과 대조하는 생성식 시험(`crates/gitd/tests/config_values.rs`)이 이 경계를 지키고, 키를 더하면 시험이 따라온다.
- **직접 처리의 기준**: 진짜 git과 stdout, stderr, 종료 코드가 바이트까지 같아야 한다. 그래서 사람용 출력이 아니라 도구가 쓰는 기계용 형태(`--porcelain`, `--format`)부터 넣는다.
- **쓰기와 네트워크**: commit, checkout, fetch, push, stash, submodule update는 직접 처리하지 않는다. hook, 서명, credential, LFS가 그대로 동작한다([R3](research/R3-rust-git-libs.md)).
- **exe 클라이언트의 손익**: `gitc`는 그 자체가 프로세스 1개다. 직접 처리하는 읽기 명령에서도 git 1개가 `gitc` 1개로 바뀔 뿐이라 프로세스 수 이득은 없다([R2a](research/R2a-git-internals.md)). `gitc`는 셸과 스크립트용 호환 경로이고, 이득의 본체는 프로세스 없는 호출자다.

### 프로토콜

Node, pwsh, zsh가 의존성 없이 말할 수 있게 단순하게 둔다. 아래는 요약이고, 원본은 [`PROTOCOL.md`](PROTOCOL.md)다. 소켓 이름, 버전, 오류, 연결이 끊겼을 때의 규칙은 그 문서에 있다.

- 요청: JSON 한 줄. 규약 버전 `"v":2`와 비교할 환경(`env`)을 싣는다.
- 응답: 프레임의 나열. 프레임은 JSON 헤더 한 줄과, 헤더가 `len`을 가지면 그 길이의 원시 바이트다.
  - `{"stream":"stdout","len":123}` 뒤에 123바이트
  - `{"stream":"stderr","len":45}` 뒤에 45바이트
  - `{"exit":0,"route":"native"}` 로 끝난다. `route`는 벤치가 직접 처리 비율을 세는 데 쓴다.
  - 직접 처리하지 못하면 다른 프레임 없이 `{"fallback":true}` 하나만 보낸다.
  - 요청을 받아들이지 못하면(모르는 버전 등) 다른 프레임 없이 `{"error":"..."}` 하나만 보낸다. 호출자는 fallback과 같이 진짜 git을 실행한다.
- git 출력에는 UTF-8이 아닌 경로가 올 수 있어서 본문은 JSON 문자열에 넣지 않는다.

### 캐시와 무효화

첫 판은 캐시하지 않는다. 요청마다 저장소를 열고 끝나면 닫는다. 프로세스 생성을 없애는 효과를 먼저 이것만으로 재고, 열린 저장소를 재사용하는 캐시는 수치가 필요를 보일 때 더한다.

캐시를 더할 때의 조건(설계 검토, 이슈 #1):

- 내용으로 주소가 정해지는 것(객체)만 재사용하고 index, HEAD, ref, 설정은 요청마다 다시 읽는다. Windows에서는 파일 시각에 기댄 캐시를 믿기 어렵다([R1](research/R1-prior-art.md)).
- 진짜 git으로 설정의 include 파일을 바꾸거나 다른 worktree를 갱신한 뒤에도 응답이 git과 같아야 한다.
- Windows에서 읽기 요청 사이에 외부 `git gc`와 repack이 성공하고 이전 pack이 실제로 지워져야 한다.

### 수명

- 클라이언트가 연결에 실패하면 데몬을 띄우고 다시 붙는다.
- 데몬은 처리 중인 요청이 없는 채로 일정 시간(기본 10분)이 지나면 스스로 끝난다. 서비스 설치는 하지 않는다.
- `GITD_DISABLE=1`이면 어떤 클라이언트도 데몬에 붙거나 데몬을 띄우지 않는다.
- 소켓은 현재 사용자만 접근할 수 있어야 한다.

## 배치 형태

같은 엔진과 같은 규약을 세 가지 형태로 쓸 수 있다. 어느 것이 맞는지는 호출자가 몇이냐에 달려 있다([R7](research/R7-spawn-avoidance-catalog.md)).

| 형태 | 연결 | 맞는 경우 | 치르는 값 |
|---|---|---|---|
| 공유 데몬 | 로컬 소켓, named pipe | 호출자가 여럿(셸, 에이전트, 여러 앱) | 종단점 보안, 수명과 버전 관리 |
| 앱 소유 helper | 앱이 한 번 띄운 자식의 stdin·stdout | 호출자가 앱 하나(Electron) | 앱마다 프로세스 1개 |
| 프로세스 안 애드온 | 함수 호출 | 지연이 가장 중요하고 배포를 감당할 때 | 플랫폼별 빌드, 앱과 같이 죽음 |

앱 소유 helper는 듣는 종단점이 없어서 파이프 선점이나 접근 제어 문제가 없고, 앱이 끝나면 같이 끝나며, 앱이 자기 버전의 helper를 싣고 다니므로 버전 협상도 필요 없다. 선례는 esbuild의 Node 패키지다. 상주 서버를 걷어낸 사례(Turborepo, 2026-02)가 있으므로 세 형태를 같은 호출열로 재서 고른다.

## 비교군

| 기호 | 구성 | 호출당 프로세스 |
|---|---|---|
| A0 | 진짜 git을 직접 실행 | 1 + git의 자식 |
| A0w | Windows 래퍼(`cmd\git.exe`)를 거쳐 실행 | 2 + git의 자식 |
| A1 | A0에 설정 튜닝과 git 내장 데몬: `maintenance.auto=false`, `core.fsmonitor=true`, `core.untrackedCache=true` | 1 + git의 자식(줄어듦) |
| B | `gitc`(얇은 exe) → gitd | 1 (+ 넘긴 경우 git) |
| C0 | Node 프로세스 안에서 git을 spawn | 1 + git의 자식 |
| C0w | Windows Node에서 래퍼(`cmd\git.exe`)를 거쳐 실행 | 2 + git의 자식 |
| C1 | Node 프로세스 안에서 소켓으로 공유 데몬에 요청 | 0 (+ fallback이면 git) |
| C1u | Windows named pipe의 왕복 비용 측정. 서버 신원 미확인, 벤치 전용 | 0 (+ fallback이면 git) |
| C2 | Node 프로세스가 한 번 띄운 helper에 stdin·stdout으로 요청 | 0 (+ fallback이면 git) |
| E | 데몬 없이 같은 라우터를 한 번 실행 | 1 |

판단의 중심은 같은 Node 프로세스 안에서 같은 호출 순서를 재생한 결과다. Linux에서는 C0 대 C1·C2, Windows에서는 C0·C0w 대 C2를 비교한다. 데몬이나 helper가 꺼진 첫 호출과 반복 호출을 따로 잰다. A0 대 B는 얇은 exe를 거치는 비용을 볼 뿐이다.

Windows의 Node는 파이프 서버 신원을 확인할 수 없어 [공유 데몬에 연결하지 않는다](PROTOCOL.md#서버-신원-확인). 제품 경로는 앱이 직접 띄우는 C2다. C1u는 같은 Node 재생 벤치에서 Windows 파이프 비용을 따로 측정할 때만 `--allow-unverified-pipe`로 켠다.

- **동등한 git을 기준으로 잰다.** Windows C0는 실제 `git.exe`의 절대 경로로 부른다. C0w는 래퍼를 거치는 비용을 보여 준다. A1 옵션(fsmonitor, maintenance)은 하나씩 켜서 잰다.
- **직접 처리 비율을 함께 낸다.** 호출 전체를 분모로 직접 처리, fallback, 출력 불일치 건수를 싣고, fallback으로 진짜 git을 돌린 시간도 총시간에 넣는다. 불일치는 숨기지 않고 실패로 센다.
- **IPC를 뺀 상한도 잰다.** 같은 처리 함수를 한 프로세스 안에서 반복 호출한 시간을 재서, Node 애드온으로 넣었을 때의 상한(바인딩 비용 제외)을 본다. 데몬과 애드온 중 무엇이 나은지는 이 차이와 배포 조건으로 판단한다.

## 지연 모사

비용 모델은 `T ≈ N_proc × c_proc + N_open × c_open + 순수 실행 시간`이다([R4](research/R4-windows-interception.md)). 구조 비교는 `N_proc`와 `N_open`이 결정하므로, 모든 결과에 시간과 함께 프로세스 수를 싣는다.

- **Linux**: `LD_PRELOAD` 라이브러리가 모든 프로세스의 시작 시점에 지연(평균과 난수 폭 설정)을 넣고, 설정하면 파일 열기에도 건당 지연을 넣는다. 프로세스 수와 열기 수를 세어 기록한다. 데몬도 이 라이브러리 아래에서 띄워 데몬이 실행하는 git이 같은 비용을 내게 한다.
  - R4는 커널 수준인 fanotify 권한 이벤트를 주 도구로 권했지만, 이 머신에는 비밀번호 없는 sudo가 없어서 쓸 수 없다. `LD_PRELOAD`는 정적 링크와 libc를 거치지 않는 바이너리를 놓치는데, 측정 대상(git, sh, node, 우리 Rust 바이너리)은 모두 glibc 동적 링크다. 이 한계는 보고서에 적는다.
- **Windows**: GitHub Actions 러너는 이미지가 Defender 실시간 감시를 끄고 `C:\`와 `D:\`를 제외해 둔다. 그래서 기본 상태를 "보안 개입 없음" 대조군으로 쓰고, 프로브 단계에서 Defender를 다시 켤 수 있는지 확인해 되면 두 번째 조건으로 잰다. 안 되면 그 사실을 결과에 적는다.
- **투영**: Windows에서는 측정한 시간에 `프로세스 수 × 추가 지연`을 더한 예상 시간을 함께 낸다. 이 계산이 맞는지는 Linux에서 실제로 지연을 넣은 측정과 대조한다.
- **이 모사가 말해 주는 범위**: 지연 곡선은 "프로세스당 추가 비용이 얼마를 넘으면 순위가 바뀌는가"라는 민감도만 보여준다. 사내 제품의 실제 비용은 exe마다, 첫 실행과 반복마다 다를 수 있고 병렬 자식은 단순 합이 아니다. 사내 결론은 사내 PC에서 같은 Node 호출열을 재는 프로브로만 낸다.
- **프로세스 수의 뜻**: Linux에서는 shim이 기록한 "새로 실행된 이미지 수"를 쓴다. Trace2의 `child_start`는 git이 띄운 자식만 세고 Windows 래퍼를 놓치므로 추정으로만 표시하고, Windows 수치는 OS의 프로세스 생성 기록과 대조한 뒤에 투영에 넣는다. 지연 단계마다 데몬을 그 단계의 환경으로 새로 띄운다.
- 지연 값은 0, 100ms, 300ms, 1s로 바꿔 가며 잰다. 사내의 실제 값은 측정 프로브로 따로 잰다.

## 측정 대상

개발 흐름에서 자주 쓰이거나 프로세스를 많이 띄우는 것부터 한다.

- 읽기: `status --porcelain=v2 -b`, `rev-parse HEAD`, `log -n 20 --format=...`, `diff --name-status`, `submodule status`
- 쓰기(넘김): `add` + `commit`(hook 유무), `stash` 왕복, 로컬 미러 `fetch`와 `pull`
- 합성: 개발 루프(status → diff → add → commit → status), 에이전트 루프(읽기 명령 반복)

수치는 진짜 git과 출력이 일치할 때만 유효하다.

## crate

경계는 "누가 무엇에 의존해도 되는가"로 정한다. 클라이언트 exe는 시작 비용이 곧 성능이라 gix 같은 무거운 의존성을 끌어오면 안 된다.

| crate | 내용 | 의존 |
|---|---|---|
| `crates/gitd-proto` | 전송 규약: 요청·프레임 타입, 읽기·쓰기, 소켓 이름, "직접 처리 후보인가" 판정, 연결과 데몬 기동. 규약의 원본은 [`PROTOCOL.md`](PROTOCOL.md) | 작게 유지. gix 금지 |
| `crates/gitd` | 데몬. 연결 처리와 수명, 그리고 명령마다 모듈 하나인 `native/` (gix) | `gitd-proto`, gix |
| `crates/gitc` | 얇은 클라이언트 exe | `gitd-proto`만 |
| `crates/testkit` | 시험용: 임시 저장소 fixture, 깨끗한 환경으로 진짜 git 실행, 출력 대조 | dev 전용 |
| `crates/gitd-bench` | 벤치 하니스 | `gitd-proto` |
| `crates/spawn-tax` | 지연 주입 `LD_PRELOAD` 라이브러리 (Linux 전용, `unsafe` 허용) | 독립 |
| `clients/` | Node, pwsh, zsh 클라이언트. `PROTOCOL.md`만 보고 구현 | — |

시험은 세 층이다. 단위 시험(순수 로직, `cargo xtask quick`), 진짜 git과의 대조 시험(`testkit`, `cargo xtask check`), 벤치(별도 워크플로). 느린 것이 빠른 것을 막지 않게 층을 섞지 않는다.

## 하지 않는 것

- 사람용 출력(`git status`의 긴 형식 등)의 재구현.
- 라이브러리로 하는 commit, push, checkout.
- 서비스 등록, 자동 업데이트, 설정 파일.
