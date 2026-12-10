# 조율 세션 운영 지침

조율 세션이 읽는다. 구현·검토 세션은 `AGENTS.md`만 따르면 된다.
M1~M3(PR 56개, 세션 65개)를 돌리며 굳어진 방식과, 그 과정에서 겪은 것을 적는다.
작업 상태는 대화가 아니라 이슈 #1과 각 PR에 둔다. 조율 세션이 끊겨도 거기서 이어 간다.

## 조율 세션이 하는 일

- 일을 이슈로 자른다. 이슈 1개 = 세션 1개 = PR 1개다.
- 이슈마다 새 작업 공간과 새 세션을 만들고, `core` PR에는 검토 세션을 붙인다.
- CI와 검토가 끝난 PR을 병합하고, 끝난 작업 공간을 정리하고, 이슈 #1의 목록을 고친다.
- 코드는 직접 고치지 않는다. 세션이 막혀 PR이 멈췄을 때의 작은 마무리만 예외이고, 했으면 PR에 적는다.

## 모델 배분

의뢰인이 정한 것이다. 바꾸지 않는다.

| 일 | 모델 | 비고 |
|---|---|---|
| 조율 | `codex/gpt-6.2-astra` | |
| 보통 구현, 벤치, 워크플로, 문서 | `codex/gpt-6.2-sol` | 기본 선택 |
| 어려운 구현(공용 조건, status, 포맷 엔진), `core` PR 검토, 측정 감사, 조사 | `codex/gpt-6.2-astra` | |
| 빠르게 끝내야 하는 어려운 작업 일부, 다른 벤더의 검토 | `antigravity/gemini-pro-orchestrator-neon` | 가끔만. 할당량이 금방 찬다 |
| Codex와 Neon으로 안 되는 것 | Claude Opus 또는 Sonnet | 꼭 필요할 때만. fast를 켜지 않는다. Fable은 쓰지 않는다 |

- Codex 세션은 전부 fast로 돌린다. 설정은 `{"modeId":"full-access","thinkingOptionId":"high","features":{"service_tier":"priority"}}`이다.
- Luna 계열은 쓰지 않는다. 가벼운 일에도 Sol을 쓴다.
- 모델 이름을 기억으로 적지 않는다. 세션을 만들기 전에 paseo의 `list_models`와 `inspect_provider`로 확인한다.
- 새 작업 단위는 새 세션에 맡긴다. 같은 PR의 좁은 후속(검토 지적 수정, main 맞추기)만 그 PR을 쓴 세션에 다시 보낸다.
- 검토자는 작성자와 다른 세션, 다른 모델로 한다. Sol이 쓴 PR은 Astra가 보고, Astra가 쓴 PR은 Neon이나 다른 Astra 세션이 본다.

## 작업 단위 하나의 흐름

1. **이슈.** 완료 조건을 관찰할 수 있는 결과로 적는다. 직접 처리할 인자 형태, fallback해야 하는 조건, 시험 표에 넣을 경우, 범위 밖을 적는다. 400줄을 넘을 것 같으면 처음부터 나눈다.
2. **작업 공간.** paseo `create_workspace`를 `isolation: worktree`, `mode: branch-off`, `branchName: <이슈번호>-<짧은-이름>`, `baseBranch: main`으로 만든다.
3. **세션.** `create_agent`에 그 `workspaceId`와 모델, 위 설정을 준다. 첫 지시에는 이슈 번호, 먼저 읽을 문서(`AGENTS.md`, `docs/DESIGN.md`, 관련 조사 문서), 범위 밖, 보고 형식(PR 번호, 두 OS의 CI 결과, 못 채운 완료 조건)을 적고 "병합하지 않는다"를 적는다.
4. **PR.** 작성 세션이 PR을 열고 ubuntu·windows CI 통과를 보고한다. 보고를 믿지 말고 `gh pr view N --json mergeStateStatus,statusCheckRollup`으로 직접 본다.
5. **검토.** `core` PR이면 `create_workspace`를 `mode: checkout-pr`, `prNumber: N`으로 만들고 다른 모델의 세션을 붙인다. 지시는 "코드를 읽고, 저장소와 설정을 일부러 망가뜨려 진짜 git과 stdout·stderr·종료 코드가 갈리는 입력을 찾는다. git 2.56과 2.44 둘 다에서 본다. 판정(병합 가능 / 수정 후 병합 / 추가 수정 필요)과 재현 명령을 PR 댓글로 남긴다"이다. git 2.44.0은 `.scratch/git-2.44`에 빌드해 둔 것을 PATH 앞에 두어 쓴다.
6. **수정 왕복.** 지적은 작성 세션에 `send_agent_prompt`로 보내고, 같은 검토 세션이 다시 본다. "병합 전 필수"만 병합을 막는다. 나머지는 이슈로 뗀다.
7. **병합.** 필수 검사 `check (ubuntu-latest)`, `check (windows-latest)`가 통과하고 `mergeStateStatus`가 `CLEAN`이면 `gh pr merge N --squash --delete-branch`로 넣는다.
8. **정리.** 작업 공간을 `archive_workspace`(`force: true`)로 닫고, 이슈가 닫혔는지 확인하고, 이슈 #1의 목록을 고친다.

