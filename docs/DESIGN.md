# 설계

## 문제

보안 프로그램이 프로세스 생성과 파일 열기에 끼어드는 Windows에서는 `git` 호출의 비용이 "일의 양"이 아니라 "프로세스 수와 파일 열기 수"로 정해진다. 그래서 줄일 대상은 호출당 프로세스 수다.

native git 2.56.0 기준선([R5](research/R5-target-repos-baseline.md))에서 본 것:

- `status`, `log`, `diff`, `show`, `rev-parse`, `blame`, `switch`는 자식 프로세스가 0개다. 호출 1번에 프로세스 1개(Windows 래퍼를 거치면 2개, [R2b](research/R2b-git-for-windows.md))다.
- `submodule status`는 서브모듈 10개인 rust repo에서 자식이 41개다. `pull`은 9개, `fetch`는 4~6개, `stash` 왕복과 hook 있는 `commit`은 3개다.

따라서 이득이 나는 곳은 둘이다.

1. 호출자가 프로세스를 띄우지 않고 데몬에 붙는 경우. 읽기 명령의 프로세스 1개가 0개가 된다. Electron(Node) 앱, 셸 함수, 에이전트가 여기에 든다.
2. git이 자식을 여럿 띄우는 명령을 데몬 안에서 한 번에 처리하는 경우. `submodule status`가 대표다.

얇은 exe 클라이언트는 그 자체가 프로세스 1개라서 읽기 명령에서는 이득이 없다. 이 점을 숨기지 않고 비교군으로 잰다.

## 구조

```
호출자 ──(로컬 소켓)── gitd ──┬─ gix로 직접 처리 (프로세스 0개)
 gitc.exe / Node / 셸 함수     └─ fallback: 호출자가 진짜 git 실행
```

