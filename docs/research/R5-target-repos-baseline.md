# R5 대상 저장소 실측과 native Git 기준선

기준일: 2026-12-10. Git 2.56.0. 전체 이력 clone. 규모 값은 직접 실행한 결과다.

## 저장소 규모

| 저장소 | `.git` | 커밋 | 추적 파일 | pack 수 | loose 객체 | pack 크기 (KiB) |
|---|---:|---:|---:|---:|---:|---:|
| rust-lang/rust | 1.4G | 356817 | 65294 | 1 | 0 | 1178052 |
| git/git | 328M | 86585 | 4877 | 1 | 0 | 333120 |
| rust-lang/cargo | 84M | 24848 | 3102 | 1 | 0 | 83716 |

## rust 서브모듈

GitHub API `.size` 단위는 KiB. 100,000 KiB 미만 10개를 골라 초기화했다.

| 경로 | 원격 저장소 | 크기 (KiB) | 선택 | 초기화 |
|---|---|---:|---|---|
| src/doc/nomicon | https://github.com/rust-lang/nomicon.git | 1401 | 예 | 완료 |
| src/tools/cargo | https://github.com/rust-lang/cargo.git | 77575 | 예 | 완료 |
| src/doc/reference | https://github.com/rust-lang/reference.git | 7069 | 예 | 완료 |
| src/doc/book | https://github.com/rust-lang/book.git | 72190 | 예 | 완료 |
| src/doc/rust-by-example | https://github.com/rust-lang/rust-by-example.git | 6595 | 예 | 완료 |
| src/doc/edition-guide | https://github.com/rust-lang/edition-guide.git | 4405 | 예 | 완료 |
| src/llvm-project | https://github.com/rust-lang/llvm-project.git | 3432095 | 아니오 | 아니오 |
| src/doc/embedded-book | https://github.com/rust-embedded/book.git | 2108 | 예 | 완료 |
| library/backtrace | https://github.com/rust-lang/backtrace-rs.git | 1722 | 예 | 완료 |
| src/tools/rustc-perf | https://github.com/rust-lang/rustc-perf.git | 87948 | 예 | 완료 |
| src/tools/enzyme | https://github.com/rust-lang/enzyme.git | 114679 | 아니오 | 아니오 |
| src/gcc | https://github.com/rust-lang/gcc.git | 3935029 | 아니오 | 아니오 |
| src/tpde | https://github.com/rust-lang/tpde.git | 5387 | 예 | 완료 |

## 기준선 측정

git version 2.56.0, Linux 6.18.58.1-microsoft-standard-WSL2 x86_64. Linux에서 순차 실행했다. 각 행은 5회 wall time의 중앙값·최소·최대이며, 자식 수는 별도의 1회 Trace2 실행에서 모든 깊이의 `child_start`를 합산한 값이다. 복합 명령은 두 명령의 시간과 자식 수를 합쳐 기록했다.

측정 스크립트는 `.scratch/r5/measure.py`에 있다. 저장소 루트에서 `python3 .scratch/r5/measure.py`를 실행하면 JSON과 이 절을 다시 생성한다. 프로세스 실행 환경은 `GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_PAGER=cat`으로 고정하고, 준비·복원·검증은 측정 시간에서 제외했다. 표준 출력은 버렸다. OS 캐시는 비우지 않았다.

파일 1개 수정에는 각 저장소의 `README.md`를 사용했다. 경로 제한 log와 blame에는 rust의 `INSTALL.md` (310줄), git의 `Documentation/git-am.adoc` (316줄), cargo의 `doc/book/src/faq.md` (309줄)을 사용했다. 작업 사본에는 서브모듈을 초기화하지 않은 상태로 일반 명령을 실행했다. `branch -a`와 `submodule status`는 원본 clone에서 실행했다. rust의 update에는 원본 인덱스의 사본과 이미 체크아웃된 서브모듈 10개의 경로를 사용했다. git의 update는 작업 사본에서 서브모듈을 미리 받아 실행했다. 두 update 모두 `--no-fetch`를 사용했다.

fetch와 pull은 로컬 bare 저장소를 사용했다. 변경이 있는 경우 README를 바꾼 커밋 하나를 전송했다. 작업 사본을 바꾸는 명령은 실행 전 refs와 객체 저장소를 복원했다. 유지보수가 복원과 겹치지 않도록 작업 사본과 미러에 `maintenance.autoDetach=false`를 설정했다.

원자료는 [R5-baseline.json](data/R5-baseline.json)에 있다.

