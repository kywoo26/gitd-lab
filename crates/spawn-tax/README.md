# spawn-tax

Linux에서 보안 프로그램이 프로세스 생성과 파일 열기(`open`)에 건당 비용을 붙이는 환경을 흉내 내는 `LD_PRELOAD` 지연 주입 `cdylib`다. 다른 OS(Windows 등)에서는 빈 crate로 빌드된다.

## 환경 변수 계약

| 변수 | 의미 | 기본값 |
|---|---|---|
| `SPAWN_TAX_PROC_MS` | 프로세스 시작(`.init_array`)마다 넣을 지연 평균(ms) | `0` |
| `SPAWN_TAX_JITTER_PCT` | 지연의 난수 폭(±%, `0..=100`) | `20` |
| `SPAWN_TAX_OPEN_US` | `open`·`openat` 계열 호출마다 넣을 지연(µs) | `0` |
| `SPAWN_TAX_LOG` | 설정 시 시작(`P <pid> <경로>`)·정상 종료(`O <pid> <open 횟수>`) 로그 파일 | 미설정 |

로그 열기는 직접 `SYS_openat` syscall을 사용하므로 지연과 계수에서 빠진다. `O` 줄은 `.fini_array` 기반 최선 노력이며 `exec`·`_exit`에서는 남지 않는다.

## 사용 예

```bash
cargo build --release -p spawn-tax
LD_PRELOAD=target/release/libspawn_tax.so SPAWN_TAX_PROC_MS=50 SPAWN_TAX_OPEN_US=100 SPAWN_TAX_LOG=/tmp/tax.log git status
```

## 놓치는 경우

- **정적 링크 바이너리**: 동적 링커가 개입하지 않아 `LD_PRELOAD`가 로드되지 않는다.
- **`libc`를 거치지 않는 바이너리**: 비-cgo Go, 직접 `syscall(2)` 또는 인라인 어셈블리는 `open`·`openat` 래퍼를 타지 않는다.
- **환경을 비우는 중간 프로그램 및 secure-execution 모드**: `env -i` 등으로 `LD_PRELOAD`를 지우거나 `setuid`·capability 바이너리에서 동적 링커가 변수를 제거하면 전파되지 않는다.
- **`fork`만 하고 `exec`하지 않는 경우**: 생성자는 `exec` 시점에 로드되며 `fork`만으로는 프로세스 지연이 다시 적용되지 않는다.
- **`libc` 내부 비-PLT 호출 및 `exec`·`_exit`**: 내부 직통 호출은 열기를 놓칠 수 있고, 정상 종료 외에는 `O` 줄이 남지 않는다.
