# gitd-lab

프로세스 생성과 파일 열기에 건당 비용이 붙는 환경(보안 프로그램이 개입하는 Windows)에서 git 작업 비용을 줄이는 구조를 Rust 시제품으로 만들고 A/B 벤치로 평가한다. 주 수요처는 git 호출이 많은 Electron(Node) 앱이다. 실증이 잘 되면 사내 제품으로 발전시킬 것이므로, 범위는 좁게 잡되 정확성과 시험은 제품 수준으로 한다. 하지 않기로 한 것은 `docs/DESIGN.md`의 "하지 않는 것" 절에 있다.

- 설계: `docs/DESIGN.md` · 조사: `docs/research/` · 남은 일: 열린 이슈 · 최종 보고: `docs/report/` (GitHub Pages) · 현장 측정: `docs/FIELD-GUIDE.md`

## Commands

- 검사는 `cargo xtask <subcommand>`로 돌린다. hook과 같은 명령을 쓰므로 검사 기준이 일치한다. 인자 없이 `cargo xtask`를 실행하면 단계별 검사와 subcommand가 나온다. 새 clone에서는 `cargo xtask setup`으로 hook을 한 번 켠다(worktree는 같은 설정을 쓴다).
- 편집 중 검사: `cargo xtask quick` (fmt 검사, clippy, library 단위 시험. 수 초 안에 `xtask: quick ok`로 끝난다). compile 확인도 이것으로 한다. hook과 같은 build cache를 쓰기 때문이다. 완료 검사는 Verifying your work에 있다.
- 시험 하나만: `cargo nextest run -p <crate> <시험_이름>` (doctest는 `cargo test --doc -p <crate> <시험_이름>`). gitc의 데몬 시험은 nextest와 `cargo test -p gitc <시험_이름>` 모두 현재 소스의 gitc와 gitd를 사본별로 함께 빌드한다. 다른 사본의 시험 실행 파일이 재사용돼 중단되면 `--target-dir .scratch/gitc-target`으로 이 사본 전용 target을 지정한다. 작업 중에는 고치거나 새로 쓴 시험만 이렇게 돌리고, 전체 시험은 작업을 마칠 때 돌린다. 전체 시험은 진짜 git을 돌리는 통합 시험까지 실행해 시험 하나보다 훨씬 오래 걸린다.
- `config_values`는 기본 실행에서 키와 값마다 form 하나를 순번으로 대조한다. 전체 조합은 별도 Ubuntu CI job이나 `GITD_CONFIG_VALUES_FULL=1 cargo test --locked -p gitd --test config_values`로 돌린다.
- 시험이나 대조 함수를 바꿔 검증력이 줄지 않았음을 보여야 하면, Linux에서 변경 전후 커밋마다 `python3 bench/test-inventory.py <commit> > .scratch/<이름>.tsv`로 실제 대조 목록을 기록해 `diff`로 비교하고, `python3 bench/test-faults.py <commit>`으로 결함을 넣어 본다. 절차와 이유는 각 스크립트 머리말에 있다. crate 단위 확인은 `cargo xtask mutants <crate>`다.
- 측정이 아니면 `--release`로 build하거나 시험하지 않는다. release build는 따로 처음부터 compile해 오래 걸리고 hook과 같은 build cache를 쓰지 않는다.
- 서식: hook은 서식을 검사만 한다. 고칠 때는 사용자 변경과 stage 상태를 먼저 보고 `cargo xtask fmt`를 돌린 뒤, diff를 읽어 이번 변경에 필요한 부분만 stage한다. stage하지 않은 편집까지 고칠 수 있기 때문이다. 무관한 기존 서식 수정은 별도 커밋으로 둔다.

## Conventions