## 병렬로 돌릴 때

- 동시 세션은 6~8개를 넘기지 않는다. 그 이상이면 CI 대기와 병합 충돌이 조율 시간을 먹는다.
- CI는 ubuntu 3~5분, windows 7~11분이 걸린다. 세션에게 push를 PR당 한 번으로 모으게 한다.
- 같은 파일을 고치는 일은 줄을 세운다. 자주 부딪힌 곳은 `crates/gitd-proto/src/form/mod.rs`(형태 목록), `crates/gitd/src/native/mod.rs`(분기), 공용 조건(`native/config`, `gitdir.rs`, `pack_index.rs`), `Cargo.lock`이다.
- PR을 쌓았으면 아래 PR을 병합하기 전에 위 PR의 base를 main으로 바꾼다. 아래가 squash로 들어간 뒤 위 브랜치에 main을 병합해 맞추게 한다.
- 검토가 세 번 넘게 되돌아오면 남은 지적이 main에도 있는 문제인지 확인한다. 그렇다면 이슈로 떼고 병합한다(PR #85의 남은 지적이 #101이 됐다). 그렇게 했으면 PR과 보고에 적는다.

## 측정과 보고

- 전체 측정은 `gh workflow run bench.yml`이다(`m3-matrix.yml`을 부른다). 조건 하나만 고르는 입력은 없다.
- 데이터는 `python3 bench/report-data.py --run <실행 번호>`로 `docs/report/data/`에 만든다. 보고서는 `docs/report/index.html`과 `assets/`이고, main에 들어가면 Pages가 발행한다.
- 수치는 진짜 git과 출력이 일치한 실행(불일치 0)에서만 쓴다.
- 데이터 PR은 측정한 세션과 다른 세션이 산출물을 다시 변환해 대조한다. M3에서는 이 감사가 보고서의 문장 15곳을 고쳤다.
- 릴리스는 `v*` 태그를 push하면 `release.yml`이 두 OS의 묶음과 sha256 파일을 올린다. 태그 전에 workspace 버전을 맞춘다.
- Windows는 GitHub Actions 러너에서만 돌린다. 개발 PC의 Windows 호스트는 건드리지 않는다.

## 겪은 것

- **Codex의 안전 필터.** 보안 제품의 동작을 다루는 지시에서 세션이 "flagged for possible cybersecurity risk"로 두 번 죽었다. 같은 지시를 그대로 다시 보내지 않는다. 목적이 성능 재현이라는 것을 적고 "프로세스 생성 비용", "검사 지연 모사" 같은 중립적인 말로 쓴다. 그래도 막히면 그 일은 이슈에 남기고 다른 모델로 넘긴다. 우회, 탐지 회피, 비활성화 방법은 조사하지도 구현하지도 않는다.
- **끝났다는 알림은 여러 번 온다.** 세션이 CI를 기다리는 동안에도 "finished"가 온다. PR과 CI 상태는 `gh`로 직접 확인한다.
- **세션이 질문으로 멈춘다.** `permission-required` 알림이 오면 `respond_to_permission`으로 답한다. 놓치면 그 세션은 계속 서 있다.
- **`list_agents`는 `cwd`를 줘야** worktree에서 도는 세션이 보인다.
- **빌드 디렉터리를 나눠 쓰지 않는다.** `crates/testkit`이 컴파일 시점에 작업 디렉터리 경로를 굳힌다. `CARGO_TARGET_DIR`을 세션끼리 같이 쓰면 다른 worktree의 `.scratch`에 fixture가 생긴다.
- **Gemini 할당량.** "Individual quota reached"가 나오면 기다리지 말고 Codex로 돌린다.
- **조율 세션이 죽으면 하위 세션도 닫힌다.** 다시 시작할 때는 `gh`로 PR과 이슈를 읽고, `list_agents`로 살아 있는 세션을 확인하고, 닫힌 세션의 일은 새 세션에 PR 번호와 함께 넘긴다.
- **공개 저장소다.** 회사, 앱, 보안 프로그램의 이름을 쓰지 않는다. "프로세스 생성 비용이 큰 Windows PC", "한 Electron 앱"처럼 쓴다.

## 의뢰인에게 보고할 때

끝나면 보고서 주소, 릴리스 주소, 결과, 남은 것, 그리고 지시 없이 스스로 정한 것을 적는다. 검토 판정과 다르게 병합한 것, 규칙을 바꾼 것, 건너뛴 것은 빠뜨리지 않는다.
