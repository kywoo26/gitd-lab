# R12. Windows에서 status 비용 분해

[Windows 실행](https://github.com/kywoo26/gitd-lab/actions/runs/48477290481)의 한 러너에서 cargo(3,102 항목)와 git(4,877 항목)을 `bench/prepare-repo.py`로 정착시켰다. 4개 논리 코어에서 기본 보호 상태와 경로 제외 없이 Defender 실시간 보호를 되켠 상태에서 같은 실험을 했다. Git은 래퍼 안의 실제 exe, gitd는 IPC를 뺀 `repeat` 경로다. Node 재생과 같이 `GIT_OPTIONAL_LOCKS=0`이다. 모든 status 변형에서 Git과 stdout·종료 코드가 같고 stderr가 비어 있음을 확인했다.

## 단계별 시간 (ms)

Git의 끝까지 걸린 시간과 gitd 합계는 트레이스 없이 쟀다(각각 21회 중앙값, 7회 평균 7묶음의 중앙값). 단계는 별도 5회 진단의 중앙값이다. 각 칸은 gitd / Git이다. Git 열기·설정은 Trace2의 첫 index 읽기 전까지이고 추적 파일은 preload·refresh·worktrees 구간이다. gitd 출력은 본문 서식이다. gitd에서 tracked 검사와 untracked 탐색은 겹친다. 각 단계의 중앙값은 서로 더할 수 없다.

| 단계 | 기본 cargo | 기본 git | Defender cargo | Defender git |
| --- | ---: | ---: | ---: | ---: |
| 열기·설정 | 1.50 / 28.51 | 1.48 / 28.59 | 1.64 / 28.86 | 1.63 / 29.37 |
| index 읽기 | 1.14 / 0.99 | 0.91 / 0.74 | 1.13 / 1.02 | 0.95 / 0.77 |
| 추적 파일 | 43.90 / 23.07 | 13.40 / 10.10 | 51.00 / 25.51 | 14.30 / 10.56 |
| 미추적 탐색 | 75.50 / 4.90 | 17.70 / 3.10 | 77.70 / 5.13 | 20.10 / 3.43 |
| HEAD 확인·index 비교 | 6.61 / 1.05 | 3.72 / 1.35 | 6.75 / 1.15 | 3.90 / 1.41 |
| 출력 | <0.01 / 0.13 | <0.01 / 0.13 | <0.01 / 0.16 | <0.01 / 0.17 |
| 전체 | 87.7 / 58.7 | 28.0 / 43.2 | 96.3 / 62.7 | 30.0 / 45.8 |

## 실험

표의 기본은 gix 스레드 한도 미지정(이 러너에서는 4개)이다. Git 열은 같은 fscache 설정에서 잰 전체 ms다.

gix 0.91.0은 Windows에서 이미 `core.fscache`를 기본으로 켠다. worker마다 부모 디렉터리를 한 번 열거하고 `DirEntry::metadata()`의 크기·mtime·생성 시각·파일 종류를 index 판정에 쓴다. miss는 live stat으로 확인한다. Git for Windows도 생성 시각을 ctime에 쓰고 inode를 0으로 두지만, `NtQueryDirectoryFile` 배치와 preload 캐시 병합을 쓴다. gix의 기존 두 경로를 바꾸어 비교해 독립적인 clean 판정 구현을 중복하지 않았다. [R2b](R2b-git-for-windows.md) [R10](R10-gitoxide-deep-dive.md)

| 보호 / 저장소 | fscache | 기본 | 1 | 2 | 4 | Git |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 기본 / cargo | true | 89.9 | 104.2 | 83.5 | 89.2 | 57.8 |
| 기본 / cargo | false | 89.6 | 108.7 | 84.6 | 90.5 | 104.2 |
| 기본 / git | true | 27.6 | 27.6 | 25.5 | 27.9 | 43.0 |
| 기본 / git | false | 57.6 | 100.7 | 69.1 | 57.2 | 57.0 |
| Defender / cargo | true | 95.9 | 109.1 | 87.0 | 93.2 | 62.2 |
| Defender / cargo | false | 95.5 | 110.2 | 87.5 | 94.6 | 110.2 |
| Defender / git | true | 29.9 | 29.0 | 26.5 | 29.7 | 44.8 |
| Defender / git | false | 58.6 | 101.8 | 70.8 | 58.3 | 59.7 |

두 경로 모두 크기가 바뀐 파일과 index와 mtime·크기가 같은 수정 파일을 내보냈고, touch만 한 파일은 출력하지 않았다. 이 시험의 디렉터리 열거는 호출이 끝나면 폐기한다. 경합 중 메타데이터와 경로 교체는 후속 구현에서도 별도 대조가 필요하다. [R6b](R6b-vcs-daemons.md)

디렉터리 열거를 켰을 때 gitd의 추적 live stat은 cargo **3,102→0회**, git **4,877→0회**였다. git 저장소는 기본 보호에서 **57.6→27.6 ms**, Defender에서 **58.6→29.9 ms**로 줄었다. cargo는 기본 89.6→89.9 ms로 거의 같았다. 기본 열거 경로에서 스레드를 4개에서 2개로 제한하면 cargo가 기본 89.9→83.5 ms, Defender 95.9→87.0 ms로 줄었지만 Git보다 느렸다.

## diff와 후속 작업

`diff --name-status`는 기본 조건에서 fallback 판정까지 cargo **45.0 ms**, git **15.7 ms**를 썼다. 그중 추적 검사가 각각 **40.3 ms**, **12.2 ms**였다. Git을 바로 실행하면 각각 51.8 ms, 37.8 ms였다. Defender에서는 판정에 47.8/16.6 ms가 들었다. gix가 내용이 같은 링크 123/3개를 재검사했고, 기록한 첫 링크는 index 길이 20/34에 관측 길이가 0이었다. Git for Windows는 실제 심볼릭 링크에 `readlink` 길이를 사용한다. gitd는 stat 갱신이 필요하다고 보고 줄 끝 검사 전에 fallback했다. 별도 LF 경고 fixture는 `core.safecrlf=warn`에서 fallback했고 `false`에서 Git과 바이트가 일치했다(기본 cargo에서 3.26→2.91 ms). 링크 길이 정규화를 대조하고 그 전까지는 diff 전체 스캔 전에 좁게 fallback하는 비용을 재는 것이 다음 후보이다.

cargo는 git보다 index 항목이 적지만 미추적 탐색이 1,649회 디렉터리를 읽었다(git은 225회). 두 작업이 겹친 뒤에도 cargo status가 Git보다 29.0 ms 느렸다. Git의 fscache를 끄면 cargo 미추적 구간이 기본 5.0→56.1 ms로 늘었다. 저장소 열기와 index 읽기는 gitd에서 합계 약 3 ms여서, 우선 **같은 요청 안에서 추적 검사와 미추적 탐색의 열거 결과를 공유**한다. [후속 #83](https://github.com/kywoo26/gitd-lab/issues/83)
