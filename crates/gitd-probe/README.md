# gitd-probe

`cargo build --release -p gitd-probe`로 빌드한 `gitd-probe.exe` 하나를
사내 Windows PC로 복사한다. 일반 사용자 권한으로 다음과 같이 실행한다.

```powershell
.\gitd-probe.exe --dir C:\path\to\work --out result.json
```

`--dir` 기본값은 OS 임시 디렉터리, `--out` 기본값은 현재 디렉터리의
`gitd-probe.json`이다. 작업 디렉터리는 이미 있어야 한다.
`--quick`은 프로세스 6회와 4×10 파일로 줄인다. 기본값은 31회와 50×40 파일이다.

- `self`는 자식 시작부터 종료 확인까지 한 건, `self x4 wall`은 자식 4개를
  동시에 시작해 전부 종료할 때까지 한 묶음이다. 순차 건당 비용의 네 배와 비교한다.
- `PATH git`은 PATH에서 찾은 실행 파일 또는 래퍼, `actual git`은
  `git --exec-path`에서 찾은 실행 파일이다. 찾은 항목만 표시한다.
- `copied exe`와 `changed exe`는 새 경로의 동일 바이트 사본과 끝에 바이트를
  추가한 사본이다. 복사 직후의 첫 실행과 이후를 비교한다.
- 파일 행은 파일 한 개 또는 디렉터리 열거 한 건의 경과 시간이다.
  쓰기에서 디스크 동기화는 생략한다. stat과 open은 파일 생성 이후에 잰다.
- 텍스트 표는 ms, JSON은 정수 ns 단위다. 첫 회는 해당 측정 행의 첫 표본이다.
  나머지는 중앙값(정수 ns), 최근접 순위 p90, 최댓값으로 요약한다.
  반복 표본 10개 미만은 `small`로 표시한다.

Git A/B, 크기별 첫·둘째 열기, 동시 시작 및 IPC는 [사내 측정 안내](../../docs/FIELD-GUIDE.md)를 따른다.
