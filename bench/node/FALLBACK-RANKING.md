# 앱 호출이 fallback되는 이유와 순위 (#206)

공개된 git 클라이언트의 읽기 호출이 왜 진짜 git으로 넘어가는지 세고, 무엇을 넣으면 몇 건이 직접 처리로 바뀌는지 계산한다. 결과 표와 권고는 [이슈 #206](https://github.com/kywoo26/gitd-lab/issues/206)의 댓글에 있다. 직접 처리하는 형태를 늘린 뒤 다시 돌리면 남은 순위가 나온다.

```sh
cargo build --locked -p gitd
node bench/node/fallback-ranking.mjs --git <2.44.0의 git> --gitd target/debug/gitd --out .scratch/rank-2.44.0
node bench/node/fallback-ranking.mjs --git <2.56.0의 git> --gitd target/debug/gitd --out .scratch/rank-2.56.0 \
  --against .scratch/rank-2.44.0/calls.json
```

버전 하나에 5초쯤 걸린다. `tables.md`에 표가, `calls.json`에 호출마다 이유, 필요한 조각, 종료 코드, 출력이 남는다. `--against`는 다른 버전의 결과와 비교해 조각이나 git의 출력이 달라진 호출을 적는다.

## 세는 방법

- 이유는 `gitd explain`의 출력이다. stdin이 있는 호출은 Node 클라이언트가 보내지 않으므로 `client stdin`으로 적는다.
- `explain`은 처음 걸린 이유 하나만 보인다. 남은 이유는 [`fallback-pieces.mjs`](fallback-pieces.mjs)가 옵션, 자리표시자, 명령, 조건을 하나씩 지금 받는 형태로 바꿔 찾는다. 다 바꾼 호출은 `explain`이 `native`라고 답해야 하고, 조각 하나만 남겨도 `native`면 그 조각은 필요 없는 것으로 보고 뺀다. 다 바꿔도 fallback이면 도구가 실패하므로, 표에 없는 새 이유가 조용히 빠지지 않는다.
- 어떤 호출은 필요한 조각이 모두 들어가야 직접 처리로 바뀐다고 센다. 형태만 본 수이고, 구현이 저장소의 설정이나 상태 때문에 넘기는 경우는 들어 있지 않다.
- 같은 호출을 git과 stdio helper로 돌려 stdout, stderr, 종료 코드를 비교한다.

## 호출열

기존 48건, 독립 24건, #112의 best 22건과 typical 28건(best를 포함한다)에 [`calls-apps.json`](calls-apps.json)의 앱 11개를 더했다. 이 파일은 앱마다 저장소, 태그, 커밋, 앞에 붙는 인자(`prefix`), 앱이 주는 환경 변수(`env`)를, 호출마다 소스의 파일과 줄(`at`)을 적는다. `{HEAD}` 같은 이름은 fixture의 값으로 채운다.

- 앱: git 실행 파일을 자식 프로세스로 부르는 공개 앱의 2026-12-24 최신 릴리스. Node와 TypeScript 앱을 먼저 고르고, 다른 언어의 앱을 더해 Node 앱만의 습관인지 가린다. simple-git은 여러 앱이 쓰는 라이브러리다.
- 호출: 모든 앱에서 같은 기능만 본다. 저장소 찾기, status, 브랜치와 ref 목록, HEAD·upstream·앞뒤 개수, remote와 설정, stash, worktree와 submodule, 로그 한 쪽, 커밋 상세, 파일 내용·diff·blame·ignore다. 기본 설정과 git 2.44 이상에서 타는 분기를 쓰고 앱 안에서 겹치는 호출은 한 번만 적는다. 쓰기, 네트워크, `--version`, 저장소 밖 호출은 뺐다.
- 언제(`when`): 소스에서 새로 고침, 감시, 타이머, 포커스에 이어지면 `background`, 저장소를 열 때면 `open`, 사용자의 조작에만 이어지면 `user`, 가리지 못했으면 `unknown`이다. 얼마나 자주 도는지는 소스로 알 수 없어 적지 않는다.

앱 수를 함께 보는 이유는 호출이 많은 앱 하나가 순위를 정하지 않게 하려는 것이다.

## 이 표로 알 수 없는 것

- 실제 앱의 호출 빈도와 Windows의 결과.
- 앱이 주는 환경 변수의 효과. 도구는 fixture의 환경 하나로 돈다. `GIT_EXEC_PATH`, `GIT_TRACE2_EVENT`, `GIT_NO_LAZY_FETCH`처럼 데몬이 모르는 `GIT_*`가 있으면 인자와 상관없이 `environment` 단계에서 넘어간다.
- fixture에 없는 상태: tag, 병합 커밋, 이름 바꾸기, submodule, 추가 worktree, 큰 저장소.
