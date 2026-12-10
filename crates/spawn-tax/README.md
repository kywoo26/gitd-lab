# spawn-tax

Linux에서 보안 프로그램이 프로세스 생성, 파일 열기(`open`), 경로 기반 속성 조회(`stat`)에 건당 비용을 붙이는 환경을 흉내 내는 `LD_PRELOAD` 지연 주입 `cdylib`다. 다른 OS(Windows 등)에서는 빈 crate로 빌드된다.

## 환경 변수 계약

| 변수 | 의미 | 기본값 |
|---|---|---|
| `SPAWN_TAX_PROC_MS` | 프로세스 시작(`.init_array`)마다 넣을 지연 평균(ms) | `0` |
| `SPAWN_TAX_JITTER_PCT` | 지연의 난수 폭(±%, `0..=100`) | `20` |
| `SPAWN_TAX_OPEN_US` | `open`·`openat` 계열 호출마다 넣을 지연(µs) | `0` |
| `SPAWN_TAX_STAT_US` | `stat`·`lstat`·`fstatat`·`statx` 계열 호출마다 넣을 지연(µs) | `0` |
| `SPAWN_TAX_LOG` | 설정 시 시작(`P <pid> <경로>`)·누적 횟수(`O <pid> ...`) 로그 파일 | 미설정 |
| `SPAWN_TAX_AGENT` | 설정 시 v2 검사 에이전트 `AF_UNIX` 소켓 경로(미설정이면 v1 그대로 동작) | 미설정 |

`SPAWN_TAX_AGENT`가 없으면 `O` 줄은 기존 3열(`O <pid> <open 횟수> <stat 횟수>`)을 유지한다. `SPAWN_TAX_AGENT`가 설정되면 `O <pid> <open> <stat> <close> <rename> <pipe> <wait_us> <service_us> <hits> <agent_unavailable>` 10열로 확장된다.

로그 열기는 직접 `SYS_openat` syscall을 사용하므로 지연과 계수에서 빠진다. `O` 줄은 `.fini_array` 기반 최선 노력이며 `exec`·`_exit`에서는 남지 않는다.

`SPAWN_TAX_LOG`가 설정되어 있으면 시작 시 `SA_RESTART` 플래그로 `SIGUSR1` 핸들러를 등록한다. 장수 프로세스(데몬 등)에 `SIGUSR1`을 보내면 카운터를 초기화하지 않고 현재까지의 누적 `O <pid> <open 횟수> <stat 횟수>` 줄을 한 줄 기록하므로, 요청 경계 전후의 차분으로 요청별 횟수를 잴 수 있다.

## 사용 예

```bash
cargo build --release -p spawn-tax
LD_PRELOAD=target/release/libspawn_tax.so SPAWN_TAX_PROC_MS=50 SPAWN_TAX_OPEN_US=100 SPAWN_TAX_STAT_US=50 SPAWN_TAX_LOG=/tmp/tax.log git status
```

## 놓치는 경우

- **정적 링크 바이너리**: 동적 링커가 개입하지 않아 `LD_PRELOAD`가 로드되지 않는다.
- **`libc`를 거치지 않는 바이너리**: 비-cgo Go, 직접 `syscall(2)` 또는 인라인 어셈블리는 `open*`·`stat*` 래퍼를 타지 않는다.
- **환경을 비우는 중간 프로그램 및 secure-execution 모드**: `env -i` 등으로 `LD_PRELOAD`를 지우거나 `setuid`·capability 바이너리에서 동적 링커가 변수를 제거하면 전파되지 않는다.
- **`fork`만 하고 `exec`하지 않는 경우**: 생성자는 `exec` 시점에 로드되며 `fork`만으로는 프로세스 지연이 다시 적용되지 않는다.
- **열린 fd 기반 `fstat` 계열**: `fstat`·`fstat64`·`__fxstat`·`__fxstat64`는 이미 열린 fd에 대한 조회라 경로 열기가 없으며 stdio·파이프 호출이 많아 의도적으로 가로채지 않는다.
- **`libc` 내부 비-PLT 호출 및 `exec`·`_exit`**: 내부 직통 호출은 열기·조회를 놓칠 수 있고, 정상 종료 외에는 `.fini_array`의 `O` 줄이 남지 않는다.
- **프로세스의 자체 `SIGUSR1` 핸들러**: 초기화 뒤 자체 `SIGUSR1` 핸들러를 등록하는 프로세스(예: Node inspector)는 shim의 스냅샷 핸들러를 덮어쓴다.

## v2 검사 에이전트 IPC (버전 1)

Linux `AF_UNIX` `SOCK_SEQPACKET`에서 패킷 하나가 메시지 하나다. 정수는 모두 little-endian이다. PID는 연결의 `SO_PEERCRED`에서 얻으며 요청 헤더에는 넣지 않는다.

요청 헤더는 `magic:u16=0x5354, version:u8=1, kind:u8, seq:u32, tid:u32`다. 신원 `id`는 `dev:u64, ino:u64, size:u64, mtime_ns:i64`다. 경로는 `len:u16` 뒤에 NUL 종결자 없는 원시 바이트가 온다.