| 저장소 | 명령 | 중앙값 (초) | 최소 (초) | 최대 (초) | child_start | 자식 argv 앞부분 | 비고 |
|---|---|---:|---:|---:|---:|---|---|
| rust | `status` | 0.130906 | 0.128514 | 0.138352 | 0 |  |  |
| rust | `status (파일 1개 수정)` | 0.057759 | 0.052885 | 0.136934 | 0 |  |  |
| rust | `diff (파일 1개 수정)` | 0.011614 | 0.009639 | 0.014523 | 0 |  |  |
| rust | `log -n 20 --oneline` | 0.001527 | 0.001444 | 0.001772 | 0 |  |  |
| rust | `log -n 200 --stat` | 0.187575 | 0.179831 | 0.191917 | 0 |  |  |
| rust | `log -n 20 -- INSTALL.md` | 0.349943 | 0.340427 | 0.365071 | 0 |  |  |
| rust | `diff HEAD~50 --stat` | 0.716328 | 0.705812 | 0.746158 | 0 |  |  |
| rust | `show HEAD` | 0.005141 | 0.004996 | 0.005444 | 0 |  |  |
| rust | `rev-parse HEAD` | 0.000691 | 0.000633 | 0.000774 | 0 |  |  |
| rust | `blame -- INSTALL.md` | 0.074249 | 0.073060 | 0.077844 | 0 |  |  |
| rust | `branch -a` | 0.000840 | 0.000779 | 0.000979 | 0 |  |  |
| rust | `switch --detach 왕복` | 0.112015 | 0.110795 | 0.118470 | 0 |  |  |
| rust | `add + commit (hook 없음)` | 2.406595 | 2.390439 | 2.428542 | 2 | `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| rust | `add + commit (pre-commit hook)` | 2.410276 | 2.367794 | 2.423986 | 3 | `pre-commit`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| rust | `stash + stash pop` | 0.340035 | 0.333244 | 0.342008 | 3 | `git update-index --ignore-skip-worktree-entries -z --add`, `git reset --hard -q --no-recurse-submodules`, `git status` |  |
| rust | `fetch (변경 없음)` | 2.347905 | 2.336130 | 2.356769 | 4 | `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/rust/upstream.git'`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| rust | `fetch (커밋 1개)` | 2.398186 | 2.350388 | 2.448389 | 6 | `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/rust/upstream.git'`, `git pack-objects --revs --stdout --thin`, `git unpack-objects -q --pack_header=2,3`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| rust | `pull (커밋 1개, fast-forward)` | 2.567289 | 2.422042 | 2.873763 | 9 | `git fetch --update-head-ok`, `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/rust/upstream.git'`, `git pack-objects --revs --stdout --thin`, `git unpack-objects -q --pack_header=2,3`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet` ×2, `git commit-graph write --split --reachable`, `git merge --ff-only FETCH_HEAD` |  |
| rust | `submodule status` | 0.201456 | 0.198337 | 0.210106 | 41 | `git-submodule status`, `git describe d902726a1dcdc1e1c66f73d1162181b5423c645b`, `git describe --tags d902726a1dcdc1e1c66f73d1162181b5423c645b`, `git describe --contains d902726a1dcdc1e1c66f73d1162181b5423c645b`, `git describe --all --always d902726a1dcdc1e1c66f73d1162181b5423c645b`, `git describe c976903459e37407cfa6964530ea3469957b3549`, `git describe --tags c976903459e37407cfa6964530ea3469957b3549`, `git describe --contains c976903459e37407cfa6964530ea3469957b3549`, `git describe --all --always c976903459e37407cfa6964530ea3469957b3549`, `git describe ab8544aeed7b792984366aa122ac19bd47ad9a2f`, `git describe --tags ab8544aeed7b792984366aa122ac19bd47ad9a2f`, `git describe --contains ab8544aeed7b792984366aa122ac19bd47ad9a2f`, `git describe --all --always ab8544aeed7b792984366aa122ac19bd47ad9a2f`, `git describe 637b4a0244e16ec391a60184ae0c86b550ffc24b`, `git describe --tags 637b4a0244e16ec391a60184ae0c86b550ffc24b`, `git describe --contains 637b4a0244e16ec391a60184ae0c86b550ffc24b`, `git describe --all --always 637b4a0244e16ec391a60184ae0c86b550ffc24b`, `git describe b0bb569883a3e65ab19d4f1adf1b8dbc1629d0a6`, `git describe --tags b0bb569883a3e65ab19d4f1adf1b8dbc1629d0a6`, `git describe --contains b0bb569883a3e65ab19d4f1adf1b8dbc1629d0a6`, `git describe --all --always b0bb569883a3e65ab19d4f1adf1b8dbc1629d0a6`, `git describe 8ae7bb4e14595acba232a957446c440066bafeb3`, `git describe --tags 8ae7bb4e14595acba232a957446c440066bafeb3`, `git describe --contains 8ae7bb4e14595acba232a957446c440066bafeb3`, `git describe --all --always 8ae7bb4e14595acba232a957446c440066bafeb3`, `git describe dcc14f912bf8790792a2df082eddc82ab2539229`, `git describe --tags dcc14f912bf8790792a2df082eddc82ab2539229`, `git describe --contains dcc14f912bf8790792a2df082eddc82ab2539229`, `git describe --all --always dcc14f912bf8790792a2df082eddc82ab2539229`, `git describe 17f7fa48a1bc3040f13acd3dcc62f335db328c70`, `git describe --tags 17f7fa48a1bc3040f13acd3dcc62f335db328c70`, `git describe --contains 17f7fa48a1bc3040f13acd3dcc62f335db328c70`, `git describe --all --always 17f7fa48a1bc3040f13acd3dcc62f335db328c70`, `git describe 14c7d7c674ddddb926dca0de8cb8ed416e45e061`, `git describe --tags 14c7d7c674ddddb926dca0de8cb8ed416e45e061`, `git describe --contains 14c7d7c674ddddb926dca0de8cb8ed416e45e061`, `git describe --all --always 14c7d7c674ddddb926dca0de8cb8ed416e45e061`, `git describe 050927ee81dc11a9e599fa2524ff0eef16daf51a`, `git describe --tags 050927ee81dc11a9e599fa2524ff0eef16daf51a`, `git describe --contains 050927ee81dc11a9e599fa2524ff0eef16daf51a`, `git describe --all --always 050927ee81dc11a9e599fa2524ff0eef16daf51a` |  |
| rust | `submodule update --init (이미 받은 상태)` | 0.021259 | 0.020812 | 0.022446 | 1 | `git-submodule update --init --no-fetch --` |  |
| git | `status` | 0.112169 | 0.109365 | 0.112386 | 0 |  |  |
| git | `status (파일 1개 수정)` | 0.004881 | 0.004497 | 0.111979 | 0 |  |  |
| git | `diff (파일 1개 수정)` | 0.001794 | 0.001767 | 0.002480 | 0 |  |  |
| git | `log -n 20 --oneline` | 0.001250 | 0.001182 | 0.001349 | 0 |  |  |
| git | `log -n 200 --stat` | 0.058334 | 0.058010 | 0.060123 | 0 |  |  |
| git | `log -n 20 -- Documentation/git-am.adoc` | 0.338627 | 0.326585 | 0.351225 | 0 |  |  |
| git | `diff HEAD~50 --stat` | 0.024772 | 0.024684 | 0.024943 | 0 |  |  |
| git | `show HEAD` | 0.001912 | 0.001849 | 0.002033 | 0 |  |  |
| git | `rev-parse HEAD` | 0.000625 | 0.000604 | 0.000648 | 0 |  |  |
| git | `blame -- Documentation/git-am.adoc` | 0.330086 | 0.327476 | 0.336875 | 0 |  |  |
| git | `branch -a` | 0.000881 | 0.000814 | 0.000978 | 0 |  |  |
| git | `switch --detach 왕복` | 0.021384 | 0.020779 | 0.022225 | 0 |  |  |
| git | `add + commit (hook 없음)` | 0.574205 | 0.560554 | 0.585473 | 2 | `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| git | `add + commit (pre-commit hook)` | 0.573360 | 0.544971 | 0.584734 | 3 | `pre-commit`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| git | `stash + stash pop` | 0.044568 | 0.040047 | 0.046613 | 3 | `git update-index --ignore-skip-worktree-entries -z --add`, `git reset --hard -q --no-recurse-submodules`, `git status` |  |
| git | `fetch (변경 없음)` | 0.582947 | 0.571217 | 0.589286 | 4 | `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/git/upstream.git'`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| git | `fetch (커밋 1개)` | 0.547855 | 0.541926 | 0.606115 | 6 | `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/git/upstream.git'`, `git pack-objects --revs --stdout --thin`, `git unpack-objects -q --pack_header=2,3`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| git | `pull (커밋 1개, fast-forward)` | 0.547969 | 0.546610 | 0.554444 | 9 | `git fetch --update-head-ok`, `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/git/upstream.git'`, `git pack-objects --revs --stdout --thin`, `git unpack-objects -q --pack_header=2,3`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet` ×2, `git commit-graph write --split --reachable`, `git merge --ff-only FETCH_HEAD` |  |
| git | `submodule status` | 0.012677 | 0.011917 | 0.012825 | 1 | `git-submodule status` |  |
| git | `submodule update --init (이미 받은 상태)` | 0.012377 | 0.012024 | 0.012841 | 1 | `git-submodule update --init --no-fetch --` |  |
| cargo | `status` | 0.046184 | 0.008777 | 0.047947 | 0 |  |  |
| cargo | `status (파일 1개 수정)` | 0.007895 | 0.007705 | 0.008955 | 0 |  |  |
| cargo | `diff (파일 1개 수정)` | 0.001889 | 0.001822 | 0.002138 | 0 |  |  |
| cargo | `log -n 20 --oneline` | 0.001041 | 0.001002 | 0.001129 | 0 |  |  |
| cargo | `log -n 200 --stat` | 0.083915 | 0.082956 | 0.084542 | 0 |  |  |
| cargo | `log -n 20 -- doc/book/src/faq.md` | 0.067788 | 0.066965 | 0.072868 | 0 |  |  |
| cargo | `diff HEAD~50 --stat` | 0.045747 | 0.045597 | 0.046688 | 0 |  |  |
| cargo | `show HEAD` | 0.000988 | 0.000954 | 0.001127 | 0 |  |  |
| cargo | `rev-parse HEAD` | 0.000657 | 0.000618 | 0.000824 | 0 |  |  |
| cargo | `blame -- doc/book/src/faq.md` | 0.069543 | 0.068285 | 0.070520 | 0 |  |  |
| cargo | `branch -a` | 0.000973 | 0.000916 | 0.001373 | 0 |  |  |
| cargo | `switch --detach 왕복` | 0.011824 | 0.011476 | 0.012120 | 0 |  |  |
| cargo | `add + commit (hook 없음)` | 0.139279 | 0.136194 | 0.142372 | 2 | `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| cargo | `add + commit (pre-commit hook)` | 0.138917 | 0.138298 | 0.145255 | 3 | `pre-commit`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| cargo | `stash + stash pop` | 0.033930 | 0.033235 | 0.034488 | 3 | `git update-index --ignore-skip-worktree-entries -z --add`, `git reset --hard -q --no-recurse-submodules`, `git status` |  |
| cargo | `fetch (변경 없음)` | 0.135259 | 0.134632 | 0.137305 | 4 | `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/cargo/upstream.git'`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| cargo | `fetch (커밋 1개)` | 0.142895 | 0.140141 | 0.144036 | 6 | `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/cargo/upstream.git'`, `git pack-objects --revs --stdout --thin`, `git unpack-objects -q --pack_header=2,3`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet`, `git commit-graph write --split --reachable` |  |
| cargo | `pull (커밋 1개, fast-forward)` | 0.150483 | 0.147602 | 0.152589 | 9 | `git fetch --update-head-ok`, `git-upload-pack '/home/kyw/github/git-daemon/.scratch/r5/work/r5-wio9_d7x/cargo/upstream.git'`, `git pack-objects --revs --stdout --thin`, `git unpack-objects -q --pack_header=2,3`, `git rev-list --objects --stdin --not`, `git maintenance run --auto --no-quiet` ×2, `git commit-graph write --split --reachable`, `git merge --ff-only FETCH_HEAD` |  |

## 프로세스가 2개 이상 뜨는 명령

직접 실행한 Git 프로세스와 Trace2 자식 수를 더해 2개 이상인 행이다. 괄호 안은 자식 수다.

- `switch --detach 왕복` · rust (0), git (0), cargo (0)
- `add + commit (hook 없음)` · rust (2), git (2), cargo (2)
- `add + commit (pre-commit hook)` · rust (3), git (3), cargo (3)
- `stash + stash pop` · rust (3), git (3), cargo (3)
- `fetch (변경 없음)` · rust (4), git (4), cargo (4)
- `fetch (커밋 1개)` · rust (6), git (6), cargo (6)
- `pull (커밋 1개, fast-forward)` · rust (9), git (9), cargo (9)
- `submodule status` · rust (41), git (1)
- `submodule update --init (이미 받은 상태)` · rust (1), git (1)
