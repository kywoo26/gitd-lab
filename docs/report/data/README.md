# 보고서 데이터

JSON이 원본이다. `bundle.js`는 같은 객체를 `window.GITD_REPORT_DATA`에 대입한 사본이며, 로컬 파일로 페이지를 열 때도 쓸 수 있다. 시간 단위는 ms, 해당 없는 값은 `null`이다.

| 파일 | 키와 의미 |
| --- | --- |
| `meta.json` | `commit`, `run_url`, `date`(UTC), `runners`(OS별 `image`, `git`, `cpu`(모델과 논리 CPU 수), Windows `defender_platform`), `repos`(`commit`, `tracked_files`, `submodules`, `settle.racy_before`·`racy_after`) |
| `forms.json` | `os`, `defender`, `repo`, `form`, `argv`, `expect`, `variants`(`git`, `wrapper`, `gitc`, `helper`), `mismatches`. 비교군별 반복 `median_ms`·`p10_ms`·`p90_ms`·`n`, `first_ms`, `processes`, 해당 시 `route` |
| `sessions.json` | `os`, `defender`, `repo`, `cell`, `calls`, `n_calls`, `concurrency`, `helpers`, `mode`, `session_ms`(`median`, `p10`, `p90`, `n`), `first_call_ms`, `later_call_ms`(`median`, `p90`), `routes`(`native`, `fallback`, `git`의 여러 세션 합), `mismatches` |
| `simulator.json` | `model`, `profile`, `delay_ms`, `cell`, `subject`(`kind`, `repo`, `form`·`variant` 또는 `calls`·`mode`), `ms`(`median`, `p10`, `p90`, `n`), `baseline_ms`, `processes`, `gitd_build` |
| `processes.json` | `os`, `source`, `subject`, `mode`, `n_calls`, `total`, `by_image`. 호출열에는 `cell`, `defender` 추가 |
| `submodules.json` | 형태별 시간과 같은 열, 추가로 `state`(`clean` 또는 `dirty-one`) |
| `probe.json` | OS별 `probe`, `calibrate`, `ab` 측정표 |

중앙값은 두 가운데 표본의 평균, p10·p90은 nearest rank다. 형태별 통계는 첫 표본을 빼고, 호출열의 첫 호출과 이후 호출도 따로 기록한다. 서로 다른 조건의 값이나 출력이 일치하지 않은 표본을 합치지 않는다. 호출열에서 한 비교군이라도 원본 출력과 다르면 그 호출열 조건의 시간 전체를 비운다.

`python3 bench/report-data.py --run <ID>`는 해당 실행의 `matrix-*` 산출물을 `.scratch/`에 내려받아 JSON 7개와 번들을 다시 만든다. `meta.json`의 러너 정보는 OS별 첫 형태 측정, 정착 전후 수는 저장소별 첫 형태 측정에서 가져온다. 같은 OS에서도 잡마다 이미지와 Git 버전이 달라질 수 있어 `meta.json`의 `cells`에 산출물 이름으로 실제 러너 정보와 정착 기록을 덧붙인다. 요청한 Defender 상태를 확인하지 못했거나 정착하지 않은 잡은 집계에서 제외한다.

`--allow-missing <산출물 이름>`을 주면 해당 칸을 건너뛰고 이름을 `meta.missing`에 기록한다. 여러 칸은 이 인자를 반복한다. 생략을 명시하지 않은 칸에서 계측이나 업로드가 끝나지 않았거나 산출물이 없으면 변환에 실패한다.

같은 저장소와 OS도 잡이 다르면 다른 VM에서 실행된다. 세션의 `cell`은 `meta.cells`의 산출물 이름이다. C2는 `cell`, `calls`, `concurrency`, `helpers`가 같은 C0와 짝지어 비교한다. Defender 켬과 끔의 차이에는 VM 차이도 포함된다. 끔 조건은 실시간 보호가 비활성일 때만 집계한다.

