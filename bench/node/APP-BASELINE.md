# 앱 호출열 기준선 (#112)

[#110 부록](https://github.com/kywoo26/gitd-lab/issues/110)의 순서를
[calls-app-best.json](calls-app-best.json)에 옮겼다. 존재·부재 검사, 파일 두 개의
`show`, 양방향 조상 판정을 각각 두 호출로 펼치면 22건이다. typical은 같은
22건 뒤에 [6건](calls-app-typical-extra.json)을 붙인 28건이다. 요약에만 나오는
형태는 부록의 순서에서 위치를 알 수 없어 넣지 않았다.

부록에 생략된 실제 경로, ref, 작업 트리 상태는 아래와 같이 복원했다.

- 각 실행은 새 합성 저장소 두 개를 만든다. 루트 자체와 `.git`을 제외하면 각각
  200파일과 1,617디렉터리다. `docs` 1개, 상위 디렉터리 16개, 하위 디렉터리
  1,600개에 파일을 분산한다. 두 저장소의 index에는 각각 200항목이 있다.
- `main` 위에 커밋 하나를 올린 `topic`을 체크아웃한다. 로컬에서
  `origin/main`, `origin/topic`, 심볼릭 `origin/HEAD`와 `topic`의 upstream을
  만들고 stash 하나를 넣는다. fixture를 만들거나 재생할 때 원격에 접속하지 않는다.
- best의 index와 작업 트리는 HEAD와 같다. typical은 같은 이력 위에 staged 수정,
  unstaged 수정, 그리고 작업 트리에서 tracked 파일을 새 이름으로 옮겨 만든 삭제
  및 untracked 파일이 하나씩 있다. 이렇게 두 작업 트리의 파일 수를 맞춘다.
  `--ignore-submodules=dirty`는 호출 인자이며 fixture에 서브모듈은 없다.

재생 전에 디스크의 파일·디렉터리 수를 세고, Git으로 index 항목 수, ref,
upstream, stash 및 각 작업 트리 상태를 검증한다. Git과 helper에 같은 격리 환경을
주고, 각 시나리오에서 매번
호출 순서대로 실행하여 stdout과 stderr 바이트, 종료 코드를 비교한다. 사용 중인
브랜치에서도 같은 기준으로 반복 실행할 수 있다.

```sh
node bench/node/app-baseline.mjs --gitd target/debug/gitd --out .scratch/app-baseline
```

Windows 러너에서는 `gitd.exe`를 지정한다. `--git`으로 원하는 버전의 실제 Git
실행 파일을 고를 수 있다. 생략하면 PATH의 Git을 쓴다. 결과 디렉터리 아래
`best`와 `typical` 각각의 `results.json`에는 순서별 인자·종료 코드·route 및
대조 결과가 있고, `summary.md`에는 세션 시간이 있다. 출력이 다르거나 IPC를
우회하면 시간을 버리고 실행을 실패로 표시한다.

## v0.1.0 실측

Linux x86-64(WSL2)에서 `v0.1.0` 태그(`366650f`)의 release 빌드로 Git 2.44.0과
2.56.0을 각각 세 세션씩 실행했다. C0는 호출마다 Git을 띄우며, C2는 세션마다
새 `gitd --stdio`를 띄운다. `bench/profiles/p0x.toml`과 같은 태그의
`libspawn_tax.so`를 각각 `--profile`, `--preload`로 지정했다. 이 프로파일은
지연을 추가하지 않는다. 아래 프로세스 수는 shim에 기록된 Git·gitd 실행
이미지 수로, Node와 계측 에이전트는 범위 밖이다. 각 조합의 세 세션에서
같은 수를 얻었다.

| 호출열 | 방식 | spawn / native / fallback | Git / gitd 시작 (2.44.0) | Git / gitd 시작 (2.56.0) | 불일치 |
|---|---|---:|---:|---:|---:|
| best | C0 | 22 / 0 / 0 | 22 / 0 | 22 / 0 | 0 |
| best | C2 | 0 / 1 / 21 | 23 / 1 | 22 / 1 | 0 |
| typical | C0 | 28 / 0 / 0 | 29 / 0 | 29 / 0 | 0 |
| typical | C2 | 0 / 1 / 27 | 30 / 1 | 29 / 1 | 0 |

유일한 native 호출은 두 시나리오 모두 4번째인 `rev-parse HEAD`였다.
`ls-files --stage -z`는 이 태그가 지원하는 `-z` 없는 형태와 달라 fallback했다.
C2에는 helper와 기동 시의 `git --version`이 포함된다. 설치 경로도 달랐다.
`/usr/bin/git`(2.56.0)은 gix가 인식했다. 별도 경로의 소스 빌드(2.44.0)는
gix가 시스템 설정 위치를 확인하려고 기동 시 `git config`를 한 번 더 실행했다.
요청 없이 helper를 시작한 별도 Trace2 실행에서 두 기동 경로를 확인했다.

기동을 빼면 두 Git 버전에서 best는 #110과 같은 21회, typical은 #110의 27회보다
하나 많은 28회다. 별도 Trace2 실행에서 `stash list`가 합성 stash의 reflog를
읽으려고 자식 `git log`를 띄우는 것을 두 Git 버전에서 확인했다. #110의 원래
stash 내용과 작업 트리를 알 수 없어 원래 측정값과 차이가 난 이유는 확인할 수 없다.

두 OS의 CI에서는 같은 시나리오를 한 세션씩 재생하고 바이트와 종료 코드를
대조한다. 표의 프로세스 계측은 Linux에서 수행했다.
