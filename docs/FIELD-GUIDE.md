# 사내 PC에서 Git 호출 시간 재기

일반 사용자 권한으로 실행한다. 기본 측정에는 `gitd-probe.exe` 하나가 필요하다.
A/B와 IPC에서 데몬을 재려면 같은 릴리스의 `gitd.exe`와 `gitc.exe`도
프로브 옆에 둔다. Git은 평소 사용하는 PATH에 둔다.
Git이 2.44 미만이면 데몬으로 보낸 모든 호출이 `fallback`으로 나온다.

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
