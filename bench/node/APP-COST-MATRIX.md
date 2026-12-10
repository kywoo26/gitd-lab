# #163 Linux 앱 세션 및 status 비용

[#112 기준선](APP-BASELINE.md)과 같은 fixture를 새로 만든다. 작업 트리에는
200파일·1,617디렉터리, index에는 200항목이 있다. best 22건은 clean,
typical 28건은 staged 수정·unstaged 수정·삭제·미추적 파일을 각각 하나씩
포함한다. 두 시나리오에 동일한 브랜치·remote ref·upstream·stash가 있다.
재생은 격리한 사용자 홈, 시스템 Git 설정 제외, `LC_ALL=C`, `TZ=UTC`,
`GIT_OPTIONAL_LOCKS=0`, 정착한 index, 동시성 1을 사용한다.

## #128에서 호스팅 러너 실행

기본 브랜치에 워크플로가 등록된 뒤 측정할 ref에서 수동 실행한다.
다른 워크플로의 job은 `uses: ./.github/workflows/app-cost-matrix.yml`로 같은
커밋의 측정을 호출할 수 있다.

```sh
gh workflow run app-cost-matrix.yml --ref <ref>
gh run download <run-id> --pattern 'app-cost-linux-git-*' --dir .scratch/app-cost-matrix
```

`ubuntu-latest`에서 동적으로 링크한 Git 2.44.0·2.56.0을 검증된 소스
아카이브로 각각 빌드하고 같은 ref의 release gitd 및 spawn-tax를 사용한다.
각 artifact `app-cost-linux-git-<version>`에는 다음 파일이 있다. 러너에서의
업로드 경로는 `.scratch/app-cost-matrix/`다.

- `field-replay.json`에 행별 시간, 인자별 종료 코드·route·출력 일치 여부,
  shim 원본 로그와 status open/stat 카운터가 있다.
- `replay.md`에 세션/프로세스 및 status 표가 있다.
- `metadata.txt`에 실행 커밋, 커널, 도구 버전, 동적 링크 정보와 바이너리·호출열 해시가 있다.

같은 Linux 측정을 로컬에서 다시 실행할 수 있다. `--git`에는 basename이
`git`인 동적 실행 파일을 지정한다.

```sh
cargo build --locked --release -p gitd -p spawn-tax
node bench/node/field-replay.mjs --git "$(command -v git)" --sim-dir target/release \
  --linux-delays --status-io --out .scratch/app-cost-matrix/field-replay.json
```

## 행의 해석

- 세션별로 지연 없는 Git을 먼저 한 번 재생해 기준 출력을 얻는다. 이후
  spawn-tax v1에 open/stat 0, jitter 0, 프로세스 시작 0/300/1,000 ms를 준다.
  각 지연에서 Git spawn, 새 stdio helper, 같은 helper 재사용 순으로 한 세션씩
  잰다. cold 시간은 최초 요청에서 시작하고 기동 비용이 포함된다.
- 프로세스 수는 shim `P` 로그의 실행 이미지 수다. Node는 범위 밖이다.
  typical의 `stash list`가 띄우는 Git 자식 한 개를 포함한다. cold의 시작
  횟수에는 helper 자체와 그 빌드·설치 배치에서 일어난 Git 기동 조회도 들어간다.
- 별도 status 행은 두 시나리오에 포함된 porcelain v2와 v1의 **원래 앱 인자**
  각각을 프로세스 시작 0 ms에서 잰다. 비용 0/0 µs와 open/stat 1,000/100 µs
  조건마다 Git을 한 번 띄우고, 같은 인자로 한 번 예열한 helper에 한 번 요청한다.
  Git은 종료 카운터를, helper는 요청 전후 `SIGUSR1` 누적 카운터 차이를 쓴다.
  helper 기동·예열·스냅샷과 fixture 준비는 status 시간에서 제외된다.
- 시간은 단회 관측이다. stdout·stderr 바이트 또는 종료 코드가 기준과 다르거나
  IPC/계측 검증에 실패하면 해당 시간을 폐기한다. status의 helper 시간은
  예열과 본 요청 모두 native인 경우에만 유효하다.
- open/stat 횟수는 실패한 호출도 포함하는 **shim 훅 진입 수**다. v1은
  `fstat`, `fstat64`, `__fxstat*`의 fd 전용 변형을 세거나 지연하지 않는다.
  직접 syscall로 호출한 `statx`/ `newfstatat` 및 libc 내부에서 심볼 훅을
  우회한 stat 호출도 범위 밖이다. `opendir`과 libc 내부의 디렉터리 열기 역시
  open 카운터에 잡히지 않는다. 따라서 계측 범위 밖의 호출에는 건당 지연이
  추가되지 않으며, 전체 syscall 수나 Windows 파일 접근 단가로 환산할 수 없다.
  [R12b 계측 범위](../../docs/research/R12b-status-sharing.md)
