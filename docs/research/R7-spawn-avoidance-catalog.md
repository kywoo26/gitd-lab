# R7. 프로세스 시작 비용을 피하는 방법론 카탈로그 (git 밖의 생태계 포함)

- 조사일: 2026-12-10. 별 수, `pushed_at`, 최신 릴리스는 이 날짜에 `gh api`(조회 전용)나 웹으로 읽은 값이다.
- 범위: git·VCS 선례는 [R1](R1-prior-art.md)이 다뤘으므로 반복하지 않는다. R1에 있는 Mercurial `chg`, Gitaly catfile 캐시, git `fsmonitor--daemon`, gitstatus, Oh My Posh는 이름만 언급한다.
- 방법: 보조 조사자 6명이 부류별로 1차 자료(공식 문서, 소스, 이슈)를 읽었고, 나는 그 보고서를 검토한 뒤 핵심 3건(Turborepo 커밋, 보안 제품의 CreateProcess 지연, Node의 named pipe 지원)을 직접 다시 열어 확인했다. 나머지는 보조 조사자가 읽은 것을 옮겼다.
- 표기: 근거 URL이 없는 주장은 쓰지 않았다. 확인하지 못한 것은 "미확인", 내 해석은 "추정", 근거 없는 설계 제안은 "제안"으로 적는다. "검색 요약만"은 페이지를 열지 못하고 검색 결과 문구만 본 것이라 신뢰도가 낮다.
- 이 문서의 수치는 대부분 한 대의 머신, 조건 불명의 일화다. 사내 PC의 결론은 R2의 측정 프로브로만 낸다.

## 0. 먼저 읽을 결론 (근거는 각 절)

1. **보안 제품의 비용은 파일 열기만이 아니라 `CreateProcess` 자체에 붙는다.** 공개된 두 측정이 있다: Git Bash 실행에서 CreateProcess 611 ms 대 72 µs(보안 제품 켬/끔, 제품명 미표기), Chromium 빌드에서 프로세스당 약 11 ms(5절). 둘 다 단일 사례다. 이 비용은 프로세스마다 내므로 "프로세스를 안 만드는 호출자"가 이기는 구조다.
2. **상주 서버가 만든 기존 도구들이 겪은 문제는 거의 같다.** 버전 불일치, 고아 프로세스, 메모리 증가, Windows 파일 잠금, 상속된 핸들 때문에 호출자가 멈춤, 낡은 캐시, 방화벽의 localhost TCP 차단(8.3절 표). 제품화하려면 처음부터 넣어야 할 장치가 정해져 있다(8.3절).
3. **데몬이 아닌 더 나은 길이 있다(추정, 근거는 8.2절).** 호출자가 Electron 앱 하나라면 (a) 호출 수 줄이기, (b) 앱이 직접 수명을 쥐는 장수 helper, (c) 프로세스 안 네이티브 애드온이 공유 데몬보다 운영 부담이 작다. 공유 데몬은 서로 무관한 호출자(셸 함수, 에이전트, 다른 앱)가 여럿일 때만 값이 있다.
4. **데몬이 이득이 없다고 판단해 걷어낸 사례가 있다.** Turborepo는 2026-02에 `turbo run`에서 daemon을 제거했다. 이유는 "IPC 오버헤드가 이득을 상쇄"였다(2.1절). 다만 이는 프로세스당 비용이 작은 환경의 결론이고 수치는 비공개다.
5. **Windows에서 쓸 수 있는 IPC는 named pipe가 가장 무난하다.** Node는 named pipe를 기본 지원한다. localhost TCP는 개인 방화벽 때문에 Gradle이 연결 실패를 겪은 보고가 있고, AF_UNIX는 제약이 있다(5절). 다만 보안 제품(EDR)이 pipe·TCP·AF_UNIX에 주는 지연은 공개 자료를 못 찾았다(미확인).

## 1. 사례 한눈표

부류: ①상주 서버+얇은 클라이언트, ②장수 worker, ③in-process, ④클라이언트 경량화, ⑤호출 줄이기, ⑥도구 교체.

| 사례 | 부류 | 피하는 비용 | Windows | 상태(2026-12-10) |
|---|---|---|---|---|
| Gradle daemon | ① | JVM 시작, 캐시 | 지원(소켓 종류 미확인) | gradle/gradle 별 18,975, v9.9.3(2026-11-27) |
| Maven Daemon (mvnd) | ① | JVM, 네이티브 클라이언트 | 네이티브 클라이언트는 x86_64만 | 별 3,457, 1.0.6(2026-05-30) |
| Nailgun | ① | JVM 시작 | named pipe 서버 지원 | 보관됨(archived), 별 730, 마지막 푸시 2024-02-15 |
| Bazel server | ① | JVM, Skyframe 그래프 | 지원 | 별 26,180, 9.3.3(2026-11-19) |
| Buck2 daemon | ① | 그래프·감시 상태 | 지원 | meta/buck2 별 4,553, 2주 간격 pre-release |
| Pants `pantsd` | ① | 시작 비용, 메모이제이션 | WSL로만 | 별 3,866, release_2.32.2(2026-11-01) |
| MSBuild 노드 재사용/서버, VBCSCompiler | ① | 프로세스·JIT·캐시 | 네이티브(named pipe) | msbuild 별 5,563, v18.12.2(2026-11-11) |
| Kotlin daemon | ① | JVM, 컴파일러 초기화 | JVM이라 가능(상세 미확인) | JetBrains/kotlin 별 53,806, v2.5.0(2026-12-02) |
| Turborepo daemon | ① | 해시·그래프 재스캔 | AF_UNIX | 별 31,463, v2.11.14(2026-12-06). `turbo run`에서는 제거 |
| Nx daemon | ① | project graph 재계산 | named pipe | 별 29,523, 24.1.1(2026-12-03) |
| sccache | ① | 호출마다 스토리지 초기화 | 로컬 TCP 4226 | 별 8,060, v0.21.0(2026-12-04) |
| mypy `dmypy` | ① | 캐시 로딩, 재분석 | named pipe | 별 20,757, PyPI 2.4.1(2026-10-28) |
| `eslint_d` / `prettierd` | ① | node·모듈 로딩 | 공식 선언 미확인 | 별 1,226 / 1,008 |
| tsserver / LSP / rust-analyzer | ① | 프로젝트 로딩 | 지원 | TypeScript v7.0.2(2026-08-20), rust-analyzer 별 17,056 |
| Watchman | ① | 파일 트리 재크롤 | named pipe | meta/watchman 별 13,783, v2026.12.07.00 |
| Bazel persistent worker | ② | 도구 시작·JIT | 지원(열린 버그 있음) | Bazel과 동일 |
| jest-worker, piscina | ② | worker 시작 | 해당 | jest 별 45,493, piscina 별 5,253 |
| SSH ControlMaster | ② | 연결·인증 | **네이티브 Windows 미지원** | Win32-OpenSSH 별 8,432 |
| napi-rs / Node-API | ③ | 자식 프로세스+직렬화 | 지원 | napi-rs 별 8,202 |
| WASM(wasmtime, wasm 빌드) | ③ | 프로세스·ABI | 지원 | wasmtime v48.0.11(2026-12-04) |
| busybox / uutils multicall | ③ | 명령별 바이너리 | busybox-w32, uutils 지원 | uutils 별 24,486, 0.13.0 |
| bash `enable -f`, zsh 모듈 | ③ | fork+exec | Windows 미확인 | 해당 없음 |
| Node 스냅샷, SEA, GraalVM, CRaC | ④ | 런타임 초기화 | CRaC는 Linux 전용 | 4.2절 |
| 배칭·디바운스·감시·캐시 | ⑤ | 호출 횟수 | 도구별 | 6절 |
| jj, Sapling | ⑥ | 여러 일을 한 프로세스로 | jj 지원, Sapling은 제한 | jj 별 32,834, v0.48.0(2026-12-03) |

## 2. 부류 ① 상주 서버 + 얇은 클라이언트

### 2.1 빌드 도구

