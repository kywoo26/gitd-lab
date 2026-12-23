# 사내 PC에서 Git 호출 시간 재기

일반 사용자 권한으로 실행한다. 기본 측정에는 `gitd-probe.exe` 하나가 필요하다.
A/B와 IPC에서 데몬을 재려면 같은 릴리스의 `gitd.exe`와 `gitc.exe`도
프로브 옆에 둔다. Git은 평소 사용하는 PATH에 둔다.
Git이 2.44 미만이면 데몬으로 보낸 모든 호출이 `fallback`으로 나온다.

## 합성 호출열 한 명령 재생

Git 2.44 이상과 Node.js 24 이상을 PATH에 두고 압축을 푼 폴더에서 실행한다.
Windows에서는 PATH의 Git for Windows 설치에서 실제 Git 실행 파일을 찾는다.
다른 설치를 사용하려면 `--git <실제 git 실행 파일 경로>`를 붙인다.

```sh
node bench/node/field-replay.mjs
```

Linux x64에서 프로세스당 0, 300, 1,000ms를 각각 적용하려면 다음 명령을 실행한다.
묶음의 `sim/`에 있는 동적 helper와 지연 shim을 사용한다. 동적 링크된 Git이 필요하다.

```sh
node bench/node/field-replay.mjs --linux-delays
```

- #112의 best 22건과 typical 28건을 별도의 200파일·1,617디렉터리 합성
  저장소에서 재생한다. best는 깨끗하고 typical에는 staged·unstaged·untracked
  변경이 있다. 설정과 HOME은 합성 저장소용으로 격리한다.
- 각 행은 호출열 한 바퀴다. `git spawn`은 호출마다 Git을 실행한다.
  `cold`는 helper 기동을 포함하고 `warm`은 같은 helper에서 호출열 전체를 다시
  실행한다. 이 구분은 helper의 수명 기준이다.
- 기본 실행의 프로세스 수는 Node가 직접 띄운 Git과 helper의 수다. Git 래퍼나
  helper·Git의 자식은 이 수에 포함되지 않는다. Linux 지연 모드에서는 shim이
  기록한 실행 이미지 수를 표시하므로 Git 버전 검사와 `stash list`의 자식 Git도
  포함한다. 측정 밖의 fixture 생성과 대조용 Git 호출은 두 집계에서 제외된다.
- stdout·stderr 바이트 또는 종료 코드가 다르거나 IPC와 계측에 문제가 있는 행의
  시간은 버리고 명령을 실패로 끝낸다. 표와 `.scratch/field-replay.json`을
  가져온다. JSON에는 Git 버전, 호출별 인자·시간·route·종료 코드·일치 여부가 있고,
  Git 출력 본문과 fixture 경로는 기록하지 않는다. `--out <경로>`로 JSON 위치를 바꿀 수 있다.

## 실행 순서

PowerShell에서 결과를 저장할 폴더로 이동한다. 그 폴더와 임시 디렉터리는
측정 대상 저장소 밖에 둔다. 실행 중에는 대상 저장소를 편집하거나 다른 Git 작업을
돌리지 않는다. 아래 예시에서 exe를 둔 폴더와 대상 저장소 경로를 바꾼다.

```powershell
$probe = 'C:\Tools\gitd-probe.exe'
$repo = 'C:\work\cargo'
& $probe --out probe.json | Tee-Object probe.txt
& $probe calibrate --out calibrate.json | Tee-Object calibrate.txt
& $probe ab --repo $repo --out ab.json | Tee-Object ab.txt
```

임시 디렉터리를 바꾸려면 각 명령에 `--dir <이미 있는 디렉터리>`를 붙인다.
프로브는 그 아래에 전용 임시 디렉터리를 만들고 실행이 끝나면 지운다.
`calibrate`와 `ab`의 출력 파일 이름은 새 이름을 사용한다. exe 위치는
`--gitd <경로>`, A/B의 `--gitc <경로>`로 바꿀 수 있다.
A/B는 읽기 중 쓰기를 유발할 수 있는 외부 필터나 변환 설정을 발견하면 중단한다.
파일 감시가 활성화된 경우 status·diff 호출에서만 끄고 결과의
`fsmonitor_disabled_for_reads`에 표시한다.

완료되면 세 JSON과 세 표 파일을 가져온다. 표와 JSON에는 사용자·호스트 이름,
저장소 경로, Git 출력 본문이 없다. 지원하는 인코딩 이름과 불리언 설정만 값으로 기록한다.

## 호출이 fallback한 이유 보기

대상 저장소의 작업 디렉터리에서 앱이 쓰는 Git 인자를 `gitd explain` 뒤에 그대로 붙인다.
데몬을 띄우거나 데몬에 연결하지 않고, 이 프로세스에서 데몬과 같은 코드로 한 번 판정한다.

```powershell
& 'C:\Tools\gitd.exe' explain log -n 20 --format=%h
```

