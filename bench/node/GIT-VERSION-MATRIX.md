# Git 버전 교차 검증 (#148)

`kywoo26/gitd-lab`의 Actions에서 **bench**를 수동 실행하고 **Run the Git version
matrix (2.44 and 2.56 on Ubuntu and Windows, 2.98 on Ubuntu)**를 선택한다. 검증할
브랜치나 태그를 `--ref`로 지정한다. 버전 목록도 그 ref의 workflow에서 읽으므로,
2.98.0은 #268이 들어간 ref에서만 돈다. `v0.2.0`에서 `v0.4.0`까지의 태그는 2.44.0과 2.56.0만 돌린다.

```sh
gh workflow run bench.yml -R kywoo26/gitd-lab --ref main -f git_versions=true
```

다섯 셀은 [kernel.org의 Git 소스 배포본](https://www.kernel.org/pub/software/scm/git/) 또는
[Git for Windows의 MinGit 배포본](https://github.com/git-for-windows/git/releases)에서
SHA-256을 고정한 2.44.0, 2.56.0과 2.98.0을 작업별 `.scratch`에 준비한다. 2.98.0은
Git for Windows 정식판이 아직 없어 Ubuntu에서만 돌린다. Windows는
배포본 안의 Git 본체를 사용한다. CI는 PATH에서 선택된 실제 경로와 전체 버전 문자열을
검사하고 대상 커밋과 함께 기록한다. Git for Windows의 버전 접미사는 두 판 모두
`.windows.1`이다.

각 셀의 `git-version-<os>-<version>` 아티팩트에 버전 정보, `engines.log`,
`replay.log`, best·typical 각각의 `results.json`과 `summary.md`가 있다. 재생은
[#112 fixture와 호출열](APP-BASELINE.md)에서 Git과 stdio helper의 stdout·stderr
바이트와 종료 코드를 비교한다. 호출마다 route를 남기며, 바이트·종료 코드 불일치나
IPC 우회가 있으면 해당 셀이 실패한다. 엔진 시험은 기존 생성식과 fixture에서
기대 route 및 출력을 확인한다. 엔진 fixture는 빈 시스템 설정 파일을 써서
MinGit에 번들된 호스트 Git 설정의 include를 배제한다. Git이 reftable 초기화를 지원하지 않는다고 명시적으로
거부한 경우 해당 fixture를 건너뛴다. 지원되는 Git에서는 fixture를 실행해 fallback을
확인한다.

로컬 재생에서는 정확한 Git 경로를 지정한다. Ubuntu 셀은 추가로
`--profile bench/profiles/p0x.toml --preload target/debug/libspawn_tax.so`를 사용해
각 세션의 모드별 `agent.started`에 실행 이미지 수를 남긴다.

```sh
cargo build --locked -p gitd -p spawn-tax -p spawn-tax-agent
node bench/node/app-baseline.mjs --git /path/to/git --gitd target/debug/gitd \
  --out .scratch/git-matrix-results --sessions 1 \
  --profile bench/profiles/p0x.toml --preload target/debug/libspawn_tax.so
```

## 로컬 실측

Linux에서 `5413fdc`의 helper로 한 세션씩 재생했다. C0는 호출마다 Git을 띄우고
C2는 세션마다 helper를 띄운다. 프로세스 수는 shim으로 센 Git / gitd 실행 이미지
수이며 helper 기동과 Git 자식 실행을 포함한다. 두 버전 모두 세 출력의 불일치와
IPC 우회는 0건이었다.

| Git | 호출열 | C2 직접 처리 / fallback | C0 Git / gitd | C2 Git / gitd |
|---|---|---:|---:|---:|
| 2.44.0 | best 22 | 4 / 18 | 22 / 0 | 20 / 1 |
| 2.44.0 | typical 28 | 4 / 24 | 29 / 0 | 27 / 1 |
| 2.56.0 | best 22 | 4 / 18 | 22 / 0 | 19 / 1 |
| 2.56.0 | typical 28 | 4 / 24 | 29 / 0 | 26 / 1 |

두 시나리오에서 직접 처리한 호출은 `rev-parse HEAD`, 두 `status`, 단일 커밋
`log`이다. typical의 Git 자식 한 건은 `stash list`에 들어 있다.
별도 경로의 2.44.0과 시스템 경로의 2.56.0은 기동 시 설정 조회 횟수가 달랐다.
이 차이는 [#112 기준선](APP-BASELINE.md#v010-실측)에서도 관찰됐다. 릴리스 후보의
처리 건수는 해당 ref에서 생성한 아티팩트에서 확인한다.