- 이슈 1개 = 세션 1개 = PR 1개. 이슈의 완료 조건만 구현한다. PR이 400줄 안팎을 넘을 것 같으면 멈추고 이슈에 쪼갤 안을 댓글로 남긴다.
- 범위와 완료 조건은 구현 전에 이슈 본문에 적는다. 이슈 본문이 그 변경의 합의 기록이다. 이슈 없이 하는 작은 수정(오탈자, 정할 정책이 없는 한 줄 고침)은 PR 본문에 목표와 합격 조건을 적는다.
- 계획(바꿀 파일, 순서)은 커밋하지 않는다. 무엇을 했는지는 PR 본문이 말한다. 이슈가 정하지 않은 설계 선택이 나오면 이슈에 적고, 되돌리기 어려운 선택(규약 형식, 호환성)은 사용자에게 올린다. 바뀐 지금의 사실은 현행 문서(`docs/DESIGN.md`, `docs/PROTOCOL.md`, 이 파일)를 같은 PR에서 고친다.
- 과설계하지 않는다. 이슈가 요구하지 않은 추상화, 설정 옵션, 미래 대비 코드는 넣지 않는다.
- 새 의존성은 계속 관리할 코드와 license를 늘린다. `cargo add`로 더하고 PR 본문에 더한 항목, 이유, 검토한 대안을 적는다. 그 license가 `deny.toml`의 허용 목록에 없으면 목록에 더하기 전에 사용자에게 묻는다. binary를 공개 배포하므로 copyleft license는 배포 조건을 바꾼다.
- toolchain을 올릴 때는 별도 변경으로 `rust-toolchain.toml`과 `Cargo.toml`의 `rust-version`에 새 version을 적고, 그 때문에 생긴 lint 오류와 서식 차이도 그 변경에서 고친다. 다른 변경과 섞이면 어느 쪽이 error를 냈는지 가리기 어렵다.
- 의존성, 도구, GitHub Action은 최신 안정판을 쓴다. 더하기 전에 `cargo search <crate> --limit 1`이나 릴리스 페이지에서 최신 버전을 확인하고, 기억에 있는 버전을 그대로 적지 않는다. API는 그 버전의 문서로 확인한다.
- 브랜치는 `<이슈번호>-<짧은-이름>`, PR 본문에는 `Closes #N`, 한 일, 검사 결과를 적는다.
- 이슈는 적힌 완료 조건을 모두 채웠을 때만 닫는다. 일부만 해결했으면 `Closes` 대신 `Refs #N`으로 이어 두고 이슈에 남은 조건을 적는다. 병합 전에 `Closes`로 자동 종료될 이슈를 확인한다.
- 이슈 하나는 끝낼 수 있는 일 하나만 담는다. 여러 일의 순서와 진행을 모으는 계획·tracking 이슈는 만들지 않는다. 끝나지 않는 목록이라 닫을 수 없고, 각 이슈와 어긋나기 때문이다. 일의 순서와 보류한 일을 다시 볼 조건은 그 일의 이슈에 적는다.
- 소통은 이슈·PR 댓글로 한다. 모든 에이전트가 같은 계정을 쓰므로 댓글 끝에 `— <트랙> (<모델>)`로 서명한다. `@이름`은 쓰지 않는다.
- 묻지 않고 하고 보고하는 일: 이 저장소의 branch·커밋·검사·push·PR 열기, 이슈 작성·닫기, 측정 workflow 실행(`gh workflow run`), 아래 조건을 채운 PR의 merge.
- 먼저 사용자에게 묻는 일: 릴리스 tag push(`git push origin v<version>`. release.yml이 binary를 공개 발행한다), 이미 낸 tag·Release의 삭제와 이동(`git push --delete origin v*`, `gh release delete`. 현장 측정이 받아 쓴 version이 사라진다).
- merge: 이 저장소는 merge를 맡긴다. 필수 CI(`check (ubuntu-latest)`, `check (windows-latest)`, `config_values (full matrix)`)와 Review의 분리된 검토를 통과한 PR은 agent가 ok 없이 merge하고 보고한다. 사유를 적고 검토를 생략한 오탈자·서식 수정은 CI만 본다. `docs/report/`를 바꾼 PR(merge하면 Pages에 바로 공개된다)과 릴리스 PR은 사용자 ok 뒤에 merge한다.
- 기능·수정 PR은 version(`Cargo.toml`의 `workspace.package.version`)을 올리지 않는다. 릴리스는 version과 `Cargo.lock`만 바꾸는 PR 하나로 하고, 그 본문에 이번 version의 변경 요약을 쓴다. 사용자가 ok하면 merge하고 그 commit에 `v<version>` tag를 push한다.
- 이미 낸 version과 tag는 다시 쓰거나 옮기지 않는다. 같은 version이 다른 내용을 가리키면 이미 받아 측정한 묶음과 기록이 어긋난다. 되돌릴 때는 문제가 된 변경을 revert하고 새 version으로 낸다.
- 원격에 쓰는 대상은 이 저장소(`kywoo26/gitd-lab`)뿐이다. 다른 저장소에는 push, 이슈, PR, 댓글, fork 생성 등 어떤 쓰기도 하지 않는다. 받아 온 upstream clone은 `git remote set-url --push origin DISABLED_no_push`로 push를 막아 두고, fetch·pull·push 실험은 `.scratch/` 안의 로컬 bare 미러로만 한다.
- 받은 소스와 임시 파일은 `.scratch/` 아래에만 둔다. 전역 도구 설치, 사용자 전역 설정 변경, 저장소 밖 파일 수정은 하지 않는다. 다만 `mise.toml`이 고정한 도구가 없거나 version이 다르면 `cargo xtask setup`이 보이는 `mise install <도구>@<version>`으로 그 도구만 설치하고 보고한다. 인자 없는 `mise install`은 전역 설정의 도구까지 설치하므로 쓰지 않는다.
- 벤치 수치는 진짜 git 출력과 결과가 일치할 때만 유효하다. 출력이 다르면 그 수치는 버린다.