| kind | 이름 | 본문 순서 |
|---|---|---|
| 1 | PROC_START | `ppid:u32, id, path` |
| 2 | IMAGE | `id, path` |
| 3 | OPEN | `fd:i32, flags:u32, id` |
| 4 | CLOSE_WRITTEN | `fd:i32, id` |
| 5 | PIPE | `path` |
| 6 | BYE | 열기, 닫기, stat, rename, 연결, 대기 합(µs), 서비스 합(µs), agent_unavailable 순의 `u64` 8개 |
| 7 | HELLO_POLICY | 후속 구현용으로 예약 |
| 16 | FLUSH | 없음 |
| 17 | BUMP_GENERATION | 없음 |

응답은 `seq:u32, status:u8, hit:u8, queue_wait_us:u32, service_us:u32`다. 상태는 정상 0, 신원 불일치 1, 에이전트 오류 2이며 적중은 0 또는 1이다. 시간은 `u32::MAX`에서 포화한다. `PROC_START` 응답에는 이어서 `write_scan:u8`(on_close=0, on_next_open=1, off=2), `stat_us:u64, rename_us:u64`가 온다.

`BYE`와 `on_next_open`·`off`의 `CLOSE_WRITTEN`에는 응답이 없다. 동기 요청은 같은 연결에서 응답을 기다린 뒤 다음 동기 요청을 보낸다. `OPEN`과 동기 `CLOSE_WRITTEN`은 응답까지 fd를 열어 둔다. 에이전트는 `/proc/<pid>/fd/<fd>`를 열어 검사하며 `PROC_START`와 `IMAGE`는 경로를 사용한다. `BUMP_GENERATION`은 앞서 받은 작업을 마치고 캐시 세대를 바꾼다. `FLUSH`는 앞서 받은 작업을 마치고 기록과 요약을 저장한 뒤 응답하고 종료한다.

### 에이전트 실행

```bash
env -u LD_PRELOAD -u LD_AUDIT cargo run -p spawn-tax-agent -- <socket> <profile.toml> <log.jsonl>
```

하네스가 만든 임시 디렉터리 안에 socket을 두고, 연결 전에 stdout의 `ready <socket>` 줄을 기다린다. 에이전트는 같은 유효 UID의 연결을 받는다. `FLUSH`를 보내면 로그를 저장하고 socket 경로를 지운다. 검사 비용 0의 예는 [P0′ 프로파일](../spawn-tax-agent/profiles/p0-prime.toml)에 있다. `scan_mbps=0`이면 내용 읽기·해시를 끈다. 양수일 때 `scan_max_bytes=0`은 읽기 크기에 상한을 두지 않는다.

### v2 사용 예

```bash
cargo build --release -p spawn-tax -p spawn-tax-agent
env -u LD_PRELOAD -u LD_AUDIT target/release/spawn-tax-agent /tmp/tax-agent.sock crates/spawn-tax-agent/profiles/p0-prime.toml /tmp/agent.jsonl &
LD_PRELOAD=target/release/libspawn_tax.so SPAWN_TAX_AGENT=/tmp/tax-agent.sock SPAWN_TAX_LOG=/tmp/shim.log git status
```

에이전트가 없거나 연결이 끊기면 shim은 fail-open으로 비용 없이 진행하고 `agent_unavailable`을 센다(연결 시도는 프로세스당 한 번).

### 이 모사가 담지 못하는 것

- **부모 쪽 대기 위치**: Windows 프로세스 생성 콜백은 부모 스레드에서 돌지만, v2 shim은 자식 프로세스의 `.init_array`에서 `PROC_START`를 보내므로 호출 측의 `spawn()` 반환 지연 자체는 재현하지 않는다(띄우고 끝날 때까지의 총시간은 같다).
- **Windows 기본 비용·고유 경로**: NTFS 파일 생성 비용, MSYS2 fork 에뮬레이션, AMSI·PowerShell, 실제 클라우드 평판 왕복(`untrusted_image_ms` sleep으로 대신), 압축 해제·휴리스틱 꼬리, DRM의 stdout 유실 오동작 등은 모사하지 않는다.
- **정적 링크·비-`libc` 호출**: `LD_PRELOAD`가 개입하지 못하므로 정적 링크 바이너리나 직접 `syscall(2)` 호출은 가로채지 못한다.
- **`LD_AUDIT` 미사용**: `la_objopen` 대신 `.init_array`의 `dl_iterate_phdr`와 `dlopen` 훅으로 이미지를 보고한다. `dlopen` 이전에 로드되는 동적 객체는 초기 목록에 잡히지만, 특수한 비-`dlopen` 로드 경로는 놓칠 수 있다.
- **쓰기 의도 fd 표 한계**: 잠금 없는 고정 크기 비트셋(`65,536` fd 미만)을 사용하며 `dup`·`dup2`·`fcntl(F_DUPFD)`로 복제된 fd에는 쓰기 표시를 전파하지 않는다. 또한 libc 래퍼가 아닌 직접 `SYS_close`로 닫힌 뒤 재사용된 fd 번호나 `AF_UNIX` 추상 소켓은 추적하지 않는다.
