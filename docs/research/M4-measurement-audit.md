# M4 독립 측정 감사 (#129)

**상태 — 통합 SHA와 최종 원자료 대기.** 아래 표는 재현 절차를 시험한 과거 실행이다.
#128의 최종 보고서 대조 결과는 같은 SHA에서 새로 수집한 원자료가 도착한 뒤 기록한다.

| 과거 실행 | 확인한 근거 | 해석 범위 |
|---|---|---|
| [v0.2.0 교차 검증](https://github.com/kywoo26/gitd-lab/actions/runs/48583705119) | `5fbd74df5ce68f3f48639a3fcfe6459fd1bae73b`, Ubuntu·Windows × Git 2.44.0·2.56.0. 네 셀 모두 best 17 native / 5 fallback, typical 17 / 11. | #112는 200파일·1,617디렉터리에서 best clean 22건, typical dirty 28건을 재생한다. |
| [#83 공유 실험](R12b-status-sharing.md) | 합성 저장소 디렉터리 열거 1,818 → 1,618회. Linux 주입 모델 기존/실험 654.80 / 653.14 ms. | 별도 fixture와 실험 빌드. 운영 경로 status의 대체 표본으로 사용할 수 없다. |
| [#127 첫 응답](https://github.com/kywoo26/gitd-lab/actions/runs/48585685690) | 두 잡 로그의 30회 중앙값. fallback Linux 1.636 → 0.784 ms, Windows 25.610 → 4.182 ms. Windows helper의 직접 자식은 30회 모두 1 → 0. | 기동부터 첫 응답까지다. native는 Windows 27.463 → 27.099 ms, 직접 자식 1 → 1. run에 보존된 artifact가 없어 개별 시간의 중앙값은 독립 재계산할 수 없다. |
| [#165 앱 비용](https://github.com/kywoo26/gitd-lab/actions/runs/48588754604) | Git 버전마다 세션 18행, status 16행. best spawn/cold/warm 실행 이미지 22/8/5, typical 29/15/12. | PR 실행의 API head는 `e0fd1c8`, 두 metadata의 checkout은 `81b115b`. 최종 SHA 판정에 사용할 수 없다. |

## 수집 경계와 입력 식별

조율이 지정한 전체 SHA 및 세 run ID(전체 행렬, 교차 버전, Linux 앱 비용)를 사용한다.
각 run의 attempt, event, head SHA, job 결론, artifact ID·digest를 보존하고 checkout SHA와 비교한다.
재시도하면 채택한 시도의 job과 artifact를 짝짓는다. 다운로드 예시는 저장소 루트에서 실행한다.

```sh
repo=kywoo26/gitd-lab
for id in "$matrix_run" "$git_run" "$app_run"; do
  dir=".scratch/audit/$id"
  mkdir -p "$dir"
  gh api "repos/$repo/actions/runs/$id" > "$dir/run.json"
  jq -e --arg sha "$sha" '.head_sha == $sha' "$dir/run.json" || exit 1
  gh api --paginate --slurp "repos/$repo/actions/runs/$id/artifacts?per_page=100" > "$dir/artifacts.json"
  gh run download "$id" -R "$repo" -D "$dir/raw" || exit 1
  (cd "$dir/raw" && find . -type f -print0 | sort -z | xargs -0 sha256sum) > "$dir/files.sha256"
done
```

[동결 규칙](../../bench/node/R8-HOLDOUT.md)은 기존 48건과 독립 24건을 구분한다.
동결 커밋 `b6f5464`의 LF 바이트를 기준으로 두 입력의 SHA-256을 확인했다.

```sh
for f in calls-agent-loop.json calls-r8-holdout.json; do
  git show "b6f5464:bench/node/$f" | sha256sum
  git show "${sha}:bench/node/$f" | sha256sum
done
```

순서대로 `dd508e501699a86fe8785ab7e44f9bfe75b1bff7927d9fe9f01d0ef203b23522`,
`64077cf5f03a8e71775498c1fa0f909583c5fdc9edffe469cd868e689ea69c44`다.
고정 표본의 호출 순서·argv·stdin을 행별로 맞춘다. 각 OS·버전의 coverage.json에서
git/helper의 stdoutBase64·stderrBase64를 디코딩해 바이트로 비교하고 종료 코드를
비교한다. helper의 native/fallback과 daemon 표시를 독립 집계한다. stdin이 있는
holdout 8행은 클라이언트 fallback, 8·9·20행은 기준 Git 종료 1이다. 결측과
불일치도 원분모에 남긴다. 두 OS에서 fixture 절대 경로가 다를 수 있으므로
바이트 비교의 기준은 각 셀의 Git이다. 생성식 시험은 engines.log에서 해당 SHA의
시험 목록과 실행 건수, 종료 결과를 확인한다.

## 앱 세션과 status 원로그 검산

다음은 #170을 호출하지 않는 Python 3 계산이다. 저장소 루트에서
`python3 - "$dir"/raw/app-cost-linux-git-*/field-replay.json`에 아래 코드를
표준 입력으로 넘긴다. 과거 실행에는 같은 이름의 #165 파일 두 개를 사용했다.

```python
import itertools
import json
import sys
from collections import Counter
from pathlib import Path

def records(log, tag):
    return [line.split(maxsplit=2) for line in log.splitlines() if line.startswith(tag + " ")]

def counts(log, pid):
    rows = [value.split() for _, key, value in records(log, "O") if key == pid]
    assert len(rows) == 1
    return list(map(int, rows[0]))

bench = Path("bench/node")
best = json.loads((bench / "calls-app-best.json").read_text())
typical = best + json.loads((bench / "calls-app-typical-extra.json").read_text())
for filename in sys.argv[1:]:
    data = json.loads(Path(filename).read_text())
    expected = set(itertools.product(("best", "typical"), (0, 300, 1000), ("git spawn", "cold", "warm")))
    oracles = {r["scenario"]: [c["code"] for c in r["calls"]] for r in data["rows"]
               if r["phase"] == "git spawn" and r["delayMs"] == 0}
    for row in data["rows"]:
        key = row["scenario"], row["delayMs"], row["phase"]
        expected.remove(key)
        calls = row["calls"]
        assert [c["argv"] for c in calls] == (best if key[0] == "best" else typical)
        assert all(c["equal"] and not c["bypass"] for c in calls)
        assert not row["processError"] and row["ms"] >= 0
        assert [c["code"] for c in calls] == oracles[key[0]]
        routes = Counter(c["route"] for c in calls)
        assert set(routes) <= ({"spawn"} if key[2] == "git spawn" else {"native", "fallback"})
        assert routes == Counter(row["routes"])
        images = Counter(Path(path).name for _, _, path in records(row["shimLog"], "P"))
        assert images.total() == row["processes"] and images["gitd"] == row["helperStarts"]
        print(data["gitVersion"], *key, routes, images, row["ms"])
    assert not expected
    expected = set(itertools.product(("best", "typical"), ("--porcelain=v2", "--porcelain=v1"),
                                     (0, 1000), ("git spawn", "warm")))
    for row in data["status"]:
        expected.remove((row["scenario"], row["argv"][1], row["openUs"], row["phase"]))
        assert row["delayMs"] == 0 and row["statUs"] == row["openUs"] // 10
        assert row["equal"] and row["primed"]
        if row["phase"] == "warm":
            assert row["route"] == "native"
            [pid] = [p for _, p, path in records(row["beforeLog"], "P") if Path(path).name == "gitd"]
            before = counts(row["beforeLog"], pid)
        else:
            assert row["route"] == "spawn"
            [(_, pid, _)] = records(row["shimLog"], "P")
            before = [0, 0]
        delta = [a-b for a, b in zip(counts(row["shimLog"], pid), before)]
        assert delta == [row["counts"]["open"], row["counts"]["stat"]]
        print(data["gitVersion"], row["scenario"], row["argv"], row["phase"], row["openUs"], delta, row["ms"])
    assert not expected
```

시간은 행 전체 wall time(ms)이다. 0/300/1,000 ms는 시작 지연이며 각 조합은
단회 관측이다. 지연별 시간을 합치거나 호출 시간 합을 세션 시간으로 대체하지 않는다.
typical의 29개 시작에는 stash 자식 Git이 들어간다. Linux P 로그는 Node 밖의
실행 이미지를 센다. Windows의 직계 자식 수와 4688 후손 트리 계측은 별개다.
status open/stat 가격은 0/0 또는 1,000/100 **µs**이며 실패한 훅 진입도 센다.
fd 전용 fstat 계열, 직접 syscall, libc 내부 우회와 opendir는 제외된다.
helper 예열·기동과 계수 스냅샷은 요청 시간에서 제외된다. [계측 계약](../../bench/node/APP-COST-MATRIX.md)

## 전체 행렬 및 보고서 대조 기준

- workflow의 확장된 셀 목록과 artifact 목록을 먼저 대조한다. OS·저장소·보호 상태·정착·동시성·모사 조건·mode별로 묶고, 누락/실패 셀에는 job과 사유를 단다. 검증되지 않은 보호 상태나 프로세스 수에는 0을 채우지 않는다.
- 형태별 원시 runs의 seconds를 ms로 바꾸고 helper samples의 ms는 그대로 쓴다. 각 표의 첫 호출과 반복 표본 범위를 확인한다. 유효 표본을 정렬해 홀수는 가운데 값, 짝수는 중앙 두 값의 평균을 취한다. 각 셀에 원래 분모, 유효 n, mismatch 수와 폐기 이유를 함께 남긴다.
- 세션 표는 rounds를 mode별로 나눠 전체 세션 ms의 중앙값을 구하고, 호출별 route를 합산한다. 이미지 표는 Linux 모드별 shim 로그 구간, Windows는 C0 포착 여부와 4688의 시각·부모 PID를 확인한다. 출력 불일치나 계측 실패 시간은 폐기한다.
- 각 원자료 키를 #128의 표 행과 일대일 대응시킨 뒤 원정밀 값·단위·표시 반올림·분모·null을 대조한다. 행 누락과 중복도 차이로 기록한다. #112와 두 고정 호출열은 각각 별도 분모를 유지한다.

### 고정 호출열 독립 집계

아래 코드는 원자료 디렉터리별 `coverage.json` 경로를 인자로 받는다.
실행 디렉터리는 동결 입력을 포함한 저장소 루트다. 누락된 호출은 행 번호로
찾고 초과·중복 행과 입력 바꿔치기는 오류로 처리한다.

```python
import base64
import hashlib
import json
import sys
from collections import Counter
from pathlib import Path

for filename in sys.argv[1:]:
    doc = json.loads(Path(filename).read_text())
    suites = {s["file"]: s for s in doc["suites"]}
    assert len(doc["suites"]) == len(suites) == 2
    for name, size in [("calls-agent-loop.json", 48), ("calls-r8-holdout.json", 24)]:
        suite = suites[name]
        source = (Path("bench/node") / name).read_bytes()
        assert hashlib.sha256(source).hexdigest() == suite["sha256"]
        inputs = json.loads(source)
        assert len(inputs) == suite["denominator"] == size
        calls = suite.get("calls", [])
        by_index = {row["row"]: row for row in calls}
        assert len(by_index) == len(calls) and set(by_index) <= set(range(1, size + 1))
        result = Counter()
        for i, entry in enumerate(inputs, 1):
            row = by_index.get(i)
            if row is None:
                result["missing"] += 1
                continue
            entry = entry if isinstance(entry, dict) else {"argv": entry}
            assert entry == {k: row[k] for k in ("argv", "input") if k in row}
            git, helper = row["git"], row["helper"]
            if "error" in git or "error" in helper:
                result["missing"] += 1
                continue
            pairs = [(base64.b64decode(git[k], validate=True),
                      base64.b64decode(helper[k], validate=True))
                     for k in ("stdoutBase64", "stderrBase64")]
            same = git["code"] == helper["code"] and all(a == b for a, b in pairs)
            route = helper["route"]
            bypass = "input" in entry
            valid = (route in (["fallback"] if bypass else ["native", "fallback"])
                     and helper["daemon"] is (not bypass))
            result["mismatch"] += not same
            result["invalidRoute"] += not valid
            result["stdinBypass"] += bypass and valid
            result["gitFailures"] += git["code"] != 0
            result["oracleError"] += size == 24 and git["code"] != int(i in (8, 9, 20))
            if same and valid:
                result[route] += 1
        print(filename, doc["platform"], doc["gitVersion"], name, size, dict(result))
```

절차 확인용 로컬 Linux checkout `9debfbf`에서 Git 2.44.0과 2.56.0 각각
기존 40/8, 독립 4/20(native/fallback), 세 출력 불일치·결측·route 오류 0건을
얻었다. 독립 입력의 stdin 우회는 버전마다 1건이다. 이 값은 최종 측정에서 제외한다.

### 반복 중앙값과 출판 표의 대조 예제

[과거 전체 행렬](https://github.com/kywoo26/gitd-lab/actions/runs/48490640339)의
`matrix-ubuntu-cargo-forms-plain`에서 읽기·쓰기 형태별 첫 호출을 분리하고
나머지 표본의 중앙값을 출판 JSON과 대조한다. 아래 코드는 artifact 루트와
`forms.json`을 인자로 받는다. 모든 OS·보호 상태로 확장할 때에는 해당 셀의
키를 사용하며 무효 형태·결측 비교군은 null 여부를 별도로 대조한다.

```python
import json
import sys
from pathlib import Path
from statistics import median

root, table = map(Path, sys.argv[1:])
def read(path):
    return json.loads(path.read_text())

rows = [r for r in read(table) if (r["os"], r["repo"], r["defender"]) == ("ubuntu", "cargo", None)]
published = {(r["form"], mode): v for r in rows for mode, v in r["variants"].items() if v}
raw = {}
for section in ("forms", "writes"):
    for cell in read(root / section / "results.json"):
        assert not cell["mismatch"] and all(s["matches_a0"] for s in cell["runs"])
        mode = {"a0": "git", "b": "gitc"}[cell["variant"]]
        key = cell["scenario"], mode
        assert key not in raw
        raw[key] = [s["seconds"] * 1000 for s in cell["runs"]]
    for cell in read(root / section / "helper/results.json"):
        assert all(s["equal"] for s in cell["samples"])
        key = cell["name"], "helper"
        assert key not in raw
        raw[key] = [s["ms"] for s in cell["samples"]]
assert raw.keys() == published.keys()
for key, values in raw.items():
    v = published[key]
    assert (values[0], len(values)-1, median(values[1:])) == (v["first_ms"], v["n"], v["median_ms"]), key
print(len(raw), "matched form/mode rows")
```

이 과거 셀의 20형태 × 3비교군, 총 60행에서 첫 시간·반복 n·반복 중앙값이 일치했다.