```json
{"route":"fallback","stage":"arguments","command":"log"}
```

직접 처리할 수 있으면 `{"route":"native"}`다. fallback이면 처음 걸린 단계 하나만 나오므로,
고친 뒤 다시 실행하면 다음 이유가 나올 수 있다. 단계는 아래 순서로 확인한다.

| `stage` | 함께 나오는 필드 |
|---|---|
| `environment` | `names`: 직접 처리할 수 없게 하는 환경 변수. 이름이나 값이 UTF-8이 아니면 빈 배열 |
| `arguments` | `condition`: `global-option`(명령 앞의 옵션을 지원하지 않음), `unregistered-command`(등록된 명령이 아님). 등록된 명령인데 인자 조합을 지원하지 않으면 대신 `command`: 명령 이름 |
| `git-version` | `version`: PATH의 Git이 2.44 미만일 때 그 버전. 확인하지 못했으면 `null` |
| `repository` | `condition`: `not-opened`(저장소를 찾거나 열지 못함. SHA-256 저장소도 지금 빌드에서는 여기서 걸린다), `untrusted`(소유자가 다름), `bare`, `promisor-remote`(`remote.*.promisor`나 `remote.*.partialclonefilter` 키가 있음. 키만 보므로 값이 `false`이거나 partial clone이 아니어도 걸린다), `object-format`(열렸지만 SHA-1이 아님), `ref-storage`(reftable 등), `alternates`, `discovery`(Git이 다른 `.git`을 먼저 찾거나 작업 트리가 현재 디렉터리의 상위가 아님), `git-dir`(`.git`의 구조나 HEAD), `packed-refs`, `inside-git-dir`(작업 트리가 필요한 명령을 `.git` 안에서 실행. 이 조건만 `config` 다음에 본다) |
| `config` | `names`: 허용하지 않는 키나 값이 있는 설정 키. 설정 파일을 Git과 같게 읽었는지 확인하지 못했으면 대신 `condition`: `files` |
| `command` | `command`: 명령 이름. 명령 안에서 걸린 조건은 나오지 않는다 |

- 출력에는 환경 변수와 설정의 값, 넘긴 인자, 경로, 저장소 내용이 들어가지 않는다. 사용자가
  정한 글자는 환경 변수 이름과 설정 키의 마지막 부분뿐이다. URL, 경로, 브랜치 이름이 올 수
  있는 설정의 가운데 부분은 `url.*.insteadof`처럼 `*`로 가린다. 가져오기 전에 이름을 확인한다.
- 빈 `GIT_SSH_COMMAND`는 환경 변수지만 그 값이 덮어쓰는 설정 키 `core.sshcommand`로 나온다.
- 클라이언트가 데몬에 보내지 않은 이유(`GITD_DISABLE`, stdin, 터미널 출력)는 나오지 않는다.
- 공유 데몬은 처음 뜰 때의 환경과 처음 확인한 Git 버전으로 판정한다. `explain`은 native인데
  실제 호출이 fallback하면 데몬을 띄운 환경이 지금과 다른지 확인한다.
- 판정했으면 결과와 관계없이 종료 코드는 0이다. 저장소를 바꾸지 않는다.

## 표 읽기

- 텍스트 표는 ms, JSON은 정수 ns 단위다. 첫 회는 그 행의 첫 표본이며,
  중앙값과 p90은 이후 표본을 요약한다.
- A/B의 바퀴 하나는 [호출 목록](../bench/node/calls-agent-loop.json) 48건이다.
  호출 번호는 목록에서 각 형태가 처음 등장한 순서다.
  네 바퀴를 돌리며 바퀴마다 먼저 실행할 방식을 바꾼다.
  `gitc`의 데몬은 측정 전에 기동하고, stdio helper 기동은 첫 호출에 포함한다.
  `native`는 직접 처리, `fallback`은 Git으로 넘긴 호출, `git`은 Git 실행이다.
  실행 파일이 빠진 방식은 건너뛴다.
- A/B는 PATH의 Git과 종료 코드 및 stdout·stderr 바이트를 비교한다. 불일치한
  표본은 통계와 합계에서 빠진다. 불일치가 있는 방식의 바퀴 합계는 부분 합계다. 배수는 같은 호출의 PATH Git 경과 시간으로 나눈 값이다.
  마지막 줄은 네 바퀴에서 직접 처리되고 출력이 일치한 호출만 합산한다.
- `calibrate`의 파일 행은 파일을 쓰고 닫은 직후와 이어서 두 번째로 여는 시간을 잰다.
  `wall/child`는 자식 묶음의 시작부터 마지막 종료까지의 벽시계를 자식 수로 나눈 값이다.
  IPC는 새 연결의 신원 확인과 새·재사용 연결의 요청/응답을 각각 잰다.
  재사용 연결도 첫 요청 전에 서버 신원을 확인한다.