- **gitd**: 사용자당 하나 뜨는 상주 데몬. Linux는 Unix domain socket, Windows는 named pipe로 듣는다. 연결마다 스레드 하나를 쓴다. Windows는 겹침 I/O의 완료와 시간 제한을 처리할 런타임을 공유한다.
- **요청**: git CLI와 같은 인자를 그대로 받는다. `{"v": 2, "cwd": "...", "argv": ["status", "--porcelain=v2"], "env": {...}}`.
- **라우터**: 인자가 "직접 처리하는 형태" 목록과 맞고 저장소 조건도 지원 범위면 gix로 처리한다. 아니면 출력을 내기 전에 `{"fallback":true}`로 답하고, 호출자가 자기 환경에서 진짜 git을 실행한다. 그래서 모든 git 명령이 동작하고, 빨라지는 것은 직접 처리하는 형태뿐이다.
- **fallback 이유**: 라우터는 판정과 함께 처음 걸린 단계(환경, 인자, git 버전, 저장소, 설정, 명령 모듈)를 `native::Reason`으로 돌려준다. 응답 프레임에는 싣지 않고, 같은 함수(`native::answer`)를 한 번 부르는 `gitd explain <git 인자>...`가 JSON으로 보인다([사용법](FIELD-GUIDE.md#호출이-fallback한-이유-보기)). 명령 모듈 안의 이유는 구분하지 않고 명령 이름까지만 낸다.
- **왜 데몬이 대신 실행하지 않는가**: 데몬은 호출자의 환경 변수, stdin, 터미널을 모른다. 같은 `rev-parse HEAD`도 호출자의 `GIT_DIR`에 따라 답이 다르다. 호출자가 직접 실행하면 이 문제가 없고 데몬 쪽 코드도 줄어든다. 첫 뼈대(#2)의 데몬 쪽 실행은 `GITD_RUN_GIT=1`로 켜는 전송 시험용으로만 남았다.
- **호출자가 데몬에 보내지 않는 경우**: 저장소 해석을 바꾸는 `GIT_*` 변수가 있을 때, stdin이 필요한 명령일 때, 경로나 인자가 UTF-8이 아닐 때. 프로세스형 클라이언트는 stdout이 터미널일 때도(pager).
- **환경 일치**: 설정과 출력을 바꿀 수 있는 변수(`HOME`, `GIT_*`, `LC_*`, `TZ` 등)는 요청에 싣고, 데몬은 자기 환경과 다르면 fallback으로 답한다. 데몬은 처음 띄운 호출자의 환경으로 살기 때문이다(chg의 `confighash`, [R6b](research/R6b-vcs-daemons.md)). Git 소스와 대조 시험에서 로컬 읽기에 영향이 없는 것으로 확인한 SSH·자격 증명 변수는 데몬에서 비교 예외로 둔다([규약 3절](PROTOCOL.md#3-요청)).
- **명령 모듈**: `gitd-proto`의 `form`이 "직접 처리하는 형태" 표이고 클라이언트와 데몬이 같이 쓴다. 데몬의 `native/`에는 명령마다 모듈 하나가 "인자(form) → 저장소 조건 → 출력"의 순서로 출력 전체를 메모리에 만든 뒤 보낸다. 조건 하나라도 어긋나면 아무것도 보내기 전에 fallback이다. 저장소 조건에는 설정도 든다. git은 설정을 읽으면서 값을 검증하고 거부하면 죽으므로, 데몬은 그 명령이 읽는 절의 키가 모두 허용 목록에 있고 값이 그 종류의 좁은 정규형(수는 선행 0 없는 십진수, 불리언과 열거값은 정한 철자 그대로 등)일 때만 직접 처리한다(`native/config/`). 공통 규칙과 형태별로 읽는 절을 같은 규칙 표에서 고른다. 형태가 선택한 모든 키를 종류별 값 말뭉치로 진짜 git과 대조하는 생성식 시험(`crates/gitd/tests/config_values.rs`)이 이 경계를 지키고, 키를 더하면 시험이 따라온다.
- **직접 처리의 기준**: 진짜 git과 stdout, stderr, 종료 코드가 바이트까지 같아야 한다. 그래서 사람용 출력이 아니라 도구가 쓰는 기계용 형태(`--porcelain`, `--format`)부터 넣는다.
- **데몬은 프로그램을 실행하지 않는다**: 데몬은 버전과 gix 경로의 일회 초기화를 마친 뒤 외부 프로그램 없이 직접 처리한다. 설정이 가리키는 필터 드라이버, textconv, hook, fsmonitor hook이 모두 해당한다. 데몬의 환경으로 돌면 결과가 다를 수 있고, fallback 뒤에 진짜 git이 한 번 더 돌리면 호출자가 두 번째 실행의 결과를 받으며, 호출자가 맡긴 적 없는 실행이다. 그런 프로그램이 필요한 호출은 **아무것도 실행하기 전에** fallback한다. status·diff는 gix에 파일 내용을 읽히지 않는다. 줄 끝은 `status/content.rs`가 직접 변환하고, 다른 변환이 걸린 파일은 git에 넘긴다. gix에는 필터 드라이버를 뺀 설정을 준다(`status/rules.rs`의 `without_drivers`). 생성식 시험이 필터에 표식을 남기게 해서 데몬이 돌린 적이 없음을 확인한다.
- **기준 git 버전**: "진짜 git"은 git 2.44 이상을 뜻한다. git 버전에 따라 출력이 갈리는 형태는 2.44 이상의 동작을 따르고, 그 사실을 해당 모듈에 적는다(예: 중첩 태그의 `%(*objectname)`은 2.44부터 최종 객체를 가리킨다). 2.44 이상끼리 답이 갈리는 상태는 버전을 따지지 않고 fallback한다. 예를 들어 크기가 index와 다르지만 줄 끝을 변환하면 내용이 같은 파일을 `status`가 2.98 전에는 수정됨으로, 2.98부터는 그대로인 것으로 답한다(`status/content.rs`). 이것을 가리려고 줄 끝 변환이 걸리고 크기가 다른 파일은 읽는다.
  공유 데몬과 stdio helper는 인자와 환경이 직접 처리 대상인 첫 요청에서 자기 환경의 git 버전을 한 번 확인한다. 2.44 미만이거나 확인에 실패하면 수명 내내 fallback으로 답한다.
- **손상된 저장소에서의 경계**: 계약은 (가) 일관된 저장소와 (나) git이 파일을 **여는 시점에** 알아채는 손상(깨진 저장소 구조, 형식이 틀린 packed-refs, 서명·버전·크기가 틀린 commit-graph·multi-pack-index·pack 색인)까지다. (나)는 공용 조건이 판정해 fallback한다. 보조 색인이 열리기는 하지만 **내용이 객체와 어긋나는** 손상(예: commit-graph의 부모 위치가 틀림)은 계약 밖이다. git은 그 상태에서 색인을 믿고 답하거나 읽는 도중에 죽는데, 이를 따라 하려면 읽는 항목마다 색인과 객체를 대조해야 하고, 조용히 틀리는 상태를 똑같이 흉내 내는 것은 목표가 아니다. 형태가 git과 같은 출처(색인이 있으면 색인)에서 읽도록 구현돼 있으면 자연히 같아지고, 아니면 데몬은 객체 기준으로 답한다. 같은 종류로, 디렉터리의 mtime을 일부러 되돌려 git의 untracked cache가 낡은 답을 내는 상태도 계약 밖이고, 데몬은 작업 트리의 실제 상태로 답한다(untracked cache가 켜진 저장소를 그 때문에 fallback하지는 않는다). 이 경계는 보고서의 한계에 적는다.
- **쓰기와 네트워크**: 운영 경로에서 데몬은 저장소를 바꾸지 않는다. commit, checkout, fetch, push, stash, submodule update는 직접 처리하지 않는다. hook, 서명, credential, LFS가 그대로 동작한다([R3](research/R3-rust-git-libs.md)).
- **exe 클라이언트의 손익**: `gitc`는 그 자체가 프로세스 1개다. 직접 처리하는 읽기 명령에서도 git 1개가 `gitc` 1개로 바뀔 뿐이라 프로세스 수 이득은 없다([R2a](research/R2a-git-internals.md)). `gitc`는 셸과 스크립트용 호환 경로이고, 이득의 본체는 프로세스 없는 호출자다.

### 읽기 엔진과 명령 등록

클라이언트는 git 인자를 그대로 보낸다. `gitd-proto/src/form/`에서 명령별로 인자를 끝까지 소비해 허용된 조각을 형식화하고, `gitd/src/native/`에서 그 조각을 저장소 조건과 대조해 답한다. 아래 표는 후속 PR이 맡을 파일 경계다. 경로는 두 디렉터리를 기준으로 하며, 공용 조각은 처음 쓰는 PR에서 구현한다.

| 엔진 | 입력 → 결과 | 구현을 맡는 PR과 모듈 |
|---|---|---|
| 리비전 표현 | 이름·타입 접미사·트리 경로·범위 끝점 → 객체 또는 경로 | #115가 `rev_parse`, `symbolic_ref`와 공용 이름 해석을 맡는다. #116은 `tree_path`, `cat_file`, `show`에서 객체 존재와 blob 읽기를 맡는다. |
| 리비전 순회 | 시작·제외 커밋, 개수·방향 → 도달 여부, 개수, 순서 있는 커밋 | #120이 `merge_base`, `rev_list`와 공용 순회를 맡는다. #125가 이를 써서 `rev_list`와 `log`의 범위·역순을 확장한다. |
| 커밋 포맷 | 커밋과 자리표시자·리터럴의 열 → 메시지 바이트 | #119가 `form/log.rs`와 `native/log/`의 포맷 해석과 출력을 맡는다. #125는 이 포맷에 순회 결과를 넘긴다. |
| ref 포맷 | ref 접두사와 atom 열 → 선택한 ref별 바이트 | #117이 `for_each_ref`의 접두사·이름·symref·HEAD를, #126이 같은 모듈의 upstream atom을 맡는다. #227로 linked worktree에서도 공통 ref와 작업 트리별 HEAD·전용 ref를 구분한다. |
| 작업 트리 상태 | porcelain 버전·종결자·미추적·서브모듈 옵션 → 상태 레코드 | #118이 `status`를 맡는다. #83의 디렉터리 열거는 상태 검사 내부에서 한 요청 동안 공유한다. |
| 나열 | 트리·index·비교 대상과 경로 조건 → 정렬한 이름·stage·변경 종류 | #123이 `ls_tree`, `ls_files`를, #124가 `diff`의 이름 출력을 맡는다. |

명령 이름, 파서, `Form` 변형, 응답 함수는 `gitd-proto/src/form/commands.rs`의 같은 행에 등록한다. 이 표로 클라이언트·데몬 공용 파서와 데몬의 빠짐없는 분기를 만든다. 기존 명령의 옵션이나 atom은 그 명령의 인자 타입과 응답 모듈에서 확장한다. 새 명령을 맡은 PR은 등록 행과 대표 argv를 추가하고, 그 명령이 읽는 설정과 작업 트리 조건도 확인한다.

명령 앞의 `-c <키>=<값>`은 git처럼 가장 나중에 읽는 설정 파일로 다룬다. 모든 명령이 몇 번이든 받고, 이 요청에만 적용한다. 받을 키의 목록은 따로 없다. gix의 명령행 설정으로 넘겨 설정 파일과 같은 규칙 표로 판정하므로, 파일에서 받는 값은 `-c`로도 받고 파일에서 거절하는 값은 뒤의 `-c`가 덮어도 거절한다. git이 서브모듈 안에서 도는 git에 `-c`를 넘기듯, 데몬도 서브모듈을 같은 설정으로 연다.

`-c`가 설정 파일과 다르게 읽히는 아래 경우는 출력 전에 fallback한다. 앞의 셋은 규칙 표의 `COMMAND_LINE_RULES`에, 마지막은 `form::parse`에 있다.

- git이 저장소의 설정 파일에서만 읽는 `core.bare`, `core.worktree`, `core.repositoryFormatVersion`, `extensions.*`. git은 `-c`를 무시하고 gix는 `core.worktree`를 따른다.
- 다른 파일을 읽게 하는 `include.path`와 `includeIf.*`. gix는 `-c`에서 온 것을 읽지 않는다.
- 저장소를 믿을지 정하는 `safe.*`. `safe.bareRepository=all|explicit`만 받는다.
- 표기를 gix가 git과 다르게 읽는 것: `=`이 없는 것, 키나 값의 앞뒤에 공백이 있는 것(git은 그대로 읽고 gix는 잘라 낸다), section 이름이 빈 키.

거꾸로 규칙 표가 거절하는 빈 값을 `-c`에서는 받기도 한다. `-c core.fsmonitor=`처럼 비워 보내면 git이 "없음"으로 읽는 것을 확인한 키(`native/config/table.rs`의 `EMPTY_IS_NONE`)다. 설정 파일에서는 gix가 빈 값과 `=` 없는 키를 구별하지 못하므로 이 예외를 두지 않는다.

`core.quotePath`가 `false`여도 `status`·`diff`·`ls-files`·`ls-tree`는 큰따옴표와 탭을 이스케이프한다. `-z`를 쓰면 경로 바이트를 그대로 내보낸다.

설정 파일에 `[gitoxide]` section의 키가 하나라도 있으면 모든 명령을 fallback한다(`native/config`). Git은 이 section을 무시하지만 gix는 이것으로 교체 ref의 경로, index 파일, ref namespace 등을 바꾼다. gix가 환경 변수로 만든 같은 이름의 section은 답을 바꾸는 `GIX_PARSE_PRECIOUS`만 막는다.

`includeIf`의 조건은 git과 gix가 다른 값과 비교할 때가 있다. linked worktree에서 git은 그 worktree의 전용 디렉터리를, gix는 공통 디렉터리를 보고, HEAD가 symbolic ref를 여러 번 거치면 git은 마지막 브랜치를, gix는 첫 이름을 본다. 그래서 git의 답을 확신할 수 있는 조건만 git이 비교하는 값으로 한 번 더 판정하고, gix가 읽은 파일과 어긋나거나 확신할 수 없으면 출력 전에 fallback한다. git의 규칙을 모두 옮기면 드문 표기에서 조금씩 어긋나 틀린 답이 되지만, 넘기면 느려질 뿐이다. 어떤 조건을 판정하는지는 `native/include_condition.rs`, 포함한 파일을 어떻게 대조하는지는 `native/config_files.rs`의 머리말에 있다.

`rev-parse`의 위치 옵션은 저장소를 따로 해석하지 않는다. 이미 연 저장소의 작업 트리, git 디렉터리, 공통 디렉터리와 현재 폴더에서 git의 표기만 만들고, 어느 표기인지 확신할 수 없으면 출력 전에 fallback한다. 상위 폴더에 저장소가 있을 때의 `--show-superproject-working-tree`도 답을 만들지 않고 넘긴다. 옵션별 규칙은 `native/rev_parse.rs`의 주석에, 자리별 route는 시험 표(`crates/gitc/tests/common/repo_location.rs`)에 있다.

미지원 조각 하나, 모호한 리비전, 재현할 수 없는 진단 중 하나라도 만나면 요청 전체를 fallback한다. 엔진은 결과를 메모리에 모으고 전송은 모든 검사가 성공한 뒤 시작한다. 뒤쪽 레코드에서 실패해도 첫 프레임은 [규약](PROTOCOL.md)의 fallback이다. 엔진을 확장하는 PR은 허용·미지원 조각을 고정된 순서로 조합해 route를 검사하고, native인 경우 git 2.44, 2.56, 2.98의 stdout·stderr·종료 코드와 대조한다.

리비전을 받는 명령은 모두 같은 표기를 받는다. 문법은 `form/revision.rs`의 `Rev::parse` 하나, 객체 ID를 얻는 길은 `native/revision.rs`의 `resolve` 하나다. 명령마다 제한을 따로 두지 않는다. `status`와 `submodule status`가 안에서 읽는 HEAD도 `resolve`로 해석한다.

- **받는 표기:** HEAD, 소문자 40자리 전체 ID, ref 이름. 이름은 짧은 이름(`main`, `v1.0`, `origin/main`, `origin`)과 전체 이름(`refs/heads/main`)이 모두 되고 브랜치, 태그, 원격 추적 ref를 가리지 않는다.
- **git에 넘기는 표기:** 축약·대문자 ID, 연산자(`~`, `^`, `@{…}`, `@`), ASCII 영숫자와 `.`·`_`·`-`·`/` 밖의 글자가 든 이름, 다른 작업 트리의 ref를 가리킬 수 있는 `main-worktree/`·`worktrees/`로 시작하는 이름.

`resolve`는 gix로 ref를 찾지 않고 git의 files backend처럼 ref 파일을 직접 읽는다. gix는 ref로 가는 심볼릭 링크를 따라가지 않고 ID 바로 뒤에 붙은 글자를 넘어가는데, git은 그 링크를 ref로 읽고 그 글자는 깨진 ref로 보아 경고한다.

- git이 이름을 찾는 여섯 자리(`REF_RULES`)를 모두 읽는다. 이름은 ref가 **정확히 하나**일 때, 전체 ID는 **하나도 없을 때** 받는다. 둘 이상이면 git이 경고하거나, 경고를 껐으면(`core.warnAmbiguousRefs=false`) 먼저 찾은 것을 고르므로 넘긴다. 같은 자리의 디렉터리는 ref가 아니다.
- symbolic ref는 git과 같은 깊이까지 따라간다. 대상이 없거나 더 깊으면 넘긴다. 심볼릭 링크는 다른 ref 파일로 이어질 때 그 파일을 읽고, 링크에 적힌 문자열이 `refs/`로 시작하거나 링크가 끊어졌으면 넘긴다.
- 파일의 내용이 git이 읽는 형식이 아니면 넘긴다. loose 파일이 없거나 그 자리가 디렉터리일 때만 packed-refs를 본다. 디렉터리로 가는 링크이면 보지 않는다.
- 요청을 처리하는 동안 packed-refs가 바뀌면 넘긴다(`native/packed_refs.rs`). gix는 mtime이 더 늦어졌을 때만 다시 읽어, 그렇지 않은 새 파일을 놓치고 옛 ID를 낸다. 그래서 검사한 내용이 gix가 읽어 둔 내용과 같은지 처음에 보고, 크기·mtime·inode·ctime(Windows에서는 크기와 mtime)이 그대로인지 끝에 본다. 이 검사는 저장소를 여는 모든 명령에 걸린다.
- `refs/` 밖에서 읽는 파일은 HEAD뿐이다. `.git`에 `ORIG_HEAD`나 `config`처럼 이름이 같은 다른 파일이 있으면 넘긴다. symbolic ref가 중간에 `ORIG_HEAD` 같은 파일을 거쳐도 넘긴다. git은 따라가지만 직접 읽을 만큼 쓰이는 형태가 아니다.
- `refs/bisect/`, `refs/worktree/`, `refs/rewritten/`으로 시작하는 이름은 그 작업 트리의 git 디렉터리에서 찾는다. 영문 대문자와 `-`, `_`만으로 된 이름(HEAD, `ORIG_HEAD`, `TOPIC`)도 `refs/`를 붙이지 않은 첫 자리는 거기서 찾는다. 나머지는 공용 디렉터리에서 찾는다.

`resolve`가 준 ID가 커밋이라는 보장은 없다. 태그 객체, 트리, blob을 가리키는 ref와 없는 객체의 ID도 그대로 나온다. `rev-parse`는 git처럼 그 ID를 출력하고, 나머지 명령은 커밋을 읽지 못하면 넘긴다. 주석 태그를 커밋으로 벗기지 않는다. 예외는 둘이다. `cat-file -s <전체 ID>`는 종류와 상관없이 크기를 내고, `cat-file -e <rev>^{tree}`는 태그를 벗겨 트리까지 따라간다.

같은 이름의 파일이 작업 트리에 있을 때는 git의 답이 달라지는 호출만 넘긴다. `--`를 생략한 `diff`와 범위, 적은 그대로의 인자(`HEAD:./a`이면 그 문자열)가 파일 이름인 `show <rev>:<path>`다. `rev-parse`, `ls-tree`, `cat-file`, `merge-base`와 `--`를 붙인 호출은 파일이 있어도 답이 같다.

Windows의 `show <rev>:<path>`는 조건이 다르다. 콜론 앞이 한 글자이면 드라이브 이름으로, 그보다 길면 파일의 스트림을 가리키는 이름으로 읽힐 수 있어서다. 한 글자 이름은 숫자라도 넘긴다. 더 긴 이름은 현재 디렉터리에 그 이름의 파일이나 폴더가 있으면, 스트림이 있는지 보지 않고 넘긴다. HEAD와 전체 ID는 파일을 보지 않고 받는다.

경로를 받는 명령은 git이 글자 그대로 찾는다고 확신하는 표기만 받는다. `show <rev>:./<path>`는 `rev-parse --show-prefix`가 내는 현재 폴더에 이어 붙인 경로로 읽고, 속성도 그 경로로 찾는다. pathspec magic은 `ls-files --stage`의 `:(literal)`만 받는다. 다른 magic, `..`, 끝의 `/`, `ls-tree`의 여러 경로처럼 규칙이 따로 있는 표기는 출력 전에 fallback한다. 명령별 표기는 `form/`의 주석에, 경로와 자리별 route는 시험 표(`crates/gitc/tests/common/path_forms.rs`)에 있다.

`show`는 인자 말고도 기본 notes ref를 이름으로 찾는다. git은 `refs/notes/commits`도 여섯 자리에서 찾으므로, `refs/tags/refs/notes/commits`처럼 어느 자리에든 ref가 있으면 넘긴다.

표기, 명령, ref의 상태를 더하면 `crates/gitc/tests/common/rev_spellings.rs`의 표에 한 줄을 더한다. 표기 한 줄은 모든 명령에 걸린다.

객체를 읽는 명령은 `native/objects.rs`의 공용 판정을 거친다. Git은 객체를 읽을 때마다 `refs/replace/`를, 커밋을 해석할 때마다 `info/grafts`를 적용하고 경고도 내므로, 둘 중 하나라도 있으면 출력 전에 fallback한다. 새 명령이 지킬 규칙은 다음과 같다.

- 객체를 읽기 전에 `Objects::new`를 부른다. index가 가리키는 blob을 읽거나 gix가 안에서 트리를 읽는 경우도 같다. 이 판정은 심볼릭 링크, ID가 아닌 이름, 하위 폴더에 있는 replace ref까지 본다. `refs/replace` 아래에 폴더나 Git이 건너뛰는 이름(`.`으로 시작하거나 `.lock`으로 끝남)의 파일만 있거나, 이름이 정확히 `refs/replace`인 ref만 있으면 교체 ref가 없는 것이다. 건너뛰는 이름이 폴더이면 gix가 그 안을 열므로 fallback한다. `info/grafts`는 파일이 없다고 확인될 때만 없는 것이다. `.git/info`가 폴더가 아니어서 조회가 실패하는 때도 fallback한다. ref 이름이나 index만 읽는 명령은 부르지 않는다.
- 객체는 `Objects`의 메서드로만 읽는다. `crates/gitd/clippy.toml`의 금지 목록에는 저장소, ref, ID에서 바로 객체를 읽는 gix 함수, 저장소를 받아 거기서 읽는 gix 함수(`gix::traverse`, `gix::diff` 등), 객체 저장소를 여는 함수가 있다. 이 목록의 함수를 부르면 clippy가 실패한다. 목록에 빠진 함수는 잡지 못한다. gix가 안에서 객체를 읽을 수 있는 비교 두 곳은 그 호출 문장에만 `#[expect]`를 두고, `Objects`나 `Judged`가 가진 저장소나 그 사본으로 부른다. `Objects`로 얻은 커밋과 트리에서 이어 읽는 메서드는 목록에 넣지 않았지만, 검사하지 않은 커밋이 나올 수 있는 것(`peel_*`, 트리 항목의 `object`)은 넣었다.
- 목록에 없는 것은 직접 확인한다. 속성·ignore 규칙과 작업 트리 순회(`attributes_only`, `excludes`, `pathspec`, `dirwalk` 등)는 작업 트리에 없는 속성·ignore 파일이 index에 있을 때만 그 blob을 읽는다. 객체를 읽지 않는 `ls-files`도 쓰는 함수라 막지 않았다. 팩이나 loose 파일을 경로로 직접 읽는 코드와, `Objects::bytes`나 다른 객체의 바이트를 커밋으로 해석하는 코드도 clippy가 가려내지 못한다. gix를 올리거나 gix의 feature를 더하면, 저장소나 gix의 객체 조회 trait(`Find`, `FindObjectOrHeader`, `Exists` 등)를 받는 공개 함수를 확장 trait의 메서드까지 목록과 대조한다. 이름이 바뀌어 아무 함수도 가리키지 않는 항목은 `cargo xtask lint`가 실패로 알린다.
- 부모를 따라가거나 기준 커밋과 비교하는 `log`, `rev-list`, `merge-base`, `diff <기준>`은 더 엄하다. 공용 디렉터리의 `refs/replace`가 없거나 빈 폴더일 때만 직접 처리한다(`no_loose_replace_refs`). 심볼릭 링크이면 어디로 이어지든 fallback한다. `log`는 이름이 정확히 `refs/replace`인 ref가 packed이거나 linked worktree 전용이어도 fallback한다. packed이면 데몬이 `%D`에서 그 이름을 빠뜨리고, 전용이면 Git이 보지 않는 ref를 gix가 찾기 때문이다.
- 작업 트리를 비교할 때는 객체가 필요한지 비교하면서 안다(작업 트리에 없는 속성 파일, 예전 줄 끝). 그런 곳에는 `Judged`를 넘긴다. 객체를 읽기 전과 Git만 하는 읽기 앞에서 `Judged::judge`를 부르고, 받은 `Objects`로 읽는다. 판정은 요청마다 한 번이고, 객체를 읽지 않으면 하지 않는다. 줄 끝을 정하는 데 index의 blob이 필요하면 `Objects`로 읽고, 읽지 못하면 fallback한다. 손상된 객체를 Git만 여는 경우의 차이는 #261에 있다. 속성은 gix의 stack으로 찾지 않는다. 파일의 우선순위와 매크로 재정의가 git과 다르기 때문이다(`status/attributes.rs`). 줄 끝은 git의 순서로 본 값만 쓴다. 다른 변환(`filter`의 드라이버, `ident`, `working-tree-encoding`)은 git의 순서와 gix의 순서 가운데 하나라도 걸렸다고 하면 fallback한다. 설치 위치의 시스템 속성 파일은 gix가 찾은 설정 파일의 자리에서 찾으므로, `/etc`가 아닌 곳에 설치하고 시스템 설정이 비어 있는 git에서는 놓칠 수 있다.
- `Objects`가 주는 커밋은 `commit`으로 읽든 종류를 모르고 `find`로 읽든 헤더 검사(`objects::header`)를 통과한 것뿐이다. 부모 줄의 형식이 틀리거나 어느 부모든 그 커밋의 트리와 ID가 같으면 fallback한다. Git은 트리의 종류를 이미 알고 있어 그 ID를 부모로 받아들이지 않는다. 이 검사에 부모 객체를 따로 열 필요는 없다.
- 공용 헤더 검사는 트리와 부모 줄만 보고, 대문자 ID도 받는다. 이보다 엄한 조건은 그 명령에 둔다. 부모를 따라가는 형태와 `diff <기준>`은 원본 커밋을 `log::parse`로 해석한다. 이 함수는 대문자 ID, `author`로 시작하지 않는 줄, 그다음 `committer` 줄에서 읽지 못하는 시각을 거절한다. author의 이름과 시각은 보지 않는다. 단일 ref `log`가 commit-graph에서 읽은 커밋은 순회 때 원본을 해석하지 않으므로 순회에는 이 검사가 없다. 트리의 경로를 찾는 `cat-file`, `show`, `ls-tree`는 트리 ID가 대문자이면 fallback한다. `cat-file -e <rev>^{commit}`과 `%(*objectname)`은 gix가 커밋 전체를 해석하지 못하면 fallback한다.
- shallow 파일은 이 판정에 넣지 않고 형태마다 따로 판단한다. `status`(`-b` 없음), `ls-tree`, `cat-file`의 경로·크기 조회와 `^{tree}`는 shallow 저장소에서도 직접 처리한다. 커밋의 부모를 따라가는 형태와 `show`, `cat-file -e <rev>^{commit}`, `diff <기준>`, `for-each-ref`는 fallback한다.
- `crates/gitc/tests/common/object_states.rs`가 모든 대표 argv를 저장소 상태 표와 교차한다. 명령을 더하면 `route`에서 분류하고, 상태를 더하면 표에 한 줄을 더한다.

### 프로토콜

Node, pwsh, zsh가 의존성 없이 말할 수 있게 단순하게 둔다. 아래는 요약이고, 원본은 [`PROTOCOL.md`](PROTOCOL.md)다. 소켓 이름, 버전, 오류, 연결이 끊겼을 때의 규칙은 그 문서에 있다.

- 요청: JSON 한 줄. 규약 버전 `"v":2`와 비교할 환경(`env`)을 싣는다.
- 응답: 프레임의 나열. 프레임은 JSON 헤더 한 줄과, 헤더가 `len`을 가지면 그 길이의 원시 바이트다.
  - `{"stream":"stdout","len":123}` 뒤에 123바이트
  - `{"stream":"stderr","len":45}` 뒤에 45바이트
  - `{"exit":0,"route":"native"}` 로 끝난다. `route`는 벤치가 직접 처리 비율을 세는 데 쓴다.
  - 직접 처리하지 못하면 다른 프레임 없이 `{"fallback":true}` 하나만 보낸다.
  - 요청을 받아들이지 못하면(모르는 버전 등) 다른 프레임 없이 `{"error":"..."}` 하나만 보낸다. 호출자는 fallback과 같이 진짜 git을 실행한다.
- git 출력에는 UTF-8이 아닌 경로가 올 수 있어서 본문은 JSON 문자열에 넣지 않는다.

### 캐시와 무효화

첫 판은 캐시하지 않는다. 요청마다 저장소를 열고 끝나면 닫는다. 프로세스 생성을 없애는 효과를 먼저 이것만으로 재고, 열린 저장소를 재사용하는 캐시는 수치가 필요를 보일 때 더한다.

캐시를 더할 때의 조건(설계 검토, 이슈 #1):

- 내용으로 주소가 정해지는 것(객체)만 재사용하고 index, HEAD, ref, 설정은 요청마다 다시 읽는다. Windows에서는 파일 시각에 기댄 캐시를 믿기 어렵다([R1](research/R1-prior-art.md)).
- 진짜 git으로 설정의 include 파일을 바꾸거나 다른 worktree를 갱신한 뒤에도 응답이 git과 같아야 한다.
- Windows에서 읽기 요청 사이에 외부 `git gc`와 repack이 성공하고 이전 pack이 실제로 지워져야 한다.

### 수명

- 클라이언트가 연결에 실패하면 데몬을 띄우고 다시 붙는다.
- 데몬은 처리 중인 요청이 없는 채로 일정 시간(기본 10분)이 지나면 스스로 끝난다. 서비스 설치는 하지 않는다.
- `GITD_DISABLE=1`이면 어떤 클라이언트도 데몬에 붙거나 데몬을 띄우지 않는다.
- 소켓은 현재 사용자만 접근할 수 있어야 한다.

## 배치 형태

같은 엔진과 같은 규약을 세 가지 형태로 쓸 수 있다. 어느 것이 맞는지는 호출자가 몇이냐에 달려 있다([R7](research/R7-spawn-avoidance-catalog.md)).

| 형태 | 연결 | 맞는 경우 | 치르는 값 |
|---|---|---|---|
| 공유 데몬 | 로컬 소켓, named pipe | 호출자가 여럿(셸, 에이전트, 여러 앱) | 종단점 보안, 수명과 버전 관리 |
| 앱 소유 helper | 앱이 한 번 띄운 자식의 stdin·stdout | 호출자가 앱 하나(Electron) | 앱마다 프로세스 1개 |
| 프로세스 안 애드온 | 함수 호출 | 지연이 가장 중요하고 배포를 감당할 때 | 플랫폼별 빌드, 앱과 같이 죽음 |

앱 소유 helper는 듣는 종단점이 없어서 파이프 선점이나 접근 제어 문제가 없고, 앱이 끝나면 같이 끝나며, 앱이 자기 버전의 helper를 싣고 다니므로 버전 협상도 필요 없다. 선례는 esbuild의 Node 패키지다. 상주 서버를 걷어낸 사례(Turborepo, 2026-02)가 있으므로 세 형태를 같은 호출열로 재서 고른다.

## 비교군

| 기호 | 구성 | 호출당 프로세스 |
|---|---|---|
| A0 | 진짜 git을 직접 실행 | 1 + git의 자식 |
| A0w | Windows 래퍼(`cmd\git.exe`)를 거쳐 실행 | 2 + git의 자식 |
| A1 | A0에 설정 튜닝과 git 내장 데몬: `maintenance.auto=false`, `core.fsmonitor=true`, `core.untrackedCache=true` | 1 + git의 자식(줄어듦) |
| B | `gitc`(얇은 exe) → gitd | 1 (+ 넘긴 경우 git) |
| C0 | Node 프로세스 안에서 git을 spawn | 1 + git의 자식 |
| C0w | Windows Node에서 래퍼(`cmd\git.exe`)를 거쳐 실행 | 2 + git의 자식 |
| C1 | Node 프로세스 안에서 소켓으로 공유 데몬에 요청 | 0 (+ fallback이면 git) |
| C1u | Windows named pipe의 왕복 비용 측정. 서버 신원 미확인, 벤치 전용 | 0 (+ fallback이면 git) |
| C2 | Node 프로세스가 띄운 helper에 stdin·stdout으로 요청 | 0 (+ fallback이면 git) |
| E | 데몬 없이 같은 라우터를 한 번 실행 | 1 |

판단의 중심은 같은 Node 프로세스 안에서 같은 호출 순서를 재생한 결과다. Linux에서는 C0 대 C1·C2, Windows에서는 C0·C0w 대 C2를 비교한다. 데몬이나 helper가 꺼진 첫 호출과 반복 호출을 따로 잰다. A0 대 B는 얇은 exe를 거치는 비용을 볼 뿐이다.

Windows의 Node는 파이프 서버 신원을 확인할 수 없어 [공유 데몬에 연결하지 않는다](PROTOCOL.md#서버-신원-확인). 제품 경로는 앱이 직접 띄우는 C2다. Node의 `createClient({ maxConnections: 4 })`는 겹친 호출에 필요한 연결을 상한까지 연다. 기본 상한은 4다. 소켓 연결은 한 데몬을 공유하고, stdio 연결마다 helper를 하나 띄운다. 재생 벤치에서 `--max-connections`로 상한을 바꿔 비교할 수 있다.

C1u는 같은 Node 재생 벤치에서 Windows 파이프 비용을 따로 측정할 때만 `--allow-unverified-pipe`로 켠다.

- **동등한 git을 기준으로 잰다.** Windows C0는 실제 `git.exe`의 절대 경로로 부른다. C0w는 래퍼를 거치는 비용을 보여 준다. A1 옵션(fsmonitor, maintenance)은 하나씩 켜서 잰다.
- **직접 처리 비율을 함께 낸다.** 호출 전체를 분모로 직접 처리, fallback, 출력 불일치 건수를 싣고, fallback으로 진짜 git을 돌린 시간도 총시간에 넣는다. 불일치는 숨기지 않고 실패로 센다.
- **IPC를 뺀 상한도 잰다.** 같은 처리 함수를 한 프로세스 안에서 반복 호출한 시간을 재서, Node 애드온으로 넣었을 때의 상한(바인딩 비용 제외)을 본다. 데몬과 애드온 중 무엇이 나은지는 이 차이와 배포 조건으로 판단한다.

## 지연 모사

비용 모델은 `T ≈ N_proc × c_proc + N_open × c_open + 순수 실행 시간`이다([R4](research/R4-windows-interception.md)). 구조 비교는 `N_proc`와 `N_open`이 결정하므로, 모든 결과에 시간과 함께 프로세스 수를 싣는다.

- **Linux**: `LD_PRELOAD` 라이브러리가 모든 프로세스의 시작 시점에 지연(평균과 난수 폭 설정)을 넣고, 설정하면 파일 열기에도 건당 지연을 넣는다. 프로세스 수와 열기 수를 세어 기록한다. 데몬도 이 라이브러리 아래에서 띄워 데몬이 실행하는 git이 같은 비용을 내게 한다.
  - R4는 커널 수준인 fanotify 권한 이벤트를 주 도구로 권했지만, 이 머신에는 비밀번호 없는 sudo가 없어서 쓸 수 없다. `LD_PRELOAD`는 정적 링크와 libc를 거치지 않는 바이너리를 놓치는데, 측정 대상(git, sh, node, 우리 Rust 바이너리)은 모두 glibc 동적 링크다. 이 한계는 보고서에 적는다.
- **Windows**: GitHub Actions 러너는 이미지가 Defender 실시간 감시를 끄고 `C:\`와 `D:\`를 제외해 둔다. 그래서 기본 상태를 "보안 개입 없음" 대조군으로 쓰고, 프로브 단계에서 Defender를 다시 켤 수 있는지 확인해 되면 두 번째 조건으로 잰다. 안 되면 그 사실을 결과에 적는다.
- **투영**: Windows에서는 측정한 시간에 `프로세스 수 × 추가 지연`을 더한 예상 시간을 함께 낸다. 이 계산이 맞는지는 Linux에서 실제로 지연을 넣은 측정과 대조한다.
- **이 모사가 말해 주는 범위**: 지연 곡선은 "프로세스당 추가 비용이 얼마를 넘으면 순위가 바뀌는가"라는 민감도만 보여준다. 사내 제품의 실제 비용은 exe마다, 첫 실행과 반복마다 다를 수 있고 병렬 자식은 단순 합이 아니다. 사내 결론은 사내 PC에서 같은 Node 호출열을 재는 프로브로만 낸다.
- **프로세스 수의 뜻**: Linux에서는 shim이 기록한 "새로 실행된 이미지 수"를 쓴다. Trace2의 `child_start`는 git이 띄운 자식만 세고 Windows 래퍼를 놓치므로 추정으로만 표시하고, Windows 수치는 OS의 프로세스 생성 기록과 대조한 뒤에 투영에 넣는다. 지연 단계마다 데몬을 그 단계의 환경으로 새로 띄운다.
- 지연 값은 0, 100ms, 300ms, 1s로 바꿔 가며 잰다. 사내의 실제 값은 측정 프로브로 따로 잰다.

## 측정 대상

개발 흐름에서 자주 쓰이거나 프로세스를 많이 띄우는 것부터 한다.

- 읽기: `status --porcelain=v2 -b`, `rev-parse HEAD`, `log -n 20 --format=...`, `diff --name-status`, `submodule status`
- 쓰기(넘김): `add` + `commit`(hook 유무), `stash` 왕복, 로컬 미러 `fetch`와 `pull`
- 합성: 개발 루프(status → diff → add → commit → status), 에이전트 루프(읽기 명령 반복)

수치는 진짜 git과 출력이 일치할 때만 유효하다. 대상 저장소는 측정 전에 index를 정착시키고 정착 여부를 기록한다.

## 단일 커밋과 범위 순회 직접 처리

- `diff [--cached] --name-only`와 `--name-status`의 단일 기준, `log -1 --format=<템플릿> <기준> --`의 기준은 [공용 리비전 표기](#읽기-엔진과-명령-등록)다. 커밋을 확인할 수 없으면 출력 전에 fallback한다. `diff`에서 마지막 `--`를 생략하면 같은 이름의 작업 트리 경로가 있어도 fallback한다.
- `rev-list --parents A..B [--]`는 기본 날짜순으로 커밋 ID와 원래 부모 ID를 출력한다. 범위 밖의 부모도 출력한다. `--parents`는 범위 앞뒤에 둘 수 있다. `--`를 생략하면 같은 이름의 작업 트리 경로가 있는 요청은 fallback한다.
- `log [--reverse] [<개수 제한>] --format=<템플릿> [-z] A..B --`는 기존 포맷 조각과 개수 표기, `--pretty=` 별칭을 조합한다. 옵션과 범위는 마지막 `--` 앞에서 순서를 바꿀 수 있다. 개수 제한은 역순으로 바꾸기 전에 적용한다. 기존의 개수 제한이 있는 HEAD 및 단건 ref 요청도 `--reverse`를 쓸 수 있다.
- 두 점 범위의 양 끝도 공용 리비전 표기다. 생략한 끝점, 세 점 범위, 축약 ID, revision 연산자, 모호한 이름, 경로 필터, 순서·이력 필터와 `rev-list --parents`에 덧붙인 다른 옵션은 fallback한다. 저장소에 shallow 경계, graft, replace ref가 있어도 fallback한다.
- `log`와 `rev-list`의 범위, `merge-base --is-ancestor`는 히스토리 끝까지 읽지 않는다(`native/revision_walk/`). git이 멈추는 곳까지는 반드시 읽고, 그보다 조금 더 읽을 수 있다. git이 읽은 커밋을 빠뜨리면 git의 오류나 경고를 놓치기 때문이다.
  - 범위는 `revision.c`의 `limit_list`를 따라 날짜순으로 걷는다. 남은 것이 모두 제외 쪽이고 마지막으로 찾은 커밋보다 오래되면, git은 5개를, 데몬은 16개를 더 보고 멈춘다.
  - `--is-ancestor`는 commit-graph의 세대 번호가 있으면 `can_all_from_reach_with_flag`처럼 첫 부모부터 깊이 우선으로, 없으면 `paint_down_to_common`처럼 날짜순으로 걷는다. 둘은 읽는 커밋이 다르다. 번호가 있는지는 git처럼 맨 위층의 첫 커밋만 보고 정하고(`generation_numbers_enabled`), 번호가 0인 커밋은 graph 밖의 커밋처럼 다룬다. 아래층에만 번호가 있으면 git은 날짜보다 번호를 앞세우므로, 날짜순으로 읽은 커밋에 번호가 있으면 fallback한다.
  - 읽은 커밋 가운데 검증에 실패한 객체, 부모보다 오래된 커밋, 객체와 부모나 시각이 다른 commit-graph 기록, 트리 줄이 커밋(`%D`를 쓰면 ref가 가리키는 태그나 blob도)을 가리키는 것이 있거나, 읽지 않은 채 남은 부모가 커밋이 아니면 fallback한다. 읽지 않은 더 깊은 곳의 이상은 git도 모르므로 답에 넣지 않는다. 그래서 시각이 뒤집힌 커밋이 깊은 곳에 있으면 git처럼 이론상의 차집합과 다른 개수를 낼 수 있다.
  - 날짜순 `--is-ancestor`는 마지막 날짜의 커밋을 모두 읽는다. 같은 시각 안에서 읽는 양이 git 버전마다 다르기 때문이다. 그래서 같은 시각의 커밋이 많으면 git보다 훨씬 많이 읽고, 그 수가 아래 상한을 넘으면 `A A`처럼 git이 둘만 읽는 호출도 fallback한다.
  - 요청 하나가 읽는 커밋은 16,384개까지다. 읽지 않고 종류만 확인하는 부모도 따로 16,384개까지다. 넘으면 출력 전에 fallback한다. 여기까지 읽고 버리는 시간은 Linux에서 0.1초 안팎으로, 프로세스 생성에 보안 프로그램이 개입하는 PC의 git 시작 비용(775 ms, #110)보다 훨씬 작다.
  - `status -b`와 `%(upstream:track)`의 앞뒤 커밋 수는 `native/history.rs`가 따로 센다. git도 이 수는 병합 기준을 먼저 구하는 `A...B`로 세어 멈추는 자리가 다르다.

## crate

경계는 "누가 무엇에 의존해도 되는가"로 정한다. 클라이언트 exe는 시작 비용이 곧 성능이라 gix 같은 무거운 의존성을 끌어오면 안 된다.

| crate | 내용 | 의존 |
|---|---|---|
| `crates/gitd-proto` | 전송 규약: 요청·프레임 타입, 읽기·쓰기, 소켓 이름, "직접 처리 후보인가" 판정, 연결과 데몬 기동. 규약의 원본은 [`PROTOCOL.md`](PROTOCOL.md) | 작게 유지. gix 금지 |
| `crates/gitd` | 데몬. 연결 처리와 수명, 그리고 명령마다 모듈 하나인 `native/` (gix) | `gitd-proto`, gix |
| `crates/gitc` | 얇은 클라이언트 exe | `gitd-proto`만 |
| `crates/testkit` | 시험용: 임시 저장소 fixture, 깨끗한 환경으로 진짜 git 실행, 출력 대조 | dev 전용 |
| `crates/gitd-bench` | 벤치 하니스 | `gitd-proto` |
| `crates/spawn-tax` | 지연 주입 `LD_PRELOAD` 라이브러리 (Linux 전용, `unsafe` 허용) | 독립 |
| `clients/` | Node, pwsh, zsh 클라이언트. `PROTOCOL.md`만 보고 구현 | — |

시험은 세 층이다. 단위 시험(순수 로직, `cargo xtask quick`), 진짜 git과의 대조 시험(`testkit`, `cargo xtask check`), 벤치(별도 워크플로). 느린 것이 빠른 것을 막지 않게 층을 섞지 않는다.

## 하지 않는 것

- 사람용 출력(`git status`의 긴 형식 등)의 재구현.
- 라이브러리로 하는 commit, push, checkout.
- 서비스 등록, 자동 업데이트, 설정 파일.
