# gitd-lab

프로세스 생성과 파일 열기에 건당 비용이 붙는 환경(보안 프로그램이 개입하는 Windows)에서 git 작업 비용을 줄이는 구조를 Rust 시제품으로 만들고 A/B 벤치로 평가한다. 주 수요처는 git 호출이 많은 Electron(Node) 앱이다. 실증이 잘 되면 사내 제품으로 발전시킬 것이므로, 범위는 좁게 잡되 정확성과 시험은 제품 수준으로 한다.

- 설계: `docs/DESIGN.md` · 조사: `docs/research/` · 진행 기록: 이슈 #1 · 최종 보고: `docs/report/` (GitHub Pages)

## Commands

- 전체 검사: `cargo xtask check` (fmt 검사, `clippy -D warnings`, `cargo test`. 정상이면 `xtask: check ok`로 끝난다)
- 서식 수정: `cargo fmt --all`
- 시험 하나만: `cargo test -p <crate> <시험_이름>`

## Conventions

- 이슈 1개 = 세션 1개 = PR 1개. 이슈의 완료 조건만 구현한다. PR이 400줄 안팎을 넘을 것 같으면 멈추고 이슈에 쪼갤 안을 댓글로 남긴다.
- 과설계하지 않는다. 이슈가 요구하지 않은 추상화, 설정 옵션, 미래 대비 코드는 넣지 않는다. 의존성을 더할 때는 PR 본문에 이유를 한 줄 적는다.
- 의존성, 도구, GitHub Action은 최신 안정판을 쓴다. 더하기 전에 `cargo search <crate> --limit 1`이나 릴리스 페이지에서 최신 버전을 확인하고, 기억에 있는 버전을 그대로 적지 않는다. API는 그 버전의 문서로 확인한다.
- 브랜치는 `<이슈번호>-<짧은-이름>`, PR 본문에는 `Closes #N`, 한 일, `cargo xtask check`의 끝 출력을 적는다.
- 소통은 이슈·PR 댓글로 한다. 모든 에이전트가 같은 계정을 쓰므로 댓글 끝에 `— <트랙> (<모델>)`로 서명한다. `@이름`은 쓰지 않는다.
- 병합은 조율 세션이 한다. 조건은 CI 통과이고, `core` 라벨 PR은 작성자와 다른 벤더의 검토 댓글이 더 필요하다.
- 원격에 쓰는 대상은 이 저장소(`kywoo26/gitd-lab`)뿐이다. 다른 저장소에는 push, 이슈, PR, 댓글, fork 생성 등 어떤 쓰기도 하지 않는다. 받아 온 upstream clone은 `git remote set-url --push origin DISABLED_no_push`로 push를 막아 두고, fetch·pull·push 실험은 `.scratch/` 안의 로컬 bare 미러로만 한다.
- 받은 소스와 임시 파일은 `.scratch/` 아래에만 둔다. 전역 도구 설치, 사용자 전역 설정 변경, 저장소 밖 파일 수정은 하지 않는다.
- 벤치 수치는 진짜 git 출력과 결과가 일치할 때만 유효하다. 출력이 다르면 그 수치는 버린다.
- commit·push처럼 hook이 걸리는 쓰기는 진짜 git으로 넘긴다. 라이브러리로 직접 쓰면 hook이 돌지 않는다.

## Lints

- `unsafe`는 workspace에서 금지다. 지연 주입 shim crate만 자기 `[lints]` 표를 따로 두고 쓴다.
- 시험 밖에서는 `unwrap`·`expect`·`panic!`·`println!`·`eprintln!`을 쓰지 않는다. 출력은 잠근 stdout·stderr에 `writeln!`으로 쓴다.
- `#[allow]`는 쓰지 않는다. 꼭 필요하면 `#[expect(lint, reason = "...")]`로 쓴다.

## Things agents get wrong

같은 실수를 두 번 하거나 검토가 같은 실수를 두 번 짚으면, 그 고침을 여기에 한 줄로 더한다.

- `CARGO_HOME`·`RUSTUP_HOME`을 바꾸지 않는다. 바꾸면 mise shim이 Rust 초기화를 다시 돌린다.
- 새 crate는 `crates/<이름>/`에 만든다. 루트 `Cargo.toml`의 `members`는 glob이라 고칠 필요가 없다.
- `Cargo.lock`이 main과 충돌하면 main을 병합한 뒤 `cargo check --workspace`로 다시 만든다.

## Verifying your work

끝났다고 보고하기 전에 `cargo xtask check`를 돌리고 출력 끝부분을 PR에 붙인다. CI는 같은 명령을 ubuntu와 windows에서 돌린다.
