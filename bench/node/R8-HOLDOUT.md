# M4 독립 검증 입력 (#135)

[기존 48건](calls-agent-loop.json)은 R8을 바탕으로 12개 호출을 네 번
반복한 과거 설계의 근거다. [#128](https://github.com/kywoo26/gitd-lab/issues/128)에서
기존 48건과 독립 24건의 처리 비율을 각각 기록한다. #112의 best 22건과
typical 28건은 [별도 기준선](APP-BASELINE.md)이다.

| 입력 | 고정 식별자 |
|---|---|
| 기존 48건의 파일을 마지막으로 바꾼 커밋 | `cf81ab4f46b55f14d9ca3ade5d5bff5177e84f04` |
| 기존 48건의 Git blob | `d2654f41b990ec40409c83cc77f15398f6d3ca84` |
| 기존 48건 파일의 SHA-256 | `dd508e501699a86fe8785ab7e44f9bfe75b1bff7927d9fe9f01d0ef203b23522` |
| [독립 24건의 argv와 stdin](calls-r8-holdout.json) 파일의 SHA-256 | `64077cf5f03a8e71775498c1fa0f909583c5fdc9edffe469cd868e689ea69c44` |
| [합성 fixture](app-fixture.mjs)의 커밋 | `f28fe9dd6250820a1ce771f26459ea29771d95e1` |

파일 해시는 Git에 기록된 바이트(LF)를 기준으로 한다.

## 선정 규칙

[R8 3.1절과 3.2절](../../docs/research/R8-node-electron-integration.md#3-호출-패턴-실제-인자할-일-6)의
표를 위에서 아래로 읽고, 각 행에 나열된 순서에서 처음 나오는 새 읽기 호출을
한 건씩 고른다. 기존 48건이나 #112 호출열과 같은 호출은 건너뛴다. 파일 경로만
fixture에 맞게 바뀐 경우도 같은 호출로 본다. 해당 규칙으로 앞선 호출을
건너뛴 곳은 객체 읽기(`ls-tree` 선택), 설정(`--get-all` 선택), 저장소 위치
(`--git-dir`과 공용 디렉터리 조회 선택)다. 3.1절의 status와 refs 전체,
3.2절의 show 행은 기존 입력과 겹쳐 빠졌다.

대괄호로 표시된 옵션과 OS 전용 분기는 생략하고 두 Git 버전이 공통으로 타는
소스 분기를 사용한다. ref와 경로는 합성 저장소의 실제 값으로 채운다.
파일 이력의 절대 경로는 이식성을 위해 저장소 루트 기준 상대 경로로 적었다.
argv의 옵션 순서와 인자 경계는 아래 고정 소스에서 확인했다. 이 표본은
기능별 호출을 한 번씩 실행하며 앱에서 관측된 빈도나 순서를 가정하지 않는다.

- 1–12행은 [VS Code 1.150.0의 git 확장](https://github.com/microsoft/vscode/tree/c1c08d4bc39acf595a956a93846b9cd257d466af/extensions/git/src)에서 가져왔다.
  R8 3.1절의 행 순서를 따르며, 명령별 소스 줄은 같은 절에 있다.
- 13–24행은 [GitHub Desktop release-3.7.2의 git 호출부](https://github.com/desktop/desktop/tree/c8f8c5f2feec88db4ed21510d221a4b9fc8cb9f1/app/src/lib/git)에서 가져왔다.
  R8 3.2절의 행 순서를 따르며, 명령별 소스 줄은 같은 절에 있다.

선정에는 공개 소스, R8, 기존 호출열과 합성 fixture만 사용했다. #128에서는
엔진 작업이 끝난 뒤 이 파일을 그대로 사용한다.

## Fixture와 분모

Git으로 새 합성 저장소를 만들고 전체 호출을 그 루트에서 순서대로 실행한다.
fixture는 `appFixture(cwd, git, env, true)`로 생성하는 #112 typical 상태다.
`main` 위에 커밋 하나가 있는 `topic`이 HEAD이며 `origin/topic`을 추적한다.
파일 200개, 디렉터리 1,617개, stash 한 개와 staged·unstaged·삭제·미추적
변경이 있다. 태그, 서브모듈, 사용자 Git 설정은 없다.

#112 기준선과 같이 외부 Git 환경 변수를 제거한다. `HOME`과 `XDG_CONFIG_HOME`은
같은 빈 디렉터리의 절대 경로, `GIT_CONFIG_GLOBAL`은 그 안의 존재하지 않는
`.gitconfig`, `GIT_CONFIG_NOSYSTEM`은 `1`로 둔다. `LC_ALL=C`, `TZ=UTC`,
`GIT_OPTIONAL_LOCKS=0`을 사용한다. fixture 생성 후 각 JSON 행의 `argv`를
그대로 전달하고, `input`이
있으면 UTF-8 바이트로 쓰고 EOF를 보낸다. 나머지 행은 stdin을 닫는다. 결과는
같은 실행 환경의 Git과 stdout·stderr 바이트 및 종료 코드로 대조하고 route를
기록한다. stdin 때문에 클라이언트에서 바로 Git으로 보낸 경우도 분모에 넣는다.

분모는 **Git 버전·OS·비교군별 24건**이다. Linux의 Git 2.44.0과 2.56.0에서
같은 fixture를 읽어 24건의 세 출력이 서로 일치했다. 8, 9, 20행은 두 버전에서
모두 종료 코드 1이었다. Git 오류, fallback, 불일치와 실행하지 못한 행도 원래
24건에 포함하고 결측 사유를 기록한다.

## #162 재생과 #128 아티팩트

```sh
cargo build --locked -p gitd
node bench/node/coverage-replay.mjs --git /path/to/git --gitd target/debug/gitd \
  --out .scratch/coverage
```

Windows에서는 Git과 helper의 `.exe` 경로를 넘긴다. [Git 버전 행렬](GIT-VERSION-MATRIX.md)의
네 셀은 같은 명령을 실행하며 각 셀의 아티팩트 루트에 `coverage.json`과
`coverage.log`를 남긴다. #128 workflow에서는 Git 버전마다 같은 명령을
호출하고 `coverage.json`을 수집하면 된다. `git-version.txt`에 실행한 커밋과
Git 버전이 있다.

이 재생에서는 두 호출열 모두 위의 dirty fixture에서 실행한다. 기존 48건의
`README.md`도 argv 그대로 전달한다. 합성 저장소에는 그 파일이 없으므로 이
결과는 README가 있는 저장소에서 잰 과거 48건의 결과와 직접 비교할 수 없다.

`coverage.json` 스키마 1은 OS, Git 버전, fixture 이름과 함께 두
`suites`를 보존한다. 각 suite에는 파일명, SHA-256, 고정 분모, 집계와
원래 순서의 호출 결과가 있다. 호출별로 1부터 시작하는 행 번호, argv,
stdin 문자열(있는 경우), spawn과 helper 각각의 route·종료 코드·Base64 출력,
세 항목의 비교 결과와 경로 판정이 담긴다. Node가 stdin 때문에 Git을 직접
실행한 8행은 `fallback` 집계에 포함되고 `stdinBypass`에도 표시된다.
fallback한 호출의 `reason`은 같은 디렉터리와 환경에서 실행한
[`gitd explain`](../../docs/FIELD-GUIDE.md#호출이-fallback한-이유-보기)의 결과이고,
stdin 때문에 데몬에 보내지 않은 호출은 `client` 단계의 `stdin`으로 적는다. suite의
`reasons`는 이유별 개수다. `explain`이 native라고 답하거나 `stage`를 내지 않으면
실행을 실패로 끝낸다.
`daemon`은 Node 클라이언트가 반환한 값이며 전송 복구도 fallback에 포함될 수 있다.
실행 오류는 `error`와 `missing`으로 남기며, fixture 준비 실패 시 suite 전체를
결측으로 남긴다. 불일치, 결측, 예상 밖 경로 또는 24건의 기준 Git 종료 코드가
달라지면 파일을 남기고 비정상 종료한다. 실행 시간은 수집 범위에 포함하지 않는다.

## Linux 확인 결과

엔진 기준 커밋 `f01da61`에서 두 Git 버전 모두 아래와 같았다. stdout,
stderr, 종료 코드 불일치와 결측은 0건이다.

| 호출열 | 직접 처리 / 분모 | Fallback | 기준 Git 비정상 종료 |
|---|---:|---:|---:|
| 기존 48건 | 40 / 48 | 8 | 12 |
| 독립 24건 | 3 / 24 | 21 | 3 |

같은 커밋의 #112 시나리오는 [기존 행렬 명령](GIT-VERSION-MATRIX.md)으로 한 세션씩
실행했다. 아래 프로세스 수는 `agent.started`에서 읽은 Git / gitd 실행 이미지
수다. helper 기동 중의 Git 확인과 typical의 stash 자식 Git도 포함한다.

| Git | 시나리오 | 직접 처리 / fallback | Spawn Git / gitd | Helper Git / gitd |
|---|---|---:|---:|---:|
| 2.44.0 | best 22 | 17 / 5 | 22 / 0 | 7 / 1 |
| 2.44.0 | typical 28 | 17 / 11 | 29 / 0 | 14 / 1 |
| 2.56.0 | best 22 | 17 / 5 | 22 / 0 | 6 / 1 |
| 2.56.0 | typical 28 | 17 / 11 | 29 / 0 | 13 / 1 |
