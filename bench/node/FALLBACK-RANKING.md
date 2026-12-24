# 앱 호출이 fallback되는 이유와 순위 (#206)

공개된 git 클라이언트의 읽기 호출이 왜 진짜 git으로 넘어가는지 세고, 무엇을 넣으면 몇 건이 직접 처리로 바뀌는지 계산한다. 결과 표와 권고는 [이슈 #206](https://github.com/kywoo26/gitd-lab/issues/206)의 댓글에 있다. 직접 처리하는 형태를 늘린 뒤 다시 돌리면 남은 순위가 나온다.

```sh
cargo build --locked -p gitd
node bench/node/fallback-ranking.mjs --git <2.44.0의 git> --gitd target/debug/gitd --out .scratch/rank-2.44.0
node bench/node/fallback-ranking.mjs --git <2.56.0의 git> --gitd target/debug/gitd --out .scratch/rank-2.56.0 \
  --against .scratch/rank-2.44.0/calls.json
```

버전 하나에 5초쯤 걸린다. `tables.md`에 표가, `calls.json`에 호출마다 이유, 필요한 조각, 종료 코드, 출력이 남는다. `--against`는 다른 버전의 결과와 비교해 조각이나 git의 출력이 달라진 호출을 적는다.

조각을 찾는 규칙을 고쳤으면 `node --test bench/node/fallback-pieces.test.mjs`를 돌린다.

## 세는 방법

- 이유는 `gitd explain`의 출력이다. stdin이 있는 호출은 Node 클라이언트가 보내지 않으므로 `client stdin`으로 적는다.
- `explain`은 처음 걸린 이유 하나만 보인다. 남은 이유는 [`fallback-pieces.mjs`](fallback-pieces.mjs)가 옵션, 자리표시자, 명령, 조건을 하나씩 지금 받는 형태로 바꿔 찾는다. 다 바꾼 호출은 `explain`이 `native`라고 답해야 하고, 조각 하나만 남겨도 `native`면 그 조각은 필요 없는 것으로 보고 뺀다. 다 바꿔도 fallback이면 도구가 실패한다.
- 명령마다 아는 옵션을 표에 적어 두고, 표에 없는 옵션이나 명령을 만나면 멈춘다. 그래서 세지 않은 인자가 조용히 빠지지 않는다. 앱 호출을 더하다가 멈추면 그 옵션이 답을 바꾸는지 보고 표에 한 줄을 더한다.
- 어떤 호출은 필요한 조각이 모두 들어가야 직접 처리로 바뀐다고 센다. 형태만 본 수이고, 구현이 저장소의 설정이나 상태 때문에 넘기는 경우는 들어 있지 않다.
- 앱이 모든 호출에 넣는 환경 변수(`blockedBy`) 때문에 넘어가는 앱이 있다. 인자만 본 수("형태만")와 이 변수까지 본 수를 나란히 적고, 변수를 받아들이는 일은 묶음 하나로 센다. 그 변수를 넣고 돌린 `explain`이 `environment`로 답하는지 호출마다 확인한다.
- 묶음의 순서는 앞에서부터 하나씩 정한다. 먼저 있어야 할 묶음이 이미 들어간 묶음만 후보로 놓고, 후보마다 지금 넣으면 새로 바뀌는 앱 호출을 센다. 후보 가운데 가장 큰 값을 찾은 뒤, 그 값과 두 건 이내로 차이 나는 후보 중 가장 쉬운 것을 고른다. 난이도도 같으면 호출이 많은 쪽, 그다음은 앱이 많은 쪽이 앞이다. 난이도와 먼저 있어야 할 묶음은 #206 댓글에 있다.
- 같은 호출을 git과 stdio helper로 돌려 stdout, stderr, 종료 코드를 비교한다.
- fixture는 `.scratch/`가 아니라 시스템 임시 폴더에 만든다. 상위 폴더에 저장소가 있으면 `rev-parse --show-superproject-working-tree`가 fallback해, 앱이 보통 여는 저장소와 수가 달라진다.

## 순위를 읽는 법

수는 서로 다른 호출 형태의 수이고 실제로 도는 횟수가 아니다. 이웃한 묶음의 증가분이 한두 건 다른 것은 의미 있는 차이가 아니며, 그 앞뒤는 난이도와 의존 관계로 정했다.

## 호출열

기존 48건, 독립 24건, #112의 best 22건과 typical 28건(best를 포함한다)에 [`calls-apps.json`](calls-apps.json)의 앱 11개를 더했다. 이 파일은 앱마다 저장소, 태그, 커밋, 앞에 붙는 인자(`prefix`), 늘 넘기는 환경 변수(`blockedBy`)를, 호출마다 소스의 파일과 줄(`at`)을 적는다. `{HEAD}` 같은 이름은 fixture의 값으로 채운다.

- 앱: git 실행 파일을 자식 프로세스로 부르는 공개 앱의 2026-12-24 최신 릴리스. Node와 TypeScript 앱을 먼저 고르고, 다른 언어의 앱을 더해 Node 앱만의 습관인지 가린다. simple-git은 여러 앱이 쓰는 라이브러리다.
- 호출: 앱마다 정해 둔 기능의 첫 결과를 기본 설정에서 낼 때 도는 읽기 호출을, 앞에 붙는 인자의 종류까지 같은 것은 한 번만 적는다. 기능은 저장소 찾기, 변경 목록, HEAD와 브랜치·태그·원격 목록, upstream과 앞뒤 개수, 설정, stash·worktree·reflog, 로그 첫 쪽과 파일 이력, 커밋 하나와 두 커밋의 파일 목록, 파일 내용, diff, blame, 무시되거나 추적하지 않는 파일이다. 앱의 모든 호출을 모은 것은 아니다.
- 뺀 것: 쓰기에 딸린 조회, 네트워크, 저장소 밖 호출, 기본값이 꺼진 기능, 오류가 났을 때만 도는 다시 시도, 앱 안에 부르는 곳이 없는 함수. `at`의 함수 이름을 앱 소스 전체에서 찾아 정의와 시험 말고 부르는 곳이 있는지 확인했다. 이름이 같은 다른 함수가 있으면 부르는 줄이 이 함수를 가리키는지까지 봤다. HTTP나 RPC 요청의 처리기는 그 요청을 보내는 쪽도 소스에 있어야 넣는다.
- 조건부로 도는 조회도 뺐다. 앞 조회가 답을 주면 돌지 않는 조회(기본 브랜치나 출발 브랜치를 찾는 둘째 방법부터)와, 특정 저장소 상태에서만 도는 조회(upstream과 다를 때, rebase나 bisect 중, submodule이 있을 때 등)다. 차례로 찾는 조회는 첫 번째만 남겼다.
- 인자는 공통 실행 함수가 앞에 붙이는 것까지 적는다. 앱이 넘기는 브랜치, 커밋, 파일 이름은 fixture에 있는 것으로 바꿨다. lazygit의 `topic@{u}`도 그런 예다. 기본 설정은 `master`와 `main`의 upstream을 묻는데, fixture에서는 둘 다 upstream이 없어 성공하는 이름으로 적었다. git 버전에 따라 갈리면 2.56.0이 타는 분기를 골랐다(GitLens의 `diff.autoRefreshIndex=false`는 2.46부터, ungit의 `--no-optional-locks`는 정확히 2.15.0일 때만 붙어 뺐다). Zed는 신뢰한 저장소의 인자다. 신뢰하지 않은 저장소에는 `-c`가 더 붙는다.
- 언제(`when`): 소스에서 새로 고침, 감시, 타이머, 포커스에 이어지면 `background`, 저장소를 열 때면 `open`, 사용자의 조작에만 이어지면 `user`, 가리지 못했으면 `unknown`이다. 얼마나 자주 도는지는 소스로 알 수 없어 적지 않는다.

앱 수를 함께 보는 이유는 호출이 많은 앱 하나가 순위를 정하지 않게 하려는 것이다.

## 이 표로 알 수 없는 것

- 실제 앱의 호출 빈도와 Windows의 결과.
- 일부 호출에만 붙는 환경 변수. `blockedBy`는 앱이 모든 호출에 넣는 변수만 본다. GitLens가 몇 호출에 넣는 `GIT_NO_LAZY_FETCH`와 `GIT_TRACE2_EVENT`, Codex가 `/diff`에 넣는 `GIT_NO_LAZY_FETCH`와 `GIT_ALLOW_PROTOCOL`도 `environment` 단계에서 넘어가지만 표에는 없다. GitHub Desktop은 Linux와 macOS에서 `GIT_TEMPLATE_DIR` 등을 더 넣는다. Windows에서는 `GIT_EXEC_PATH`만 걸린다.
- fixture에 없는 상태: tag, 병합 커밋, 이름 바꾸기, submodule, 추가 worktree, 큰 저장소.
