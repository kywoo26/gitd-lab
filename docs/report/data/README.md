# 보고서 데이터

JSON이 원본이다. `bundle.js`는 같은 객체를 `window.GITD_REPORT_DATA`에 대입한 사본이며, 로컬 파일로 페이지를 열 때도 쓸 수 있다. 시간 단위는 ms, 해당 없는 값은 `null`이다.

| 파일 | 키와 의미 |
| --- | --- |
| `meta.json` | `commit`, `run_url`, `date`(UTC), `runners`(OS별 `image`, `git`, `cpu`, Windows `defender_platform`), `repos`(`commit`, `tracked_files`, `submodules`, `settle.racy_before`·`racy_after`) |
| `forms.json` | `os`, `defender`, `repo`, `form`, `argv`, `expect`, `variants`(`git`, `wrapper`, `gitc`, `helper`), `mismatches`. 비교군별 반복 `median_ms`·`p10_ms`·`p90_ms`·`n`, `first_ms`, `processes`, 해당 시 `route` |
| `sessions.json` | `os`, `defender`, `repo`, `calls`, `n_calls`, `concurrency`, `helpers`, `mode`, `session_ms`(`median`, `p10`, `p90`, `n`), `first_call_ms`, `later_call_ms`(`median`, `p90`), `routes`(`native`, `fallback`, `git`), `mismatches` |
| `simulator.json` | `model`, `profile`, `delay_ms`, `subject`(`kind`, `repo`, `form`·`variant` 또는 `calls`·`mode`), `ms`(`median`, `p10`, `p90`, `n`), `baseline_ms`, `processes`, `gitd_build` |
| `processes.json` | `os`, `source`, `subject`, `mode`, `total`, `by_image` |
| `submodules.json` | 형태별 시간과 같은 열, 추가로 `state`(`clean` 또는 `dirty-one`) |
| `probe.json` | OS별 `probe`, `calibrate`, `ab` 측정표 |

중앙값은 두 가운데 표본의 평균, p10·p90은 nearest rank다. 형태별 통계는 첫 표본을 빼고, 호출열의 첫 호출과 이후 호출도 따로 기록한다. 서로 다른 조건의 값이나 출력이 일치하지 않은 표본을 합치지 않는다.

페이지 연결용 견본은 실행 48473495706의 일부다. 당시 없던 Rust 서브모듈 행은 R5의 로컬 측정, Windows 프로브는 R11b의 실행 48450290388에서 가져왔다. 나머지 칸은 예행 실행에서 채운다.