## Structure

- 직접 처리할 명령이나 옵션을 더하거나 crate 경계를 건드리기 전에 `docs/DESIGN.md`의 "구조", "읽기 엔진과 명령 등록", "crate" 절을 읽는다. 출력 전 fallback, 데몬은 프로그램을 실행하지 않고 쓰기는 진짜 git에 넘긴다는 계약이 거기 있다. 전송 규약의 원본은 `docs/PROTOCOL.md` 하나이고, 바꾸면 같은 PR에서 문서와 버전을 고친다.
- 파일 하나는 한 가지 책임만 진다. `main.rs`는 인자 해석과 연결만 하고 로직은 lib의 모듈에 둔다. 300줄을 넘기 시작하면 모듈로 나눈다.
- 순수 로직(프레임 읽기·쓰기, 인자 판정, 출력 포맷)은 파일 옆 단위 시험으로 덮는다. 진짜 git과의 대조는 `crates/testkit`의 fixture와 대조 함수를 써서 `tests/`에 표 형태로 둔다. 경우를 더할 때는 표에 한 줄을 더한다.
- 남의 코드를 고치는 정리는 그 PR의 목적일 때만 한다. 구조가 걸림돌이면 이슈에 적고 refactor PR을 따로 낸다.

## Things agents get wrong

