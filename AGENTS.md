# gitd-lab

프로세스 생성과 파일 열기에 건당 비용이 붙는 환경(보안 프로그램이 개입하는 Windows)에서 git 작업 비용을 줄이는 구조를 Rust 시제품으로 만들고 A/B 벤치로 평가한다. 주 수요처는 git 호출이 많은 Electron(Node) 앱이다. 실증이 잘 되면 사내 제품으로 발전시킬 것이므로, 범위는 좁게 잡되 정확성과 시험은 제품 수준으로 한다.

- 설계: `docs/DESIGN.md` · 조사: `docs/research/` · 진행 기록: 이슈 #1 · 최종 보고: `docs/report/` (GitHub Pages)
- 조율 세션의 운영 방식(모델 배분, 작업 단위의 흐름, 겪은 것): `docs/ORCHESTRATION.md`

## Commands

- 편집 중 검사: `cargo xtask quick` (fmt 검사, `clippy -D warnings`, 단위 시험만. 수 초 안에 끝난다)
- 전체 검사: `cargo xtask check` (위에 더해 진짜 git을 돌리는 통합 시험까지. 정상이면 `xtask: check ok`로 끝난다)
- 서식 수정: `cargo fmt --all`
- 시험 하나만: `cargo test -p <crate> <시험_이름>`

## Conventions

- 이슈 1개 = 세션 1개 = PR 1개. 이슈의 완료 조건만 구현한다. PR이 400줄 안팎을 넘을 것 같으면 멈추고 이슈에 쪼갤 안을 댓글로 남긴다.
- 과설계하지 않는다. 이슈가 요구하지 않은 추상화, 설정 옵션, 미래 대비 코드는 넣지 않는다. 의존성을 더할 때는 PR 본문에 이유를 한 줄 적는다.
- 의존성, 도구, GitHub Action은 최신 안정판을 쓴다. 더하기 전에 `cargo search <crate> --limit 1`이나 릴리스 페이지에서 최신 버전을 확인하고, 기억에 있는 버전을 그대로 적지 않는다. API는 그 버전의 문서로 확인한다.
- 브랜치는 `<이슈번호>-<짧은-이름>`, PR 본문에는 `Closes #N`, 한 일, `cargo xtask check`의 끝 출력을 적는다.
- 소통은 이슈·PR 댓글로 한다. 모든 에이전트가 같은 계정을 쓰므로 댓글 끝에 `— <트랙> (<모델>)`로 서명한다. `@이름`은 쓰지 않는다.
- 병합은 조율 세션이 한다. 조건은 CI 통과이고, `core` 라벨 PR은 작성자와 다른 세션·모델의 검토 댓글이 더 필요하다. 검토자는 할 수 있으면 다른 벤더로 한다. 검토는 코드를 읽는 데서 그치지 않고, 저장소를 일부러 망가뜨려 진짜 git과 답이 갈리는 입력을 찾는다.
- 원격에 쓰는 대상은 이 저장소(`kywoo26/gitd-lab`)뿐이다. 다른 저장소에는 push, 이슈, PR, 댓글, fork 생성 등 어떤 쓰기도 하지 않는다. 받아 온 upstream clone은 `git remote set-url --push origin DISABLED_no_push`로 push를 막아 두고, fetch·pull·push 실험은 `.scratch/` 안의 로컬 bare 미러로만 한다.
- 받은 소스와 임시 파일은 `.scratch/` 아래에만 둔다. 전역 도구 설치, 사용자 전역 설정 변경, 저장소 밖 파일 수정은 하지 않는다.
- 벤치 수치는 진짜 git 출력과 결과가 일치할 때만 유효하다. 출력이 다르면 그 수치는 버린다.
- commit·push처럼 hook이 걸리는 쓰기는 진짜 git으로 넘긴다. 라이브러리로 직접 쓰면 hook이 돌지 않는다.

## Structure

- crate 경계가 계약이다. 무엇이 어디에 속하는지는 `docs/DESIGN.md`의 "crate" 절을 따른다. 전송 규약의 원본은 `docs/PROTOCOL.md` 하나이고, Rust·Node·셸 구현이 모두 이 문서를 따른다. 규약을 바꾸면 같은 PR에서 문서와 버전을 고친다.
- 파일 하나는 한 가지 책임만 진다. `main.rs`는 인자 해석과 연결만 하고 로직은 lib의 모듈에 둔다. 300줄을 넘기 시작하면 모듈로 나눈다.
- 직접 처리하는 git 명령은 명령마다 모듈 하나(`native/status.rs` 식)로 두고, 모듈은 "인자 판정 → 저장소 조건 확인 → 출력 생성"의 같은 모양을 따른다. 새 명령을 더할 때 기존 모듈을 고치지 않아도 되게 한다.
- 순수 로직(프레임 읽기·쓰기, 인자 판정, 출력 포맷)은 파일 옆 단위 시험으로 덮는다. 진짜 git과의 대조는 `crates/testkit`의 fixture와 대조 함수를 써서 `tests/`에 표 형태로 둔다. 경우를 더할 때는 표에 한 줄을 더한다.
- 남의 코드를 고치는 정리는 그 PR의 목적일 때만 한다. 구조가 걸림돌이면 이슈에 적고 refactor PR을 따로 낸다.

## Lints

- `unsafe`는 workspace에서 금지다. 지연 주입 shim crate만 자기 `[lints]` 표를 따로 두고 쓴다.
- 시험 밖에서는 `unwrap`·`expect`·`panic!`·`println!`·`eprintln!`을 쓰지 않는다. 출력은 잠근 stdout·stderr에 `writeln!`으로 쓴다.
- `#[allow]`는 쓰지 않는다. 꼭 필요하면 `#[expect(lint, reason = "...")]`로 쓴다.

## Things agents get wrong

같은 실수를 두 번 하거나 검토가 같은 실수를 두 번 짚으면, 그 고침을 여기에 한 줄로 더한다.

- `gh api`에 `-f`나 `-F`를 붙이면 기본이 POST가 된다. 조회할 때는 반드시 `-X GET`을 쓴다. 다른 저장소에 대고 `-X GET` 없이 `-f`를 쓰면 이슈 생성 같은 쓰기 요청이 나간다(2026-12-10에 실제로 나갔고 GitHub이 거부했다).
- `CARGO_HOME`·`RUSTUP_HOME`을 바꾸지 않는다. 바꾸면 mise shim이 Rust 초기화를 다시 돌린다.
- 새 crate는 `crates/<이름>/`에 만든다. 루트 `Cargo.toml`의 `members`는 glob이라 고칠 필요가 없다.
- `Cargo.lock`이 main과 충돌하면 main을 병합한 뒤 `cargo check --workspace`로 다시 만든다.
- PR을 다른 PR 위에 쌓았으면, 아래 PR을 병합하기 **전에** 위 PR의 base를 main으로 바꾼다(`gh pr edit N --base main`). base 브랜치가 지워지면 GitHub이 위 PR을 닫고, 닫힌 PR은 base를 바꿀 수 없다. 아래 PR이 squash로 들어간 뒤에는 위 브랜치에 main을 병합해 맞춘다.

## Verifying your work

끝났다고 보고하기 전에 `cargo xtask check`를 돌리고 출력 끝부분을 PR에 붙인다. CI는 같은 명령을 ubuntu와 windows에서 돌린다.
