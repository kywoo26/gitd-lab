# R13 · 상주 Git으로 재생할 수 있는 읽기 호출

[#110의 best 22건과 typical 28건](https://github.com/kywoo26/gitd-lab/issues/110)을 대상으로, 앱이 보낸 인자를 바꾸지 않고 호출마다 새 OS 프로세스를 만드는 비용을 피할 수 있는지 조사했다. 판정 기준은 같은 cwd와 환경에서 stdout·stderr의 바이트와 종료 코드가 진짜 Git과 같거나, 출력 전에 호출자에게 fallback하는 것이다. [설계](../DESIGN.md) · [전송 규약](../PROTOCOL.md)

| 방법 | 판정 | #110에서 얻는 것 |
|---|---|---|
| Git 본체를 라이브러리로 링크 | **안 된다** | 조사한 공개 인터페이스로 실행할 수 있는 호출은 0건이다. 내부 builtin을 직접 부르면 요청 사이의 격리와 오류 복구를 제품이 떠맡는다. |
| 컴파일된 Git을 요청마다 새 Wasm 인스턴스에서 실행 | **더 확인할 것** | 서로 다른 builtin을 원래 argv로 실행할 후보이다. Windows용 Git과 출력을 대조한 형태는 0건이다. |
| Git 자체의 장기 실행 모드 | **된다, 객체 읽기의 일부** | 정상 저장소의 HEAD와 일반 blob은 한 프로세스에서 반복 조회할 수 있다. best의 status·ref 목록·history와 typical의 추가 6건까지 처리하는 요청 루프는 확인되지 않았다. |

## Git 본체를 링크할 때의 호출 경계

Git v2.56.1에서 Rust 바인딩이 내보내는 심볼은 설정 집합과 user-agent 함수다. #110의 가장 간단한 요청인 `rev-parse HEAD`에도 저장소 발견, ref 해석, 출력이 필요하다. 공개 헤더에는 이를 실행하는 진입점이 없다. Git 내부의 `libgit.a`와 builtin을 같이 링크하는 방안은 별도다. CLI의 `run_builtin`이 저장소를 설정하고 프로세스의 출력 스트림을 사용한다. 오류 경로의 `die`는 프로세스를 끝낼 수 있다. 따라서 요청을 한 스레드에서 차례대로 실행해도 잘못된 첫 요청 뒤에 두 번째 저장소의 HEAD를 답할 수 있다는 보장이 없다. 전역과 정리 루틴의 조사는 R2a §4에 있다. [공개 헤더](https://github.com/git/git/blob/v2.56.1/contrib/libgit-sys/public_symbol_export.h) · [builtin 실행](https://github.com/git/git/blob/v2.56.1/git.c) · [R2a](R2a-git-internals.md)

## 요청별 인스턴스가 해결하는 부분

상주 helper가 Wasmtime의 컴파일된 모듈과 미리 해석한 import를 보관하고, 요청마다 새 Store·인스턴스와 전용 argv·환경·stdio·디렉터리 핸들을 준다고 가정한다. 그러면 Git의 C 정적 변수와 선형 메모리를 요청과 함께 폐기할 수 있다. 호스트가 게스트의 종료 상태와 trap을 받아 출력 전달 여부를 정해야 한다. 인스턴스가 파일에 남긴 변경은 메모리를 버려도 남으므로 읽기 전용 조건과 외부 프로그램이 필요한 설정의 사전 판정은 여전히 필요하다. 요청마다 런타임 CLI를 실행하면 프로세스 비용을 다시 낸다. [Wasmtime InstancePre](https://docs.wasmtime.dev/api/wasmtime/struct.InstancePre.html) · [WASI 컨텍스트](https://docs.wasmtime.dev/api/wasmtime_wasi/struct.WasiCtxBuilder.html) · [R7](R7-spawn-avoidance-catalog.md)

실제 포팅 사례를 구분해야 한다. 공개된 wasm-git은 libgit2 기반이라 upstream Git builtin의 출력 호환성을 입증하지 않는다. 컴파일을 재사용할 수 있다는 사실만으로 Git for Windows의 드라이브 경로 표기, 대소문자·symlink 처리, 시스템 설정 위치, 파일 시각 해상도까지 재현되는지도 알 수 없다. 특히 gitdir 파일로 연결된 worktree나 저장소 밖의 설정 include는 게스트에 보이는 디렉터리에 따라 결과가 바뀐다. [wasm-git의 빌드 대상](https://github.com/petersalomonsen/wasm-git) · [R10의 바이트 호환 조건](R10-gitoxide-deep-dive.md) · [R12의 Windows status 조사](R12-windows-status.md)

후속 판정에 필요한 최소 실험은 upstream Git 한 버전을 빌드해 같은 helper에서 저장소 A의 정상 HEAD, A의 없는 경로, 저장소 B의 HEAD를 연속 실행하는 것이다. 세 응답과 helper 생존을 확인한 뒤 Windows 러너의 linked worktree에서 경로 조회와 dirty status를 설치된 같은 버전의 Git과 대조한다. 출력이 일치한 경우에만 첫 호출과 예열 후 인스턴스 생성·파일 접근·전체 재생 시간을 나눠 잰다. 이번 조사에는 해당 빌드나 측정 결과가 없다.

## 장기 실행 모드와 호출열의 대응

| #110의 호출 | 장기 실행 Git이 제공하는 결과와 추가로 필요한 일 |
|---|---|
| `rev-parse HEAD`, `show <rev>:<path>`, `cat-file -e` | `cat-file --batch-command -Z`의 `info`는 OID·종류·크기를, `contents`는 본문도 준다. 유효한 HEAD, 일반 blob 본문, 존재 확인 성공을 변환할 수 있다. 없는 경로의 진단은 아래와 같이 fallback해야 한다. |
| `rev-parse --show-toplevel`·`--absolute-git-dir`, `symbolic-ref --quiet --short HEAD` | 객체 헤더에는 작업 트리 경로, gitdir 경로, HEAD의 심볼릭 ref 이름이 없다. detached HEAD도 같은 OID를 가질 수 있다. |
| `for-each-ref`의 short·symref·HEAD·upstream 포맷 | `--stdin`은 한 번의 명령에 쓸 ref 패턴을 EOF까지 모은다. 호출마다 포맷·패턴을 바꾸고 별도 종료 상태를 받는 프로토콜이 없다. [v2.56.1 입력 루프](https://github.com/git/git/blob/v2.56.1/builtin/for-each-ref.c) |
| `log` 단건·범위·reverse, `merge-base --is-ancestor`, `rev-list --count`·`--parents` | commit 본문은 읽을 수 있다. 부모 순회, 범위·순서, subject 포맷, 조상 판정의 종료 코드까지 계산하려면 별도 엔진이 필요하다. [R2a §3](R2a-git-internals.md) |
| status v1·v2, diff 이름·본문·cached, `ls-files` stage·others | index와 작업 트리의 현재 상태가 입력이다. fsmonitor는 변경 경로를 제공하고, `diff-tree --stdin`은 tree 비교를 처리한다. 어느 쪽도 이 호출의 index·작업 트리 비교 결과를 반환하지 않는다. [R2a §2–3](R2a-git-internals.md) · [#83](https://github.com/kywoo26/gitd-lab/issues/83) |
| `ls-tree -r --name-only -z`, `stash list` | tree 본문에서 재귀 순서와 경로 출력을 만들 수는 있으나 조합 로직이 필요하다. stash 열거와 포맷에는 reflog가 필요하다. |
| 본문에서 별도로 언급한 `cat-file --batch`, `grep` | 전자는 호출자 자체가 stdin으로 객체를 여러 개 질의한다. 후자는 검색 범위와 정규식 처리까지 필요하다. #110 조율 결정대로 둘 다 호출자 Git이 맡는다. |

### 같은 batch 세션에서 확인한 성공과 실패

Linux에서 이 저장소의 Git 2.44.0과 2.56.0으로 각각 확인했다. 다음 입력은 한 프로세스에 세 요청을 보낸다. `-Z`는 입력과 출력의 구분자를 NUL로 정한다. [git-cat-file](https://git-scm.com/docs/git-cat-file)

~~~sh
printf 'info HEAD\0contents HEAD:AGENTS.md\0info HEAD:no-r13-file\0' |
  git cat-file --batch-command -Z
~~~

두 버전 모두 첫 헤더의 OID에 LF를 붙이면 `git rev-parse HEAD`와 같았다. 둘째 헤더의 크기만큼 읽은 5,955바이트는 `git show HEAD:AGENTS.md`의 stdout과 같았다. 셋째 응답은 `HEAD:no-r13-file missing` 뒤에 NUL이 왔고 세션의 stderr는 비었으며 EOF 뒤 종료 코드는 0이었다. 별도로 존재하지 않는 경로에 `git cat-file -e HEAD:__r13_missing__`을 실행하면 stdout은 비고 stderr에는 `fatal: path '__r13_missing__' does not exist in 'HEAD'`와 LF가 오며 종료 코드는 128이었다. batch의 missing은 호출자에게 그대로 전달할 수 없다.

따라서 best에서 이 방식의 후보는 정상 HEAD 1건, 존재하는 경로의 확인 1건, 일반 blob 읽기 2건이다. typical의 추가 6건에는 후보가 없다. 이는 객체 입력이 맞는 경우의 후보 수다. helper 재사용 중 설정·ref 변경, 손상된 객체의 진단, Windows의 외부 repack 뒤 이전 pack 삭제까지 확인하기 전에는 4건을 새 native 실적으로 셀 수 없다. 또한 현재 운영 데몬은 요청 중에 프로세스를 띄우지 않으므로, 풀을 도입하려면 기동과 폐기 비용도 별도로 검증해야 한다. M4에서 #110 전체를 덮는 근거는 여전히 조각별 읽기 엔진과 원래 Git으로의 fallback이다. [R8 §6](R8-node-electron-integration.md) · [#110 조율 기록](https://github.com/kywoo26/gitd-lab/issues/110)