`forms.json`의 `expect`는 등록 형태에 대한 예측이고 `route`는 계측한 경로다. 저장소 조건 때문에 등록 형태도 fallback할 수 있다. `helper`는 해당 잡에서 같은 저장소에 연결한 `gitd --stdio`의 호출당 시간이다. 형태별 `processes`에는 반복 호출 하나의 프로세스 수를 기록한다. `processes.json`의 호출열은 동시성 1·상한 1의 기본 조건이다. `total`은 세션 한 번의 새 프로세스 수이고, 계수한 세션이 여럿이면 중앙값이다. 두 가운데 세션을 평균할 때는 `by_image`도 두 세션의 평균이다. `defender`와 세션의 `n_calls`는 최상위 키다. Windows는 4688의 프로세스 트리와 모드의 시간 구간, Linux는 shim의 별도 계수 실행에서 얻는다. 호출열의 `subject`는 `kind`, `repo`, `calls`를 담는다.

Windows는 4688 수집과 C0의 Git 시작을 확인한 뒤 프로세스 수를 기록한다. 수집 또는 루트 확인에 실패하면 `processes` 또는 `total`과 `by_image`는 `null`이다. 수집 상태 필드가 추가되기 전 실행의 4688 배열은 C0 시작 기록으로 검증한다. 부모가 생성된 시점부터 계보를 추적하고 요청 시간에 새로 생긴 프로세스만 센다. `by_image`는 `git`, `conhost`, `gitd`, `gitc` 등 관측된 이미지를 개별 키로 유지한다.

`simulator.json`은 `first_ms`, `route`, `mismatches`를 추가로 기록한다. v2의 `first_ms`는 새 에이전트에서 잰 값이다. 호출열에서는 각 세션의 첫 호출 중앙값이다. `baseline_ms`는 같은 잡에서 shim 없이 잰 값이다. 이 행렬의 stat 지연은 모두 0이고 `gitd_build`는 `default`다. P2는 민감도 분석용이다. `probe.json`은 각 프로브 출력의 ns 필드를 ms로 바꾼 값이며 `ab` 호출별 `matches`는 진짜 Git과의 비교 결과다.

모사 형태 행은 git과 gitc를 잰다. 상주 helper는 모사 호출열의 C2 행에서 측정한다.

읽기 호출열은 48건이다. 동시성 1·helper 상한 1에서는 OS별 전체 비교군을 사용하고, 나머지 행은 C0와 C2를 비교한다. 최종 행렬은 동시성 1·4·8마다 helper 상한 1·4를 비교하고, 동시성 4·상한 2도 기록한다. 모사 차트의 세션은 동시성 1이다. 쓰기 호출열은 명령이 앞선 결과에 의존하므로 순서대로 재생한다.

Windows의 Rust 측정은 일반 형태, 서브모듈 상태, 직렬 읽기, 병렬 읽기를 각각 `forms`, `submodules`, `read-loop`, `read-loop-parallel` 잡에서 얻는다. Rust의 추가 helper 상한은 `read-loop-helper-limits` 잡에서 얻는다. `forms.json`은 일반 형태와 깨끗한 서브모듈 상태를 한 배열에 담고, `sessions.json`은 직렬과 병렬을 `concurrency`로 구분한다.

## 최종 실행에서 확인한 것

최종 실행은 `294bbb6`의 [48490640339](https://github.com/kywoo26/gitd-lab/actions/runs/48490640339)이다. cargo와 Rust 쓰기 재생은 세 러너 조건에서 모두 불일치 0건이었다. Windows cargo의 `diff --name-status`는 Defender 켬·끔에서 gitc와 helper 모두 `native`였다. Rust의 status 네 형태는 Ubuntu의 깨끗한 상태와 서브모듈 하나를 수정한 상태 모두 `native`, Windows Defender 끔의 두 상태 모두 `fallback`이었다. Windows Rust의 서브모듈 측정 중 Defender 켬 조건은 잡 시간 제한 20분에 걸려 빠졌다. cargo 직렬 읽기 48건에서 Windows 켬·끔의 C0는 Git 48개와 conhost 48개, C2는 gitd 1개와 Git 1개를 기록했다. Ubuntu의 C0는 Git 48개, C2는 gitd 1개와 Git 1개였다.

재현 명령은 `python3 bench/report-data.py --run 48490640339 --allow-missing matrix-windows-rust-submodules-on`이다. 재시도한 Windows Rust·Defender 끔의 추가 helper 상한은 계측과 업로드를 마친 두 번째 시도의 산출물을 사용했다.