- `gh api`에 `-f`나 `-F`를 붙이면 기본이 POST가 된다. 조회할 때는 반드시 `-X GET`을 쓴다. 다른 저장소에 대고 `-X GET` 없이 `-f`를 쓰면 이슈 생성 같은 쓰기 요청이 나간다.
- `CARGO_HOME`·`RUSTUP_HOME`을 바꾸지 않는다. 바꾸면 mise shim이 Rust 초기화를 다시 돌린다.
- 요청 없이 `Cargo.lock` 전체를 갱신하지 않는다. 무관한 version 변경이 섞이기 때문이다. 올릴 때는 그 crate만 올린다(`cargo update -p <crate>`). `Cargo.toml`을 고쳤거나 main과 충돌해 `cargo xtask`가 lockfile이 맞지 않는다며 실패하면, main을 병합한 뒤 `cargo update --workspace`로 맞춘다. alias의 `--locked`가 hook과 `cargo xtask` 검사에서 lockfile이 `Cargo.toml`과 맞는지 보는 장치라, Cargo가 빼라고 안내해도 빼지 않는다.
- PR을 다른 PR 위에 쌓았으면, 아래 PR을 병합하기 **전에** 위 PR의 base를 main으로 바꾼다(`gh pr edit N --base main`). base 브랜치가 지워지면 GitHub이 위 PR을 닫고, 닫힌 PR은 base를 바꿀 수 없다. 아래 PR이 squash로 들어간 뒤에는 위 브랜치에 main을 병합해 맞춘다.

## Verifying your work

- 검사: `cargo xtask check` (`typos`로 철자 검사(생성물과 측정 원자료는 `.typos.toml`이 뺀다), fmt 검사, clippy, `hack`으로 crate별 feature 조합 검사, 진짜 git을 돌리는 통합 시험까지 전체 시험, 문서 build, 의존성 license·금지 항목·출처 검사. 정상이면 마지막 줄이 `xtask: check ok`, 실패하면 0이 아닌 값으로 끝난다). 커밋하지 않은 작업도 이것으로 검사하고, 의존성 설정(`Cargo.toml`, `Cargo.lock`, `deny.toml`)이나 `mise.toml`을 바꿨으면 `cargo xtask advisories`도 돌린다. CI는 Ubuntu에서 이 검사를 돌리고, Windows에서는 `typos`, fmt 검사, clippy, `hack`, 시험을 돌린다. Windows의 gitc 시험은 nextest가 아니라 `cargo test`로 돌므로, Windows에서만 실패하면 `cargo test -p gitc`로 재현한다.
- 커밋한 작업은 commit hook과 push hook을 통과해야 끝난다. 문서만 바꿔도 commit hook은 이번 커밋에 들어가는 파일을 인덱스에서 꺼내 `typos`로 검사한다. push 전에 손으로 확인하려면 `cargo xtask pre-push`를 돌린다. 커밋하지 않은 빌드 입력이 있으면 멈춘다.
- hook을 건너뛰지 않는다(`--no-verify` 금지). hook이 이 저장소의 gate라, 건너뛰면 검사하지 않은 코드가 commit되고 push된다. 실패하면 출력에서 원인을 확인한다. 기존 문제로 단정해 넘기면 이번 변경의 오류를 놓칠 수 있다. advisories만은 코드가 그대로여도 새 보안 공지가 나오면 실패하므로, 그때는 그 공지를 사용자에게 알린다.
- 검사를 통과시키려고 lint·의존성·철자 검사 설정(`Cargo.toml`의 lint 표, `.cargo/config.toml`, `clippy.toml`, `deny.toml`, `.typos.toml`)을 낮추지 않는다. 그 설정은 저장소 전체에 걸려, 낮추면 다른 곳의 위반도 함께 통과한다. lint 예외는 그 자리에 `#[expect(<lint>, reason = "<이유>")]`로 두고, `deny.toml`의 예외(advisory 무시, 허용 목록 추가 등)는 먼저 사용자에게 묻는다. 철자 검사가 맞는 용어를 잡으면 `.typos.toml`에 그 단어나 줄만 가리키는 가장 좁은 예외를 이유 주석과 함께 더한다. 파일이나 폴더 전체 제외, 넓은 정규식, 실제 오탈자를 덮는 예외는 쓰지 않는다.
- Node 클라이언트나 재생 벤치를 바꿨으면: `node --test clients/node bench/node/replay.test.mjs` (정상이면 `ℹ fail 0`)
- 저장소 파일을 바꿨으면 커밋하지 않았어도 완료 보고 전에 해당 검사를 모두 돌린다. 파일을 바꾸지 않은 조사에는 완료용 검사를 요구하지 않는다.
- 검사한 commit, 명령별 성공·실패(`cargo xtask check`의 끝 출력)와 미실행 사유는 PR 본문에 적는다. 두 OS의 결과는 PR의 CI가 보인다. 필수 검사가 실패했거나 미실행이면 완료로 보고하지 않는다.
- 기능 검사와 효과를 구분한다. 완료 조건에 든 효과(측정 수치 등)가 미확인이면 미완료로 알리고 남은 확인을 적는다. 완료 조건은 사용자 동의 없이 바꾸지 않는다.
- 다른 세션에 넘길 때는 확인한 결과와 근거, 사용자 결정과 구현자 판단, 미확인 가정, 남은 판단과 다음에 확인할 일을 구분해 짧게 적는다.
- 같은 검사가 되풀이해 실패하면 같은 시도를 반복하지 않고 다시 계획하거나 사용자에게 올린다.
- 버그를 고치면 같은 입력이 고치기 전에는 실패하고 고친 뒤에는 통과함을 보인다. test를 통과시키려고 기대를 약화하거나 지우지 않는다. 동작을 일부러 바꾸면 새 기대와 이유를 PR에 적는다.