**Gradle daemon**
- 피하는 것: JVM 시작과 프로젝트 정보·JIT 상태 재사용. 공식 문서는 같은 프로젝트를 반복 빌드할 때 "15-75%" 단축이라 쓴다. (https://docs.gradle.org/current/userguide/gradle_daemon.html)
- 구조: 클라이언트 JVM이 호환되는 daemon을 찾거나 새로 띄우고 로컬 소켓으로 통신한다. 호환 키는 Java 버전, JVM 속성, Gradle 버전이다. 유휴 3시간 후 종료하고 시스템 메모리가 부족할 때도 종료하며, 힙 소진이 감지되면 현재 빌드 후 재시작한다. `--stop`은 같은 Gradle 버전의 daemon만 멈춘다(같은 문서).
- 운영 문제와 해결:
  - Windows에서 daemon이 `build/` 파일을 잡아 `clean`이 막힌다. `gradle --stop` 후 재시도(주로 Gradle 2.x~4.x 때 보고). https://discuss.gradle.org/t/the-gradle-daemon-prevents-a-clean/2473
  - 개인 방화벽이 daemon 연결을 막은 보고(ESET, Avast). 해결은 허용 또는 제품 끄기뿐이었다. https://forum.eset.com/topic/34482-regression-gradle-daemon-does-not-execute-build-with-eset-endpoint-security/
  - Windows 11 24H2에서 daemon이 IDLE에서 멈춘 사례. 작성자가 loopback 설정 문제로 추적(자가 보고, 미확인 수준). https://discuss.gradle.org/t/gradle-daemon-stuck-at-idle-and-never-ends-on-windows/51385
  - CI 지침: 오래 사는 에이전트에는 유익, 일회용에는 이득이 작다. https://docs.gradle.org/current/userguide/performance.html
- 수치: `gradle init` 샘플 `clean build` 8 s에서 `--daemon`으로 3 s. 여러 튜닝을 누적한 값이라 daemon만의 효과는 아니다. 하드웨어 미표기(같은 performance 문서).

**mvnd**
- 구조: GraalVM 네이티브 클라이언트가 레지스트리 파일로 빈 daemon을 찾고 소켓으로 인자·환경을 보낸다. 유휴 3시간(`mvnd.idleTimeout`), 중복 daemon은 10초 유예 후 종료. (https://github.com/apache/maven-mvnd , https://github.com/apache/maven-mvnd/blob/master/dist/src/main/distro/conf/mvnd.properties)
- 운영 문제: Windows에서 장수 JVM이 jar를 잡아 `clean`이 두 번째 실행부터 실패한 사례. 원인은 플러그인의 classloader이고 maintainer는 mvnd 버그가 아니라고 답했다. https://github.com/apache/maven-mvnd/issues/115 , https://github.com/apache/maven-mvnd/issues/440. 전역 정적 상태를 쓰는 플러그인은 병렬에서 깨져 `--serial`이 우회책(기여자 블로그 https://peter.palaga.org/2023/05/21/mvnd-maven-daemon.html).
- 수치(같은 블로그, 2023): Camel Quarkus 1,336 모듈, Ryzen 9 5950X, `-Dquickly`에서 `mvn` 2:42 대 `mvnd` 첫 실행 0:56. 첫 실행 이득은 병렬성이 크다. 단일 모듈 Gizmo(하드웨어 미표기)는 `mvn` 2.86 s, mvnd 첫 실행 3.24 s(더 느림), 세 번째 0.52 s. **첫 호출은 오히려 느릴 수 있다**는 사례다.

**Nailgun** (보관됨)
- JVM 시작을 피하려고 상주 Java 서버와 C 클라이언트를 둔다. 서버는 TCP, Unix 소켓, Win32 named pipe를 듣는다. README에 벤치마크는 없다. 2023-04-19부터 읽기 전용, 마지막 푸시 2024-02-15. (https://github.com/facebookarchive/nailgun , https://github.com/facebookarchive/nailgun/blob/main/nailgun-server/src/main/java/com/facebook/nailgun/NGServer.java)
- Buck2는 Nailgun을 쓰지 않는다(README). Pants는 Nailgun 프로토콜을 쓴다(2.1절 Pants).

**Bazel server**
- 구조: C++ 클라이언트가 `<output_base>/server/server_info.rawproto`(localhost 주소, 쿠키, pid)를 읽어 gRPC로 접속한다. 설치 버전이 다르거나 시작 옵션이 달라지면 서버를 죽이고 다시 띄운다(`max_idle_secs`는 비교에서 제외). 유휴 기본 3시간. (https://bazel.build/run/client-server , https://github.com/bazelbuild/bazel/blob/master/src/main/cpp/blaze.cc , https://github.com/bazelbuild/bazel/blob/master/src/main/cpp/startup_options.cc)
- 운영 문제:
  - Windows 열린 파일은 지워지지 않아 "Access Denied"가 난다. `bazel shutdown` 후 삭제. 클라이언트 코드는 output base 이름 변경·삭제를 막지 않도록 종료 시 잠금 핸들을 푼다. https://bazel.build/rules/windows
  - **서버가 stdout 파이프 핸들을 상속해, 호출자(Python `subprocess.check_output`)가 서버 종료 때까지 멈춘 문제**(#4193, 2017-11-29 열림, 2017-12-01 해결). https://github.com/bazelbuild/bazel/issues/4193
  - Defender 제외가 도움이 되지 않았다는 포럼 글. https://groups.google.com/g/bazel-discuss/c/Az3C8uwa_gM (1차 근거로는 약함)
- 공식 daemon 성능 수치: 미확인. 다른 문서가 유휴를 5분이라 적은 곳(Fuchsia)이 있으나 Bazel 소스와 충돌해 쓰지 않는다.

**Buck2 daemon**
- 구조: Rust 클라이언트와 프로젝트 루트당 daemon. `127.0.0.1` OS 할당 포트의 gRPC와 인증 토큰. `buckd.info`/`buckd.pid`로 찾고 수명주기 잠금으로 daemon 하나만 띄운다. 호환 키는 버전·설정 해시이고 다르면 새 daemon. 유휴 기본 4일. 클라이언트 타임아웃은 시작 10 s, 기동 30 s, 초기화 90 s. Windows는 분리된 백그라운드 프로세스로 기동. (https://buck2.build/docs/concepts/daemon , https://github.com/meta/buck2/blob/main/app/buck2_client_ctx/src/daemon/client/connect.rs , https://github.com/meta/buck2/blob/main/app/buck2_server/src/daemon/server.rs)
- `buck2 kill`은 격리 디렉터리를 모른다. `killall`은 머신의 모든 buck2를 죽인다(daemon 문서).
- 수치: Buck1 대비 no-op 0.1 s 대 약 23 s. 조건 미표기, daemon만의 효과 아님. https://buck2.build/docs/about/benefits/compared_to_buck1/

**Pants `pantsd`**
- 구조: Rust 클라이언트가 `.pants.d/pids/<host-hash>/pantsd/`의 메타데이터(pid, 포트, 지문)를 읽고 `127.0.0.1`의 Nailgun 프로토콜 TCP 서버에 붙는다. 지문이 다르면 재시작. 메모리 상한 `pantsd_max_memory_usage` 기본 4 GiB를 넘으면 정상 재시작. (https://github.com/pantsbuild/pants/blob/main/src/python/pants/option/bootstrap_options.py , https://github.com/pantsbuild/pants/blob/main/src/rust/pantsd/src/lib.rs)
- Windows는 WSL만. https://www.pantsbuild.org/stable/docs/getting-started/prerequisites
- 문제: 잦은 재시작(https://github.com/pantsbuild/pants/issues/7654), 공유 작업공간 CI에서 `pkill`로 안 죽는 고아(Slack 보고). 메인테이너는 단발 CI에서는 보통 끈다고 답했다(Slack). 공식 성능 수치 없음.

**.NET 빌드 서버**
- MSBuild 노드 재사용과 MSBuild Server는 named pipe, 이름에 아키텍처·사용자·MSBuild 버전·옵션의 SHA-256을 넣어 서로 다른 설정이 섞이지 않게 한다. 서버 유휴 15분. `dotnet build-server shutdown`으로 정지. Learn 문서는 "CI에서는 일반적으로 도움이 안 된다"고 쓴다. 비활성 환경 변수 이름이 Learn 문서와 저장소 문서에서 다르게 적혀 있어 미확인. (https://github.com/dotnet/msbuild/blob/main/documentation/MSBuild-Server.md , https://learn.microsoft.com/en-us/visualstudio/msbuild/msbuild-server , https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-build-server)
- VBCSCompiler(Roslyn 컴파일러 서버)는 named pipe 이름이 사용자·관리자 여부·컴파일러 디렉터리의 SHA-256이다. 연결 타임아웃 5 s(기존)/20 s(신규), keep-alive 10분. **연결에 실패하면 프로세스 안이나 `csc.exe`로 폴백하며, 서버는 "언제든 죽여도 안전"하다고 문서가 명시한다.** (https://github.com/dotnet/roslyn/blob/main/docs/compilers/Compiler%20Server.md , https://github.com/dotnet/roslyn/blob/main/src/Compilers/Shared/BuildServerConnection.cs)

**Kotlin daemon**: RMI 자유 포트, 유휴 종료 7200 s, 미사용 종료 60 s. 호출 프로세스가 비정상 종료되면 daemon이 메모리에 남는 경우가 있다는 JetBrains 쪽 답변(Slack). (https://kotlinlang.org/docs/kotlin-daemon.html , https://github.com/JetBrains/kotlin/blob/master/compiler/daemon/daemon-common/src/org/jetbrains/kotlin/daemon/common/DaemonParams.kt)

### 2.2 모노레포·개발 도구

**Turborepo daemon (제거 사례)**
- `vercel/turborepo` 커밋 #11910(2026-02-19)이 `turbo run`에서 daemon을 제거했다. 커밋 메시지: daemon이 오버헤드에 견줘 "no measurable performance benefit"였고, 여러 저장소(소·중·대)의 벤치에서 `--no-daemon`이 같거나 더 빨랐으며, "IPC overhead negated any benefit", "adds a wealth of complexity ... and many bugs". `--daemon` 플래그와 `turbo.json`의 `daemon`은 deprecated, 3.0에서 제거 예정. daemon은 `turbo watch`와 LSP에서만 남는다. 수치는 공개되지 않았다. (https://github.com/vercel/turborepo/commit/0f2299405b7955ff082d6c8dfb5fd86eb86b8008 , 직접 확인)
- 구조(제거 전의 설계): gRPC(tonic)와 `notify` 워처, 이벤트 순서를 맞추는 쿠키 파일. 저장소 경로 SHA-256 앞 8바이트가 식별자. 클라이언트가 hello로 버전을 협상하고 맞지 않으면 서버를 죽이고 재시작(최대 5회). 요청 기본 100 ms 타임아웃, 블로킹 호출은 서버 상한 30 s. Windows는 AF_UNIX(`uds_windows`). (https://github.com/vercel/turborepo/blob/main/crates/turborepo-daemon/src/connector.rs , https://github.com/vercel/turborepo/blob/main/crates/turborepo-daemon/src/endpoint.rs)
- 문제: Windows에서 드라이브 문자 대소문자 때문에 VS Code와 CLI가 서로 다른 소켓을 쓴 버그(2026-06 수정). https://github.com/vercel/turborepo/pull/13020. 유휴 CPU 100% 보고 https://github.com/vercel/turbo/issues/8122 , Windows에서 죽은 pid 파일로 "failed to contact turbod" https://github.com/vercel/turbo/issues/2034.
- 교훈(추정): **daemon을 둔 대가(IPC, 상태 동기화, 버그)가 "이미 충분히 빠른 본체" 앞에서는 이득보다 커질 수 있다.** 우리 환경은 프로세스당 비용이 커서 결론이 다를 수 있지만, 같은 요청을 daemon 경유와 직접 경로로 모두 재서 확인해야 한다는 뜻이다.

**Nx daemon**
- 구조: 워크스페이스당 하나, 분리된 node 프로세스로 기동하고 로그는 파일로. 서버가 20 ms마다 자신이 현재 daemon인지, nx 버전, lockfile 해시를 확인해 바뀌면 종료·재시작한다. 유휴 3시간. 소켓 경로는 `/tmp/.nx/<uid>/sockets`, `~/.nx/sockets`, 작업공간 순. Windows는 named pipe. 문서는 소켓이 원격 코드 실행 경로가 될 수 있으니 공유 디렉터리를 쓰지 말라고 경고한다. **CI·컨테이너에서는 기본 비활성**(`NX_DAEMON=true`로만 켬). (https://github.com/nrwl/nx/blob/master/astro-docs/src/content/docs/reference/nx-daemon.mdoc , https://github.com/nrwl/nx/blob/master/packages/nx/src/daemon/server/server.ts , https://github.com/nrwl/nx/blob/master/packages/nx/src/daemon/client/client.ts)
- 문제와 해결:
  - `npm ci` 뒤 버전이 바뀐 고아 daemon이 안 죽던 문제를 수정(https://github.com/nrwl/nx/pull/15550).
  - 종료 후에도 node가 100% CPU로 남음(https://github.com/nrwl/nx/issues/32438), 분당 약 20 MB 누수(closed, https://github.com/nrwl/nx/issues/29836), 유휴 CPU 6~10%의 원인이 20 ms `setInterval`로 지적됨(open, https://github.com/nrwl/nx/issues/36467).
  - **Windows에서 네이티브 `.node`가 로드된 채 `node_modules` 삭제·재설치가 막힘. 해결은 네이티브 파일을 tmp로 복사해 로드**(https://github.com/nrwl/nx/pull/22648).
  - Windows에서 daemon 기동 시 cmd 창이 뜨는 문제는 `windowsHide`로 수정(https://github.com/nrwl/nx/pull/14965).
  - AI 에이전트 샌드박스가 unix 소켓을 막으면 daemon이 실패(문서가 allowlist 요구).
- 공식 성능 수치 없음.

**sccache**
- 구조: 호출마다 뜨는 짧은 CLI와 장수 서버. 서버가 없으면 컴파일러 래퍼가 자동 기동. 기본 `127.0.0.1:4226`, 유휴 600 s(`SCCACHE_IDLE_TIMEOUT=0`이면 끔), 시작 대기 10 s. 명시적 버전 핸드셰이크는 코드에서 못 찾았고 통신 실패 시 "Mismatch of client/server versions?" 메시지를 낸다. (https://github.com/mozilla/sccache/blob/main/docs/Architecture.md , https://github.com/mozilla/sccache/blob/main/src/server.rs , https://github.com/mozilla/sccache/blob/main/src/commands.rs)
- Windows: **IPC는 localhost TCP**. UDS 옵션은 `cfg(unix)`로 막혀 있고 코드 주석은 "could work on Windows in the future"(https://github.com/mozilla/sccache/blob/main/src/net.rs). named pipe는 기동 완료 알림에만 쓴다. 서버는 `CREATE_NO_WINDOW`와 `CREATE_NEW_PROCESS_GROUP`으로 띄운다.
- 문제: 시작 지연이 10 s를 넘어 CI가 깨짐(0.20.0부터, https://github.com/mozilla/sccache/issues/3064), make jobserver 환경에서 서버가 없으면 hang(우회책은 `--start-server` 선행, https://github.com/mozilla/sccache/issues/2145), 서버 예기치 않은 종료 후 빌드 hang(https://github.com/mozilla/sccache/issues/2069), `--stop-server`가 종료를 기다리지 않음(https://github.com/mozilla/sccache/issues/2237). **완화책: 서버 통신에 실패하면 로컬 컴파일러로 폴백하는 `SCCACHE_IGNORE_SERVER_IO_ERROR=1`**(README). Windows 포트 충돌 사례는 미확인. 공식 성능 수치 미확인.
- ccache는 daemon을 두지 않고 프로세스 간 공유 inode 캐시로 해시 계산을 줄인다. 기여자는 PR에서 "daemon 같은 외부 인프라 의존이 없다"는 점을 장점으로 들었다(maintainer의 공식 선언은 미확인). Windows에서 이 기능은 실험적이고 기본 꺼짐. (https://github.com/ccache/ccache/pull/577 , https://github.com/ccache/ccache/blob/master/doc/manual.adoc)

**mypy `dmypy`**
- 구조: `dmypy run`이 daemon을 자동 기동, 상태 파일 `.dmypy.json`. 설정·mypy 버전·플러그인이 바뀌면 daemon이 `restart` 응답을 주고 클라이언트가 재시작한다. 기본은 무기한 실행이고 `--timeout`으로 유휴 종료. Windows는 named pipe, 종료는 `taskkill`. (https://github.com/python/mypy/blob/master/docs/source/mypy_daemon.rst , https://github.com/python/mypy/blob/master/mypy/dmypy_server.py , https://github.com/python/mypy/blob/master/mypy/ipc.py)
- 문제: 메모리 16 GB 초과 보고(open, https://github.com/python/mypy/issues/17105), 일반 mypy가 찾는 오류를 dmypy가 놓치는 **낡은 결과**(open, https://github.com/python/mypy/issues/15677). 공식 문서의 "큰 코드베이스에서 10배 이상"은 조건 미표기.

**eslint_d / prettierd**
- eslint_d: README는 Unix 소켓이라 쓰지만 코드는 `127.0.0.1` 임의 포트 TCP와 토큰이다(문서와 코드가 어긋남, https://github.com/mantoni/eslint_d.js/blob/main/lib/daemon.js). 상태 파일 `.eslint_d-<hash>`에 포트·토큰·pid, 해시에 cwd·설정 경로·환경을 넣어 환경이 다르면 daemon이 갈라진다. 유휴 15분, `ESLINT_D_PPID`를 주면 부모 프로세스에 수명이 묶인다(에디터를 닫아도 프로세스가 남는 문제 https://github.com/mantoni/eslint_d.js/issues/199 때문). 수치: MacBook Air M4, node v24.14.0, eslint v10.0.3에서 eslint 약 300 ms 대 eslint_d 약 100 ms(README). Windows `stop`이 끝나지 않은 사례(https://github.com/mantoni/eslint_d.js/issues/312).
- prettierd: 내부는 `core_d.js`, 포트·토큰 dotfile. **prettier 버전이 바뀌어도 daemon이 감지하지 못한다**(https://github.com/fsouza/prettierd/issues/303, 이후 `flush-cache` 추가). 호환 키 없는 설계의 대가다. Windows 공식 선언·수치는 미확인.

**tsserver, LSP, rust-analyzer**
- LSP 모델: 에디터가 세션 동안 서버 하나를 소유한다. 전송은 stdio, pipe(Windows는 named pipe), socket, node-ipc. **고아 방지: 클라이언트가 `--clientProcessId`를 넘기면 서버가 부모를 감시하다 부모가 죽으면 종료한다(구현은 3초마다 `process.kill(pid, 0)`).** 서버가 180초 안에 5번 죽으면 재시작을 멈춘다(코드 기본 `maxRestartCount` 4). (https://github.com/microsoft/language-server-protocol/blob/gh-pages/_specifications/lsp/3.17/specification.md , https://github.com/microsoft/vscode-languageserver-node/blob/main/server/src/node/main.ts , https://github.com/microsoft/vscode-languageserver-node/blob/main/client/src/common/client.ts)
- tsserver(TS 6 이하)는 stdin/stdout JSON으로 에디터가 직접 띄우는 자식이고 VS Code는 syntax/semantic 서버 둘을 띄운다. TypeScript 7(2026-07 stable)의 새 language server는 LSP 기반 멀티스레드이며 프로세스 모델은 공지에 없다(미확인). 풀 빌드 8~12배(예: vscode 125.7 s에서 10.6 s)라는 공지의 수치는 "같은 머신"이라고만 적고 사양은 비공개다. (https://devblogs.microsoft.com/typescript/announcing-typescript-7-0/ , https://github.com/microsoft/vscode/blob/main/extensions/typescript-language-features/src/tsServer/spawner.ts)
- rust-analyzer: 입력을 메모리에 두고 IO를 하지 않는다. proc-macro는 별도 프로세스로 돌려 panic·segfault에서 복구한다. **Windows 파일 잠금을 피하려고 proc-macro dylib을 temp로 복사한다**(`RA_DONT_COPY_PROC_MACRO_DLL`로 끔). 백그라운드 `cargo`와 빌드 잠금이 서로 막는 문제는 `cargo.targetDir`을 다르게 두어 푼다(디스크 증가). (https://github.com/rust-lang/rust-analyzer/blob/master/crates/proc-macro-srv/src/dylib.rs , https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/faq.md)

**Watchman (범용 감시 daemon, git 연동은 R1)**
- 사용자당 하나. 소켓 위치는 빌드마다 달라 `watchman get-sockname`으로 찾고, 서버가 없으면 이 명령이 띄운다. Windows는 named pipe `\\.\pipe\watchman-<user>`에 `PIPE_REJECT_REMOTE_CLIENTS`. 상태 디렉터리의 소유자·권한 검사가 맞지 않으면 시작을 거부. 버전은 날짜식이고 명령을 삭제하지 않으며 capability로 기능을 감지하게 한다. 유휴 watch는 기본 5일 뒤 정리. (https://github.com/facebook/watchman/blob/main/website/docs/socket-interface.md , https://github.com/facebook/watchman/blob/main/website/docs/compatibility.md , https://github.com/facebook/watchman/blob/main/website/docs/config.md , https://github.com/facebook/watchman/blob/main/watchman/main.cpp)
- 문제: inotify 큐 오버플로 시 전체 재크롤과 가짜 알림(https://github.com/facebook/watchman/blob/main/website/docs/install.md), `KernelDropped` 재크롤 루프가 백오프 없이 10코어를 소진(open, 2026-08, https://github.com/meta/watchman/issues/1354), 같은 이름 구독 반복 시 RSS 1.04 GiB(closed, https://github.com/meta/watchman/issues/1363).

## 3. 부류 ② 장수 worker 프로토콜

**Bazel persistent / multiplex worker**
- 구조: Bazel 서버가 worker를 띄워 stdin/stdout으로 protobuf(길이 접두어) 또는 JSON `WorkRequest`/`WorkResponse`를 주고받는다. `--persistent_worker` 인자를 받아야 하고 stdout에 로그를 쓰면 프로토콜이 깨진다. multiplex는 한 프로세스가 스레드로 여러 요청을 처리하며 "experimental"이다. (https://bazel.build/remote/persistent , https://bazel.build/remote/creating , https://bazel.build/remote/multiplex)
- 정확성 위험: worker 전략은 기본이 sandbox 없음이라 선언하지 않은 입력에 몰래 의존할 수 있고 "요청 사이에 캐시로 정보가 새는" 것을 문서가 인정한다. `--worker_sandboxing`으로 격리할 수 있고 동적 실행에서는 필수다.
- 메모리: worker는 mnemonic+시작 플래그로 구분되고 `--worker_max_instances` 기본 키당 4개. 열린 이슈 #32900(2026-11-23): multiplex JavaBuilder에서 `System.gc()`가 1.5~2초마다 호출, 4,729초 빌드에서 전체 GC 1,221회·합계 1,969초(14코어, 96 GB, Bazel 10.0.0rc2). 신고자 한 명의 글이다. (https://github.com/bazelbuild/bazel/issues/32900)
- Windows: 열린 버그가 있다. #33111(2026-12-03): `--worker_sandboxing`이고 `--windows_enable_symlinks`가 없으면 두 번째 요청에서 "Permission denied"(worker가 열고 있는 입력을 Bazel이 다시 복사). 신고자 설명이고 수정 여부는 미확인. https://github.com/bazelbuild/bazel/issues/33111
- 수치: 6코어 Xeon 3.5 GHz, 64 GB에서 clean 빌드 약 2.5배, 파일 하나 변경 약 3배, 공통 상수 변경 약 6배(각 평균은 첫 실행을 버린 여러 번의 평균). 일반 문구는 Java에서 "2–4배". (https://bazel.build/remote/persistent)

**Gradle Worker API**: `noIsolation`(스레드, 가장 빠름), `classLoaderIsolation`, `processIsolation`(별도 JVM, 첫 사용이 비쌈, 호환되는 유휴 worker는 재사용). 인터럽트를 10초 무시하면 worker daemon이 정지된다. (https://docs.gradle.org/current/userguide/worker_api.html)

**jest-worker / piscina**: jest-worker는 기본이 `child_process`이고 `enableWorkerThreads`가 실험 옵션. `idleMemoryLimit`을 넘으면 작업 뒤 worker를 죽였다 다시 띄우고, `end()`가 `forceExited`를 돌려 "고아를 만들지 않도록" 한다. piscina는 스레드 풀(프로세스 모드 없음). Node 문서는 "호출마다 worker를 만들면 비용이 더 크니 풀을 쓰라"고 쓴다. 프로세스 풀 대 스레드 풀의 Windows 시작 비용 비교는 미확인. (https://github.com/jestjs/jest/blob/main/packages/jest-worker/README.md , https://github.com/piscinajs/piscina/blob/current/README.md , https://nodejs.org/api/worker_threads.html)

**git 쪽(R1 중복 제외)**: `cat-file --batch`/`--batch-command`는 프로세스 하나가 stdin으로 여러 객체를 답한다(https://git-scm.com/docs/git-cat-file). 문서는 팩이 바뀐 뒤 장수 프로세스의 낡음을 다루지 않는다(미확인). `filter.<driver>.process`는 git 명령 한 번의 수명 동안 필터 프로세스 하나를 재사용한다. 패치 커밋 메시지의 예: Go로 쓴 필터, 파일 12,000개에서 일회성 방식 364 s 대 프로세스 필터 5 s(패치 작성자의 예비 시험, 하드웨어 미표기). (https://git-scm.com/docs/gitattributes , https://public-inbox.org/git/509A907F-B1B5-4244-B1C7-F1190296208D@gmail.com/)

**SSH ControlMaster/ControlPersist (daemon 없는 다중화의 모범이지만 Windows에서 막힘)**
- 구조: 마스터 `ssh`가 Unix 소켓을 듣고 `ControlPersist`로 백그라운드에 남는다. 클라이언트는 stdio fd를 소켓으로 넘긴다. `ssh -O check|exit|stop`으로 관리. (https://raw.githubusercontent.com/openssh/openssh-portable/master/PROTOCOL.mux , https://man.openbsd.org/ssh)
- **네이티브 Windows OpenSSH는 미지원**: 이슈 #405(2016년 열림, 아직 open), 메인테이너 답변 "ControlMaster is not supported on Windows yet". 구현은 병합 안 된 PR로만 존재. (https://github.com/PowerShell/Win32-OpenSSH/issues/405) Cygwin 계열 ssh도 fd 전달 때문에 실제로 실패하는 보고가 있다(Lima PR #4275는 Windows에서 이 옵션들을 제거, https://github.com/lima-vm/lima/pull/4275 ; OpenSSH 메일링 리스트 https://lists.mindrot.org/pipermail/openssh-unix-dev/2024-July/041487.html). Git for Windows의 1차 근거는 못 찾았다(미확인).
- 시사점: fd 전달(`sendmsg`)에 기댄 설계는 Windows로 못 옮긴다. R1의 `chg`와 같은 결론이다.
- 수치: 2017년 gist, `ssh example.com true` 첫 연결 1.687 s 대 재사용 0.162 s(조건 미표기). https://gist.github.com/rtomayko/502aefc63d26e80ab6d7c0db66f2cb69

## 4. 부류 ③④ in-process 내장과 클라이언트 경량화

### 4.1 부류 ③ in-process

(git 라이브러리 재구현은 R1 L절.)

**Node-API 네이티브 애드온 (napi-rs, node-gyp)**
- 피하는 것: 자식 프로세스 생성, stdio 직렬화, 출력 문자열 파싱. 치르는 것: ABI·플랫폼별 패키징, 호스트와 같은 크래시 영역.
- Node-API는 "ABI stable across versions of Node.js"이고, `node_api.h`만 포함하면 이전 빌드가 이후 Node 주 버전에서 재컴파일 없이 돈다. (https://nodejs.org/api/n-api.html)
- napi-rs는 루트 패키지와 플랫폼별 optional 패키지를 낸다. 한 번의 `napi build`는 한 타깃만 만든다. `wasm32-wasip1-threads` 빌드를 폴백으로 둘 수 있으나 "WASI 빌드가 네이티브 애드온과 자동으로 같지는 않다"고 문서가 경고한다. (https://napi.rs/docs/introduction/getting-started , https://napi.rs/docs/concepts/webassembly)
- Electron 쪽 문제와 해결:
  - Electron은 Node와 ABI가 다르다. 해결은 `@electron/rebuild`(별 1,124, v4.2.1) 또는 Node-API 사용(후자를 Electron 문서가 권한다는 문장은 못 찾았다, 미확인). (https://www.electronjs.org/docs/latest/tutorial/using-native-node-modules)
  - `.node` 파일은 asar 안에서 로드할 수 없어 `app.asar.unpacked`로 풀어야 한다. `spawn`/`exec`은 asar 안의 바이너리를 못 돌리고 `execFile`만 된다. (https://www.electronjs.org/docs/latest/tutorial/asar-archives)
  - 크래시 격리: 애드온 오류는 호스트 프로세스를 같이 죽인다(Electron 문서에 이 문장은 없어 추정). VS Code는 pty host를 Electron `UtilityProcess`로, 파일 감시를 별도 포크 프로세스로 띄우고 `@parcel/watcher`, `node-pty`를 의존한다. ripgrep은 여전히 CLI로 spawn한다. (https://github.com/microsoft/vscode/blob/main/src/vs/platform/terminal/electron-main/electronPtyHostStarter.ts , https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/node/watcher/watcherClient.ts)
  - 동기 호출은 이벤트 루프를 막는다. napi-rs는 `AsyncTask`, `ThreadsafeFunction`, Tokio를 제공한다. (https://napi.rs/docs/concepts/async-fn)
  - 플랫폼별 optional 의존성이 다른 OS에서 만든 lockfile에서 빠지는 npm 문제("Cannot find module @rollup/rollup-linux-x64-gnu"). 해결은 node_modules와 lockfile을 지우고 재설치(보고된 우회책, 현재 상태 미확인). https://github.com/npm/cli/issues/4828
  - 보안 제품과의 관계: 정상 `.node`를 Defender가 차단한다는 권위 있는 근거는 못 찾았다(일화만). 악성 `.node`가 `require` 시점에 네이티브 코드를 돌리는 경로라는 보고서는 있다(https://labs.cloudsecurityalliance.org/research/csa-research-note-malfex-npm-native-addon-loader-20261017-cs/). 서명이 필요한지는 미확인.
- 실제 도구:
  - `@parcel/watcher`: 프로세스 안 C++로 inotify, FSEvents, `ReadDirectoryChangesW`, Watchman을 래핑, VS Code가 사용(별 850, v2.6.0, 2026-07-20). 수치는 정성적 문구뿐.
  - sharp(libvips 내장)는 4-vCPU AWS c8a.xlarge에서 JPEG 리사이즈 89.6 ops/s 대 `gm` 20.9, `imagemagick` 16.2. 다만 spawn 비용과 라이브러리 차이를 분리하지 않은 비교다. (https://sharp.pixelplumbing.com/performance)
  - lightningcss는 tailwind.css 43.4 ms 대 esbuild 107.7 ms 대 cssnano 2.2 s(하드웨어 미표기, spawn과 무관한 비교). swc, oxc, rolldown은 수치를 추출하지 못했다.
  - **`simple-git`은 git을 내장하지 않고 `child_process.spawn`으로 git 바이너리를 부른다**(https://github.com/steveukx/git-js/blob/main/simple-git/src/lib/runners/git-executor-chain.ts). **`nodegit`(libgit2 바인딩)은 README상 더는 유지되지 않고 마지막 릴리스가 v0.27.0(2020-07-28)이다.** Node에서 git을 프로세스 없이 부르는 유지되는 공개 라이브러리는 이번에 못 찾았다(추정, 검색 범위 한정).
  - 반례 esbuild: Node 패키지가 Go 바이너리를 stdio 파이프로 한 번 띄워 계속 쓰고 `unref`한다. 동기 API는 `worker_threads`를 거친다. 호출마다 spawn과 애드온 사이의 제3의 길이다. (https://github.com/evanw/esbuild/blob/main/lib/npm/node.ts)
- "spawn하던 CLI를 애드온으로 바꿔 줄인 시간"을 직접 재서 공개한 수치는 못 찾았다(미확인).

**WASM/WASI**
- 인스턴스화 비용: wasmtime의 copy-on-write 할당자는 SpiderMonkey.wasm 인스턴스화를 "약 2 ms에서 5 µs"로 줄였다(하드웨어 미표기, 프로세스 spawn과 비교 없음). https://bytecodealliance.org/articles/wasmtime-10-performance
- 속도 대가: esbuild-wasm은 네이티브보다 "much, much slower ... in many cases an order of magnitude (10x)". Node가 매 실행마다 wasm을 다시 컴파일한다고 문서가 적는다. https://esbuild.github.io/getting-started/#wasm
- 파일시스템: `node:wasi`는 Stability 1(실험)이며 포괄적인 샌드박스를 제공하지 않는다고 문서가 밝힌다. https://nodejs.org/api/wasi.html. libgit2를 Emscripten으로 만든 `wasm-git`은 별 859, v0.0.17, 수치 없음.
- 시사점(추정): 어떤 환경에서도 `.node` 로딩 문제가 없다는 이점은 있으나 git처럼 파일 열기가 많은 작업에서는 파일시스템 중계와 속도 저하가 문제다. git 읽기에는 우선순위가 낮다.

**멀티콜 바이너리**
- busybox는 argv[0]으로 명령을 가른다. `docs/nofork_noexec.txt`는 "에코마다 /bin/echo를 fork+exec하면 지옥처럼 느리다"는 이유로 NOFORK/NOEXEC 애플릿을 만들었다고 설명한다(수치 없음). (https://github.com/mirror/busybox/blob/master/docs/nofork_noexec.txt)
- busybox-w32는 외부 프로그램보다 내장 애플릿을 우선한다. README는 "성능을 위해 Windows Security가 BusyBox 프로세스를 무시하게 하라"고 적는다. (https://github.com/rmyorston/busybox-w32/blob/master/README.md)
- uutils/coreutils는 `coreutils <util>` 멀티콜을 제공하고 Windows를 빌드한다. 시작 시간 수치는 미확인. (https://uutils.org/coreutils/docs/multicall.html)
- Git for Windows: `cmd\git.exe`는 `PATH`, `HOME`, `MSYSTEM`을 설정하고 실제 `mingw64\bin\git.exe`를 자식으로 띄우는 래퍼라 프로세스가 하나 더 든다. 문서는 git을 수만 번 부르면 이 차이가 "눈에 띌 수 있다"고 쓰고 `mingw64\bin\git.exe`를 직접 부를 수 있다고 안내한다(자세한 내용은 R2b). (https://gitforwindows.org/git-wrapper)
- rustup 프록시는 프로세스 시작을 피하지 않는다. 툴체인을 찾은 뒤 실제 도구를 실행한다(Unix는 `exec`, Windows는 자식 실행 후 대기). 디스패치 패턴이지 회피 패턴이 아니다. (https://github.com/rust-lang/rustup/blob/main/src/command.rs)

**셸 builtin과 로더블 모듈**
- bash `enable -f`로 공유 객체에서 builtin을 로드한다. `examples/loadables`에 `basename`, `cat`, `mkdir`, `rm`, `stat`, `sleep` 등이 있다(미러 목록). Windows 지원과 속도 향상은 미확인. (https://www.gnu.org/software/bash/manual/html_node/Bash-Builtins.html , https://github.com/mirror/bash/tree/master/examples/loadables)
- zsh `zmodload zsh/files`는 `mkdir`, `rm` 등을 builtin으로 제공한다. (https://zsh.sourceforge.io/Doc/Release/Zsh-Modules.html) ksh, fish는 조사하지 못했다.
- Windows 비교: PowerShell cmdlet은 런타임 안에서 도는 .NET 클래스라 별도 실행 파일이 아니다(https://learn.microsoft.com/en-us/powershell/scripting/developer/cmdlet/cmdlet-overview). MSYS는 fork를 에뮬레이션해 MinGW보다 느리다고 Git for Windows 문서가 설명한다(https://gitforwindows.org/windows-vs-linux-fork-and-exec-semantics, 수치 없음).

### 4.2 부류 ④ 클라이언트 자체를 가볍게

**핵심 근거: 보안 제품의 지연은 이미지 크기가 아니라 프로세스 생성 자체에 붙는다(5절 측정). 그래서 이 부류는 호출당 고정비를 못 줄인다.**

- 런타임 초기화 수치(Windows):
  - `pwsh -noprofile -command 1` 평균 1176 ms(100회, 머신 미표기, 2021). https://devblogs.microsoft.com/powershell/optimizing-your-profile/
  - Windows Server 2025 2-vCPU Proxmox 가상머신에서 `-NoProfile -Command exit` 중앙값 Windows PowerShell 5.1 2054 ms, pwsh 7.6 798 ms(5회). https://computingforgeeks.com/powershell-7-vs-5-1-windows-server/ 반대 순서를 주장하는 제3자 문서도 있어(검색 요약만) 5.1 대 pwsh 순서는 정리되지 않았다.
  - Python venv의 `python.exe`는 실제 인터프리터를 한 번 더 띄우는 런처다. 한 사용자는 `python -c pass`가 기본 Python 약 65 ms, venv 약 600~700 ms. 다른 사용자는 102 대 107 ms로 차이가 작았다. 원인은 미확정(백신 의심). https://discuss.python.org/t/slow-startup-on-windows-for-virtual-environments/75758
- **정적 링크·DLL 수 줄이기의 효과를 Windows에서 잰 공개 자료는 못 찾았다(미확인).** MSVC `/MT`는 CRT DLL 없이 링크하지만(https://learn.microsoft.com/en-us/cpp/c-runtime-library/crt-library-features) 시작 시간 벤치는 없다. Rust는 `x86_64-pc-windows-msvc`에서 `crt-static`을 지원한다(https://doc.rust-lang.org/reference/linkage.html). Chromium은 `gdi32.dll` 로딩이 유발한 UserCrit 잠금 경합을 DLL 회피로 고쳤다(Chromium 특수 사례, https://github.com/ninja-build/ninja/issues/1638).
- Node 스냅샷: `node --build-snapshot`과 `v8.startupSnapshot`(v24.0/v22.17에서 stable). 한 건의 수치 "40 ms에서 20 ms"는 검색 요약만이다. 앱 스냅샷은 다시 스냅샷할 수 없다. (https://nodejs.org/api/v8.html)
- Node SEA(Stability 1.1): Windows에서 blob은 `NODE_SEA_BLOB` 리소스, 서명은 signtool. **네이티브 애드온은 임시 파일로 풀어 `process.dlopen`으로 로드해야 한다**(파일 쓰기와 열기가 생겨 보안 제품이 본다). (https://nodejs.org/api/single-executable-applications.html)
- Electron: 공식 성능 가이드는 번들링, 지연 로딩, 메인 프로세스의 동기 I/O 회피를 권하고 V8 스냅샷 절은 없다(https://www.electronjs.org/docs/latest/tutorial/performance). 스냅샷 경로는 보관된 `electron-link`와 `electron/mksnapshot`. Atom의 "50% 단축", 426 ms에서 272 ms는 검색 요약만이다.
- `deno compile`은 Windows x64/arm64를 지원하고 기본으로 `node_modules` 전체를 넣어 "크고 느리게 시작"하며 `--self-extracting`은 첫 실행에 파일을 쓴다. Bun 컴파일 문서는 열지 못했다(미확인). (https://docs.deno.com/runtime/reference/cli/compile/)
- CRaC: 실질적으로 Linux 전용(Azul: "only available on Linux/x64 and Linux/Arm64", WSL은 커널 기능이 모자랄 수 있음). Spring 샘플이 약 4 s에서 40 ms(JDK 17 PoC, 환경 미표기). 우리 환경(Windows)에는 해당 없음. (https://docs.azul.com/core/release/21-ga/crac/crac-guidelines , https://www.azul.com/blog/superfast-application-startup-java-on-crac/)
- GraalVM native image: "밀리초 단위 시작"이라 쓰나 문서의 유일한 수치는 HelloWorld의 `Max RSS 7620 KB`. Windows는 MSVC와 Windows SDK 필요, 폐쇄 세계 가정(리플렉션 메타데이터 필요). mvnd 클라이언트가 이를 쓴다. (https://www.graalvm.org/latest/reference-manual/native-image/)
- AppCDS/JEP 483 수치(Spring PetClinic 4.486 s에서 2.604 s 등)는 JEP 페이지가 403이라 검색 요약만이다.

**spawn 메커니즘**
- Unix: libuv는 `posix_spawn`을 쓰고 glibc 2.24 미만, OpenBSD, QEMU/WSL1(CLONE_VM 불가)에서는 `fork`로 폴백한다. Rust std는 조건이 맞으면 `posix_spawn`, Go는 Linux에서 `CLONE_VFORK|CLONE_VM`. (libuv `src/unix/process.c`, rust-lang/rust `library/std/src/sys/process/unix/unix.rs`, golang/go `src/syscall/exec_linux.go`; 보조 조사자가 `gh api`로 소스를 읽음.) **Windows에는 해당 없다.**
- **Windows에서 Node는 `CreateProcessW`를 쓰되 detached가 아닌 자식을 `CREATE_SUSPENDED`로 만들고 job object에 넣은 뒤 재개한다.** `windowsHide`는 `CREATE_NO_WINDOW`와 `SW_HIDE`. (libuv `src/win/process.c`; 이 추가 단계가 보안 제품 환경에서 얼마인지는 미확인.)
- `.bat`/`.cmd`는 `execFile`로 못 돌려서 셸(`cmd.exe`)을 거친다. 셸 단계마다 프로세스 생성이 한 번 더 있으므로 보안 제품 비용이 한 번 더 붙는다(추정, 근거 문서는 https://nodejs.org/api/child_process.html). `.cmd` shim으로 설치된 CLI를 부르는 경우가 이에 해당한다.
- Windows가 느린 이유: fork가 없고 `CreateProcess`가 명시적 매개변수 설계라는 논의(HotOS'19 "A fork() in the road", 검색 요약만). nextest 문서는 "Windows에서 프로세스 생성이 상당히 느리다"고만 적는다. CreateProcess 대 NtCreateUserProcess 비교는 없다(미확인).

## 5. 보안 제품 환경에 관한 근거

| 측정 | 수치 | 조건 | 출처 |
|---|---|---|---|
| 백신 minifilter, Git Bash 실행 | CreateProcess 611 ms(켬) 대 72 µs(끔) | 탐색기에서 "Git Bash Here", 제품명·머신 미표기. 스택에서 `MiCreateSection` 뒤 minifilter 드라이버가 `FltSendMessage`로 보내고 응답을 기다림(작성자 분석) | https://shellbombs.github.io/Windows-Performance-Toolkit (직접 확인) |
| 악성코드 방지, Chromium 빌드 | CreateProcess당 약 11 ms. 빌드가 약 10분 아래로 못 내려감 | Chromium 빌드 | https://github.com/ninja-build/ninja/issues/1638 |
| Gradle, Windows 10 | 빌드 약 3.5분에서 cold 1m58/hot 28 s. 8.3 이름 끄기 약 7%. `java.exe` 제외로 Defender CPU 0.1~0.2% | Win10 Home, SSD, NTFS. 여러 변경을 동시에 적용 | https://discuss.gradle.org/t/how-i-reduced-build-time-7-times-on-windows-10-dev-pc/31580 |
| Dev Drive 빌드 | "up to 30%" | Surface Laptop 4, 결과는 이미지 | https://blogs.windows.com/windowsdeveloper/2023/06/01/dev-drive-performance-security-and-control-for-developers/ |
| Dev Drive, Java | PetClinic Maven 빌드 약 2분 대 45 s | 머신·Defender 설정 미표기 | https://devblogs.microsoft.com/java/speed-up-your-java-development-on-windows-with-microsoft-dev-drive/ |

- Chromium 빌드팀은 프로세스당 비용이 임계 경로에 있다고 보고 "로컬 IPC 서버(영속 프로세스 풀)로 CreateProcess의 약 99%를 피하자"고 제안했다. 우리 daemon과 같은 논리다. (https://github.com/ninja-build/ninja/issues/1638)
- 메커니즘: `PsSetCreateProcessNotifyRoutineEx` 콜백은 생성 스레드 문맥의 PASSIVE_LEVEL에서 돌아 콜백이 막히면 생성이 지연된다(https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-pssetcreateprocessnotifyroutineex). Defender는 서명되지 않은 `.exe`/`.dll`을 실행할 때마다 검사하고, Microsoft의 완화책 목록은 **바이너리 서명 또는 indicator(파일 해시·인증서 허용)**다(https://learn.microsoft.com/en-us/defender-endpoint/troubleshoot-performance-issues). 사내 제품이 Defender인지, 서명이 사내 제품에서 통하는지는 미확인.
- Defender 성능 모드(Dev Drive)는 비동기("open now, scan later") 검사이고 신뢰한 Dev Drive에만 적용되며 C: 드라이브는 Dev Drive가 될 수 없다. 서드파티 백신에는 적용되지 않고, EDR 센서 필터(MsSecFlt)는 허용 목록에 넣어야 붙는다. 기업 그룹 정책이 우선한다. (https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-endpoint-antivirus-performance-mode , https://learn.microsoft.com/en-us/windows/dev-drive/) **사내 PC에서 Dev Drive가 해법이 될 가능성은 낮다(추정).**
- 제외 설정: 프로세스 제외는 그 프로세스가 여는 파일을 건너뛰고, 경로 제외에도 행위 모니터링과 네트워크 실시간 검사의 비용은 남을 수 있다. Microsoft는 제외를 아껴 쓰라고 권한다. (https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-antivirus-exclusions-overview) 개발자가 사내 정책을 바꿀 수 없다면 선택지가 아니다.
- IPC 경로: Windows AF_UNIX는 스트림 소켓만, 데이터그램·fd 전달·`socketpair` 없음, 경로 소켓은 NTFS 재해석 지점 파일을 만들고 권한은 파일 ACL(https://devblogs.microsoft.com/commandline/af_unix-comes-to-windows/, 2018년경 글). libuv 문서는 Windows 파이프를 named pipe로 설명한다(https://docs.libuv.org/en/v1.x/pipe.html). Node는 Windows에서 named pipe, 그 외에서 Unix 소켓을 IPC로 지원하고 경로는 `\\?\pipe\` 또는 `\\.\pipe\` 아래여야 하며 소유 프로세스가 끝나면 pipe가 사라진다(https://nodejs.org/api/net.html, 직접 확인). **EDR·방화벽이 named pipe, localhost TCP, AF_UNIX에 주는 지연·차단의 공개 자료는 못 찾았다(미확인).** Microsoft Q&A에 상속된 pipe 핸들의 해제가 지연된다는 일화가 있다(검색 요약만).

## 6. 부류 ⑤ 호출 자체를 줄이기

- **배칭**: DataLoader는 한 이벤트 루프 틱 안의 로드를 한 번의 배치 호출로 묶는다(캐시는 인스턴스별, 기본 무제한이므로 요청마다 새로 만든다). README 예시는 왕복 4회를 최대 2회로 줄인다. 별 13,401, v2.2.3. (https://github.com/graphql/dataloader/blob/main/README.md) git에서 같은 효과를 내는 프로세스 하나짜리 계획:
  - `git status --porcelain=v2 --branch`는 `branch.oid/head/upstream/ab`를 한 번에 주고 `--show-stash`로 stash 개수도 준다. `--untracked-files=no`가 "가장 빠른 옵션"이고 백그라운드 실행은 `--no-optional-locks`. (https://git-scm.com/docs/git-status)
  - `git for-each-ref --format`은 `%(upstream:track)`, `%(HEAD)`, `%(ahead-behind:<commit>)` 등을 한 프로세스에서 채운다. (https://git-scm.com/docs/git-for-each-ref)
- **캐싱**: 내용 주소 캐시(Bazel 원격 캐시, Turborepo, ccache)는 "빌드가 재현 가능할 때만" 안전하다. 선언하지 않은 입력이 낡은 적중을 만든다(Turborepo), `$PATH` 차이와 빌드 중 입력 변경과 캐시 오염(Bazel), 헤더 누락·`__TIME__`·`sloppiness`(ccache)가 문서화된 위험이다. (https://bazel.build/remote/caching , https://turborepo.dev/docs/crafting-your-repository/caching , https://ccache.dev/manual/latest.html) ccache는 컴파일 한 번마다 프로세스를 띄우므로 컴파일러 실행을 피하지 프로세스 시작을 피하지는 않는다(추정).
- **디바운스·스로틀**: VS Code git 확장은 `@throttle`(한 번에 하나, 대기 하나)과 `@debounce`를 쓴다. 파일 변경 이벤트는 `git.autorefresh`가 꺼졌거나, 상태 파일 수가 `git.statusLimit`(기본 10000)을 넘었거나, 작업이 진행 중이면 건너뛰고, 아니면 `@debounce(1000)` 뒤 유휴·창 포커스를 기다려 `status()`를 실행하고 5초 쉰다. `GIT_OPTIONAL_LOCKS`를 `'0'`으로 둔다. (https://github.com/microsoft/vscode/blob/main/extensions/git/src/decorators.ts , https://github.com/microsoft/vscode/blob/main/extensions/git/src/repository.ts , https://github.com/microsoft/vscode/blob/main/extensions/git/src/git.ts)
- **감시로 폴링 대체**: VS Code는 재귀 감시를 `@parcel/watcher`(Windows는 `ReadDirectoryChangesW`)로 별도 프로세스에서 처리하고 이벤트를 75 ms 모은 뒤 200 ms당 최대 500개로 흘리며, 오류 시 800 ms 뒤 재시작, 폴링 모드로 `getEventsSince` 스냅샷 비교를 쓴다. (https://github.com/microsoft/vscode/wiki/File-Watcher-Internals , https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/node/watcher/parcel/parcelWatcher.ts)
  - 유실 처리: `ReadDirectoryChangesW`는 버퍼가 넘치면 성공을 반환하면서 `lpBytesReturned == 0`이고 문서는 "디렉터리를 열거해 변경을 계산하라"고 한다. 버퍼 64 KB 초과는 네트워크 공유에서 실패한다. (https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-readdirectorychangesw) inotify는 `IN_Q_OVERFLOW`로 이벤트가 유실되고 이름 바꿈 짝짓기는 "본질적으로 경합"이다. (https://man7.org/linux/man-pages/man7/inotify.7.html)
  - chokidar v6(2026-10)은 macOS·Windows에서 `fs.watch(recursive)` 기반으로 다시 쓰였다고 README가 말한다. CPU 벤치는 없다. (https://github.com/paulmillr/chokidar/blob/main/README.md)
- **프로토콜 수준 다중화**: HTTP/2의 스트림과 `SETTINGS_MAX_CONCURRENT_STREAMS`(https://www.rfc-editor.org/rfc/rfc9113.html), SSH 채널(https://www.rfc-editor.org/rfc/rfc4254.html), LSP의 `Content-Length` 프레이밍 JSON-RPC와 취소 요청에도 응답해야 한다는 규칙, 상태가 낡으면 `ContentModified`(LSP 3.17 명세). 우리 프로토콜 설계에서 참조할 만하다.
- 호출을 줄여서 얻는 이득을 실측한 공개 자료는 못 찾았다(미확인). 이 부류는 "비용 모델로 계산 가능하지만 보증은 없다".

## 7. 부류 ⑥ 도구를 바꾸기: jj, Sapling (그 밖에 GitButler, git-branchless)

| | jj | Sapling |
|---|---|---|
| 상태 | v0.48.0(2026-12-03), 별 32,834. README: "experimental version control system", 1.0 이전 on-disk 포맷 비호환 변경 있음 | 0.2.20261103(2026-11-04), 별 7,280. "Git support may have some remaining kinks" |
| daemon | 없음(문서·CHANGELOG에서 언급 0건, 부재 확인) | `sl`은 Rust `hgmain`이 프로세스 안에서 명령 실행. 커맨드 서버(chg형) 사용 여부는 미확인 |
| git 연동 | 로컬 읽기·쓰기는 gix로 프로세스 안에서. fetch/push는 `git` 서브프로세스 | `.git` 모드는 git 명령과 공존, fetch/push는 `git` 호출. EdenFS는 `.git` 모드 미지원 |
| Windows | x86_64·aarch64 zip, `winget`/`scoop`. 문서는 "works the same on all platforms"라면서 심볼릭 링크는 Developer Mode, EOL 변환이 `.gitattributes`를 무시한다는 주의를 적음 | `windows-x64.zip` 릴리스. Git for Windows 필요. `sl.exe`가 PowerShell `sl` 별칭과 충돌. EdenFS/ProjFS는 공개 릴리스에 포함되지 않음 |
| hook | **"No"**(#405 열림). 0.48.0의 `jj run --keep-changes`는 수동 우회 | `.git` 모드의 hook 동작은 미확인 |
| submodule/LFS/.gitattributes | 모두 "No" | 부분 지원(LFS는 checkout만, submodule은 WIP, `commit`/`diff`는 `.gitattributes` 무시) |

(출처: https://raw.githubusercontent.com/jj-vcs/jj/main/docs/git-compatibility.md , https://raw.githubusercontent.com/jj-vcs/jj/main/docs/windows.md , https://raw.githubusercontent.com/jj-vcs/jj/main/README.md , https://raw.githubusercontent.com/meta/sapling/main/website/docs/git/git_support_modes.md , https://raw.githubusercontent.com/meta/sapling/main/website/docs/introduction/installation.md , https://raw.githubusercontent.com/meta/sapling/main/eden/scm/lib/gitcompat/src/lib.rs)

- **팀이 섞어 쓸 때(jj)**: colocated가 기본이고 jj는 명령마다 git과 자동 import/export한다. 문서가 직접 적은 단점: 교차 사용으로 충돌 북마크와 갈라진 change id(데이터는 잃지 않는다고 명시), IDE의 백그라운드 `git fetch`가 "모르는 사이" 유발, git 도구가 jj의 비가독 충돌 표현을 봄, git의 index·병합 상태를 jj가 무시, ref가 매우 많으면 매 명령이 느려짐, "교차 사용에 버그가 있을 수 있다". 최근 수정이 많다: 0.36.0(colocated 경합으로 분기 연산), 0.47.0(git index 변경 유실 경합), 0.48.0(`--ignore-working-copy`가 git HEAD·ref로 내보내지 않게). 낡은 working copy는 `jj workspace update-stale`, 자발적 stale 보고가 열려 있다(https://github.com/jj-vcs/jj/issues/7538).
- **비용 모델**: jj는 거의 모든 명령 앞에 working copy 스냅샷을 만든다(`--ignore-working-copy`로 생략). 큰 저장소에서 느린 사례: macOS arm64, 60만 개 작은 파일, watchman 켬, 따뜻한 상태 중앙값 3회에서 `jj status` 0.10 s, `jj describe -m` 0.68 s(변경 명령은 `.git/index` 전체를 다시 씀, https://github.com/jj-vcs/jj/issues/9858). macOS 15만 파일 24코어에서 `jj st` 2.28 s(sys 32 s), `RAYON_NUM_THREADS=4`로 1.13 s(열림, https://github.com/jj-vcs/jj/issues/4508). `fsmonitor.backend = "watchman"`은 사용자가 Watchman을 따로 설치해야 한다. 프로젝트가 공개한 `status`/`log` 대 git 벤치는 없고 작성자의 2021년 토론에 git.git에서 1,351개 선형 커밋 rebase가 jj 644 ms 대 git 75.9 s(하드웨어 미표기)라는 것뿐이다(https://github.com/jj-vcs/jj/discussions/49).
- **Electron/Node 앱 관점**: jj와 Sapling 모두 상주 프로세스를 주지 않는다. Sapling의 GUI(ISL)도 Node 서버가 쿼리마다 `sl`을 spawn하고 Watchman 구독으로 재실행 시점을 정한다(https://raw.githubusercontent.com/meta/sapling/main/addons/isl-server/src/commands.ts). jj의 `jj-lib`은 Rust 전용이고 "안정 API가 아니다"(FAQ). Node 바인딩은 못 찾았다(미확인). 여러 정보를 `jj log -T`와 `json` 템플릿으로 한 번에 얻어 호출 수를 줄일 수 있겠지만(추정) 실측은 없다.
- 벤더 벤치 주의: GitButler의 vcbench는 AI 에이전트(Claude Code, Codex)를 돌려 최종 git 상태를 채점하며 시간에 에이전트 시간이 포함된다. 프로세스 시작 비용 측정이 아니다. (https://blog.gitbutler.com/vcbench)
- git-branchless는 README에 alpha라 적고 `post-commit` 등 hook shim이 이벤트마다 `git branchless`를 한 번 더 실행한다(프로세스 절약의 반대, https://raw.githubusercontent.com/arxanas/git-branchless/master/git-branchless-hook/src/lib.rs). GitButler는 workspace 브랜치에서 `pre-commit` hook으로 평범한 `git commit`을 막고, `but`의 Windows 지원은 미확인이다(https://docs.gitbutler.com/workspace-branch).
- **결론(추정)**: 사내 사용자의 저장소가 git이고 hook·submodule·LFS를 쓸 수 있는 환경에서 "도구 교체"는 호출 수를 줄이는 수단이 아니라 별도의 도입 프로젝트다. Electron 앱의 git 호출을 줄이는 방법으로는 부적합하다.

## 8. 종합

### 8.1 부류별 장단점

적합성 열은 근거 자료를 바탕으로 한 내 판단(추정)이다. "보안 제품 환경"은 프로세스당 비용이 크고 파일 열기에도 개입하는 Windows를 뜻한다.

| 부류 | 정확성 위험 | 배포·운영 부담 | 줄어드는 비용 | Windows 보안 제품 환경 적합성 |
|---|---|---|---|---|
| ① 상주 서버 + 얇은 클라이언트(공유 daemon) | 낡은 캐시(dmypy #15677, prettierd #303, Watchman 재크롤), 환경·cwd 차이 | **큼**: 버전 협상, 고아, 메모리, 잠금, 방화벽(8.3절) | 클라이언트가 프로세스 없는 호출자일 때 호출당 프로세스 1개. 얇은 exe 클라이언트면 프로세스 1개는 남음 | 호출자가 Node 등 프로세스 없이 붙을 수 있으면 높음. exe 클라이언트면 이득 없음. EDR의 pipe 영향은 미확인 |
| ② 장수 worker(호출자가 수명을 쥠) | worker 내부 상태 누출(Bazel 문서가 인정), 낡은 상태 | 중간: 풀 상한, 멈춘 worker 처리, 메모리 한도 | 도구 시작·JIT 반복 | 높음: 발견·버전 협상·고아 문제가 줄어든다(부모 종료=파이프 EOF) |
| ③ in-process(애드온, WASM, builtin) | 호스트와 크래시 영역 공유, 라이브러리와 CLI의 동작 차이(R1) | 중간: ABI·플랫폼별 패키지·서명·asar unpack | 프로세스와 IPC 둘 다 0 | 높음(추정): 비용이 호출당이 아니라 로드 1회(스캔도 1회). `.node` 서명·차단 여부 미확인 |
| ④ 클라이언트 경량화(작은 exe, 스냅샷) | 낮음 | 낮음(서명 필요) | 런타임 초기화. **보안 제품의 프로세스당 고정 비용은 못 줄임** | 보조 수단. 서명(Microsoft 권고)은 효과 가능성이 있으나 사내 제품에서 미확인 |
| ⑤ 호출 줄이기(배칭, 디바운스, 감시) | 낮음~중간(감시 유실, 낡은 캐시) | 낮음 | 호출 횟수에 비례 | 높음. 어떤 방식과도 겹쳐 쓸 수 있음. 이득은 실측 근거가 약함 |
| ⑥ 도구 교체(jj, Sapling) | 호환성(hook, submodule, LFS), 교차 사용 | **큼**: 팀 전체의 도입 | 로컬 명령 1 프로세스(git 호출 일부) | 낮음: 도입 비용 대비 호출 절감이 불명확 |

### 8.2 우리 상황(Windows, 보안 제품, Electron 앱, git)에 대한 권고

아래는 제안(추정)이다. 근거 자료와 이 프로젝트의 가정에서 도출했으며, 결정은 사내 측정 이후에 한다.

**한 줄 결론: Electron 앱 하나가 주 호출자라면 공유 데몬이 첫 번째 선택이 아니다. 호출 수 줄이기, 앱이 수명을 쥐는 장수 helper, 프로세스 안 애드온을 먼저 보고, 데몬은 호출자가 여럿일 때 추가한다.**

1. **먼저 할 것(구현 비용이 가장 낮고 제품이 필요 없음)**
   - `cmd\git.exe` 래퍼와 `.cmd` shim을 피하고 실제 `git.exe` 절대 경로를 `shell:false`로 부른다(4.1, 4.2절 근거).
   - 호출 합치기: `status --porcelain=v2 --branch --show-stash`, `for-each-ref --format`, `cat-file --batch`(6절). 백그라운드는 `--no-optional-locks`/`GIT_OPTIONAL_LOCKS=0`, `--untracked-files=no`.
   - 디바운스·스로틀과 파일 감시(`@parcel/watcher`)로 폴링을 대체하고 감시 유실 시 전체 재확인(VS Code 방식, 6절).
   - 이 단계의 효과는 호출 수로 계산할 수 있다(`T ≈ N_proc × c_proc + ...`, DESIGN의 비용 모델).
2. **앱이 소유하는 장수 helper(데몬이 아닌 길 1)**: Electron 앱이 자식 프로세스 하나를 stdio 파이프로 띄우고 그 위에 우리 프로토콜을 얹는다. Bazel worker, LSP, esbuild, Gitaly의 catfile worker와 같은 모양이다.
   - 이점: 발견·포트·pid 파일·버전 협상이 필요 없고(앱 번들과 helper가 한 몸), 부모가 죽으면 파이프 EOF로 helper가 끝나 고아가 안 생기며(LSP도 부모 감시를 둔다, 2.2절), 보안 제품의 프로세스 생성 비용은 앱 시작 시 한 번이다.
   - 한계: 호출자가 앱 하나일 때만 성립한다. helper가 앱마다 하나씩 뜬다.
3. **프로세스 안 애드온(데몬이 아닌 길 2)**: napi-rs 애드온이 읽기 명령의 직접 처리 경로를 제공한다. IPC와 프로세스가 둘 다 0이다. DESIGN의 "IPC를 뺀 상한" 측정이 바로 이 경로의 상한이다.
   - 이점: 비용이 호출당이 아니라 로드 1회다. Node-API는 ABI가 안정적이다(4.1절). 라우터와 폴백 설계를 그대로 쓸 수 있다.
   - 위험: 호스트와 크래시 영역 공유(그래서 `utilityProcess`나 worker로 격리한다, VS Code의 패턴), asar unpack, 서명, 플랫폼별 패키지. 정상 `.node`에 대한 보안 제품 반응은 미확인이다.
   - Node에서 git을 프로세스 없이 부르는 유지되는 공개 라이브러리는 못 찾았으므로(4.1절) 직접 만들어야 한다.
4. **공유 데몬(`gitd`)은 호출자가 여럿일 때**: pwsh 함수, 셸, 에이전트, 다른 앱이 같은 데몬을 쓸 때만 값이 있다. 이때도 얇은 exe 클라이언트는 프로세스 1개가 남으므로 프로세스 없는 호출자(Node, 직접 pipe 접속)가 아닌 곳에서는 이득이 없다(R1 `chg`와 같은 결론). Turborepo가 데몬을 걷어낸 사례는 "데몬 경유와 직접 경로를 같은 호출열로 비교 측정하라"는 경고로 읽는다.
5. **하지 않을 것**: jj/Sapling 도입(7절), Dev Drive나 제외 설정에 의존(정책이 우선하고 서드파티 제품에는 적용되지 않을 수 있음, 5절), CRaC·GraalVM 등 Linux/JVM 중심 기법.
6. **측정으로 가를 질문**(R2 프로브에 추가할 것):
   - 사내 PC에서 (a) 서명한 작은 exe, 서명하지 않은 같은 exe, (b) `cmd\git.exe`와 `mingw64\bin\git.exe`, (c) 같은 Node 프로세스에서 `net.connect('\\\\.\\pipe\\...')` 왕복, (d) 애드온 로드 1회와 호출, 각각의 시간. 반복 실행에서 보안 제품이 캐시하는지(첫 실행 대 반복)도 따로 본다.
   - 서명이 비용에 영향을 주는지는 사내 제품에서만 알 수 있다(Microsoft의 권고는 Defender 기준).

### 8.3 상주 서버가 공통으로 겪은 운영 문제와 처음부터 넣을 장치

| 문제 | 겪은 사례 | 제품화 때 넣을 장치(제안) |
|---|---|---|
| 클라이언트·daemon 버전/설정 불일치 | Gradle(키 불일치 시 새 daemon), Nx(버전·lockfile 해시를 20 ms마다 확인), Turborepo(hello 협상 후 kill·재시작), Buck2(해시), dmypy(`restart` 응답), sccache·prettierd(협상 없음: 혼란스러운 오류, 낡은 daemon #303) | 요청마다 프로토콜·빌드 ID를 보내고 불일치면 클라이언트가 폴백하거나 새 daemon으로 교체. 사용자별·버전별 pipe 이름(MSBuild, Roslyn처럼 해시 포함) |
| 고아·좀비 daemon | Nx(#15550, #32438), Kotlin daemon, eslint_d(#199), Pants CI, Gradle("disappeared unexpectedly") | 유휴 종료(기본값 선례: sccache 10분, eslint_d 15분, Gradle·Nx·Bazel 3시간), 부모 pid 감시(LSP 3초 `kill(pid, 0)`, eslint_d `ESLINT_D_PPID`), `stop`/`status` 명령, 사용자 범위 `killall`(Buck2의 `killall`은 머신 전체여서 반면교사) |
| 메모리 증가·누수 | Gradle(힙 감시), Pants(4 GiB 상한 후 정상 재시작), Nx 20 MB/분, mypy 16 GB, mvnd 7 GB, Watchman 1 GiB | 저장소별 TTL(R1 gitstatus), 메모리 상한 도달 시 요청 사이에 정상 재시작, 시스템 메모리 부족 시 종료(Gradle, Bazel `shutdown_on_low_sys_mem`). 우리 설계는 "요청마다 열고 닫기"여서 첫 판에서는 위험이 작다(DESIGN) |
| Windows 파일 잠금(삭제·업그레이드·clean 실패) | Gradle `build/`, mvnd(jar), Bazel("Access Denied"), Nx(`.node` 잡힘) | 저장소·pack을 요청 사이에 열어 두지 않는다(DESIGN의 캐시 조건과 일치). **daemon 실행 파일은 복사본(tmp)에서 실행해 원본을 교체할 수 있게 한다**(Nx PR #22648, rust-analyzer가 proc-macro DLL을 복사하는 방식을 참고) |
| 상속된 핸들 때문에 호출자가 멈춤 | Bazel #4193(서버가 stdout 파이프 상속), jj #6440(R1) | daemon 기동 시 stdio를 상속하지 않고 분리된 프로세스로 띄운다(sccache는 `CREATE_NO_WINDOW`+`CREATE_NEW_PROCESS_GROUP`, Buck2는 분리 기동). 핸들 상속 차단은 Windows API 수준의 구체 설계가 필요하다(제안, 이번 조사에서 근거 문서는 못 찾음) |
| 낡은 캐시·잘못된 결과 | dmypy #15677, prettierd #303, Watchman `KernelDropped` 재크롤 루프(#1354), Bazel worker의 선언되지 않은 입력, ccache 헤더 누락 | 모를 때는 전체 재검증(R1의 fsmonitor 토큰 원칙), 재크롤에 백오프, 진짜 git과 출력 불일치를 실패로 세는 벤치(DESIGN), `audit` 명령 |
| 방화벽·localhost 차단 | Gradle(ESET, Avast), Nx(샌드박스가 unix 소켓 차단), sccache(TCP 4226) | named pipe 우선, 사용자만 접근하도록 ACL, 원격 클라이언트 거부(Watchman의 `PIPE_REJECT_REMOTE_CLIENTS`). 포트 사용 시 임의 포트와 토큰(eslint_d, Buck2). 연결 실패는 즉시 폴백 |
| 시작 지연과 경합 | sccache(시작 대기 10 s 초과 #3064, 동시 시작), Nx(동시 시작 #29813), Buck2(수명주기 잠금) | 단일 인스턴스 잠금, 시작 타임아웃, 첫 호출은 daemon 시작을 기다리지 않고 폴백. mvnd의 첫 실행이 더 느린 사례(Gizmo 3.24 s)도 참고 |
| daemon이 죽었을 때 빌드·호출이 멈춤 | sccache #2069, #2145 | 모든 요청에 타임아웃(Turborepo 기본 100 ms), 실패 시 진짜 git 실행(sccache `SCCACHE_IGNORE_SERVER_IO_ERROR`, Roslyn의 csc 폴백) |
| 환경·cwd 혼재 | eslint_d(해시에 cwd, 환경 포함), Mercurial `chg`(R1) | GIT_* 변수가 있으면 보내지 않는다(DESIGN과 일치). 호출자 환경을 요청에 싣거나 폴백 |
| 보안: 소켓이 코드 실행 경로 | Nx 문서의 경고, Buck2/Bazel의 인증 토큰·쿠키 | 사용자 전용 ACL, 토큰, 요청의 저장소 루트 검증(Nx는 다른 루트의 메시지를 거부) |
| 크래시 반복 | LSP(180초에 5회 후 재시작 중단) | 재시작 상한과 지수 백오프, 그 뒤에는 폴백 모드 고정 |
| CI·일회용 환경에서 이득 없음 | Nx(CI에서 기본 끔), Turborepo, Pants, MSBuild Server | 환경 변수 하나로 끄는 탈출구(`NX_DAEMON=false`처럼), CI 감지 시 기본 끔 |
| 샌드박스된 에이전트 환경 | Nx 문서(소켓 allowlist 요구) | 소켓 접근이 막히면 즉시 폴백 |

추가로 처음부터 넣을 것(위 표의 합집합에서 도출한 제안):
- 모든 경로에서 "진짜 git으로 폴백"이 항상 가능해야 한다(DESIGN과 일치). 데몬을 죽여도 안전해야 한다(Roslyn 문서의 표현).
- 로그는 파일로, 크기 제한을 둔다(Nx, Turborepo가 로그 파일을 둔다).
- 직접 처리 비율과 폴백 사유를 세는 계측(DESIGN의 `route` 프레임).
- 테스트 매트릭스: 보안 제품이 켜진 Windows, 데몬이 도는 중의 업그레이드, 서로 다른 두 버전의 동시 실행, 소켓이 막힌 샌드박스, 호출자 비정상 종료, 같은 사용자의 여러 세션.

## 9. 미확인 항목

- 사내 보안 제품이 (a) 서명된 exe를 다르게 다루는지, (b) 반복 실행의 비용을 캐시하는지, (c) named pipe·localhost TCP·AF_UNIX에 지연을 주는지(공개 자료 없음), (d) 정상 `.node` 로드를 막는지.
- Windows 시작 시간을 바이너리 크기·DLL 수·`/MT` 대 `/MD`·언어별로 비교한 통제된 공개 측정. Go의 Windows 시작 시간.
- CreateProcess와 NtCreateUserProcess의 비용 비교, libuv의 `CREATE_SUSPENDED`+job object 단계의 실제 비용.
- Gradle daemon이 Windows에서 쓰는 소켓 종류, Buck2의 OS별 전송, mvnd·Turborepo·sccache의 안티바이러스 충돌 보고, Turborepo daemon의 기본 유휴 시간, sccache의 Windows 포트 충돌, eslint_d·prettierd의 Windows 공식 지원.
- MSBuild Server 비활성 환경 변수 이름(문서마다 다름), Bazel·Pants·MSBuild의 공식 daemon 성능 수치.
- Git for Windows ssh의 ControlMaster에 대한 1차 근거(제3자 보고만 확인).
- 장수 `git cat-file --batch`가 pack 교체 뒤에 낡은 결과를 주는지(git 문서에 없음).
- Electron 문서가 Node-API를 권하는지, 애드온 크래시가 메인 프로세스를 죽인다는 공식 문장, macOS 외 서명 요건.
- 애드온·daemon으로 spawn을 바꿔 시간을 줄인 도구의 직접 측정(sharp는 비교가 교란됨).
- jj·Sapling의 대형 저장소 `status`/`log` 대 git 공식 벤치, jj의 Windows 장경로·대소문자·파일 잠금·안티바이러스, Sapling `.git` 모드의 hook, jj 명령당 실제 spawn 수, `but`의 Windows 지원.
- 검색 요약만 본 항목: Atom 스냅샷 50% 단축·426 ms에서 272 ms, Node 스냅샷 40 ms에서 20 ms, JEP 483·JEP 310 수치, Dev Drive의 Visual Studio 25%, FreSH의 PowerShell 벤치, HotOS'19 논문 요지, CRaC의 Windows 동작에 대한 Baeldung 주장.
- 열지 못한 페이지: JEP 483(403), JetBrains 지원 문서(403), Node 스냅샷 블로그(404), Bun 컴파일 문서(404), electron-builder `asarUnpack` 문서(404).