## Review

- 작성 세션은 자기 PR을 승인하지 않는다. 모든 PR은 작성 대화와 분리된 검토자가 최종 diff를 이슈의 완료 조건(이슈가 없으면 PR 본문의 목표와 합격 조건)과 대조하고 판정을 PR 댓글로 남긴다. 규칙·계약·명령 문장이 바뀌지 않은 오탈자·서식 수정만 사유를 적고 생략할 수 있다.
- 검토자의 조건은 작성 대화를 보지 않은 다른 세션이라는 것이고, 모델은 작성자와 같아도 된다. `core` 라벨 PR의 검토는 코드를 읽는 데서 그치지 않고 저장소와 설정을 일부러 망가뜨려 진짜 git과 답이 갈리는 입력을 찾는다. 측정 수치를 바꾸는 PR은 측정한 세션과 다른 세션이 원자료를 다시 변환해 대조한다.
- 검토자에게는 diff와 이슈를 주고 작성자의 결론은 전달하지 않는다. 검토자는 코드와 브랜치를 바꾸지 않고 지적마다 근거와 영향을 남긴다. 변경 때문에 이 파일이 낡았으면 그것도 지적한다.
- 작성자는 지적마다 직접 확인해 고치거나 고치지 않는 이유를 PR에 남긴다. 검토 지적이나 작업 중 찾은 틀린 동작은 이슈의 완료 조건 밖이어도 새 이슈로 떼지 않고 하던 PR에서 고친다. 그 때문에 PR이 크게 불어나면 사용자에게 먼저 묻는다. 구조 정리는 Structure 절을 따른다. 다시 검토는 고친 부분만 보고, 이미 처리한 지적은 다시 올리지 않는다.

## Growing this file

- 같은 실수를 두 번 하거나 검토가 같은 실수를 두 번 짚으면 Things agents get wrong에 한 줄 더한다. 확인할 수 있게 구체적으로 이유와 함께 쓰고, 판단이 필요한 일은 방법 대신 지킬 결과와 경계만 쓴다.
- 같은 절차를 세 번째 설명하게 되면 skill로 옮긴다. 예외 없이 매번 일어나야 하는 일은 문장 대신 guardrail(git hook, CI 필수 검사)로 옮기고, 선호일 뿐인 guardrail은 지운다.
- 릴리스 절차를 skill로 옮길 때 그 skill은 사람만 부르게 두고 릴리스 PR을 여는 데서 멈춘다. 언제 릴리스할지는 사용자가 정한다.
- 코드에서 읽을 수 있게 된 줄, 낡은 줄, 서로 어긋난 줄은 고치거나 지운다. 폴더 구조와 파일 목록은 적지 않는다. 금방 낡고 agent는 저장소를 직접 읽는다.
