# R4. Windows 보안 개입 방식, 데몬 아닌 우회책, 지연 모사 기법

- 작성일: 2026-12-10 (모든 URL은 이 날짜에 열어 본 것. 열지 못한 것은 표시함)
- 표기 규칙
  - **[1차]** 벤더·프로젝트 공식 문서/소스, **[2차]** 블로그·논문·메일링 리스트, **[일화]** 포럼·이슈 댓글 수준.
  - **추론**: 근거 문서가 직접 말하지 않고 내가 이어 붙인 것. **미확인**: 확인하지 못함.
  - 기억에만 의존한 버전·수치는 쓰지 않았다. 버전·날짜는 모두 이번에 API나 문서에서 읽은 값이다.
- 한 가지 전제: 사내 PC의 보안 제품은 이름을 모른다. 따라서 이 문서의 "제품별 동작"은 Microsoft Defender 문서가 대부분이고, 타 제품에 대한 일반화는 전부 추론이다.

---

## 0. 요약 (핵심 결론)

1. **공개된 "보안 제품 ON/OFF A/B로 작은 exe 한 번 실행 비용을 잰" 통제 측정은 찾지 못했다(미확인).** 있는 것은 (a) 빈 exe 기본 프로세스 생성 ≈5 ms(2018, 저자 PC)와 (b) Git for Windows PR에 실린 `git --version` ≈13–15 ms, `cmd\git.exe --version` ≈27–30 ms(Windows 11 데스크톱) 대 같은 명령이 "바쁜 CloudPC"에서 ≈150 ms(노이즈 큼, 보안 제품 유무 미기재)라는 점, (c) 보안 제품이 개입한 일화 수치(Defender가 goma 컴파일러 실행마다 250 ms 지연, Avast가 361 MB exe에 약 3.5 s)뿐이다. 즉 "pwsh 1초 / 작은 exe는 수십~수백 ms" 가설은 공개 자료로는 지지도 반박도 안 된다. **사내 PC에서 빈 exe 루프를 직접 재는 것이 1순위 선행 작업이다.**
2. **비용 부착 지점은 세 곳으로 모델링하는 것이 타당하다**: 프로세스당 고정비(생성 콜백 + 이미지 로드 수 + 제품이 주입하는 사용자 모드 DLL), 파일 open당 비용(minifilter 사전 생성 콜백. 공개 논문 초록은 AV 오버헤드의 대부분이 OPEN에 있다고 보고), pwsh 고유 비용(.NET 준비, JIT, AMSI, 서명 모듈 검증). git.exe는 이 중 앞의 둘만 낸다.
3. **Git for Windows에서 `git` 호출 1회 = 최소 프로세스 2개**(`cmd\git.exe` 래퍼 → `mingw64\bin\git.exe`). 래퍼를 건너뛰고 절대경로로 `mingw64\bin\git.exe`를 직접 부르는 것이 공식 지원된다. 훅·`git submodule` 등은 추가로 `sh.exe`(MSYS2, fork 에뮬레이션)를 띄운다.
4. **Dev Drive 성능 모드는 Defender 전용이며 서드파티 제품에는 적용되지 않는다(1차 문서에 명시).** 서드파티 AV 필터도 Dev Drive에 기본으로 붙는다. 필터를 떼는 `fsutil devdrv enable /disallowAv`는 있지만 전 Dev Drive에 적용되고 기업 정책이 우선한다. WSL2 안의 Linux 프로세스와 ext4 파일은 Windows 쪽 필터가 직접 보지 못한다(문서가 "격리된 가상화"라고 서술, EDR이 보려면 별도 플러그인 필요). 단 `/mnt/c`와 `*.exe` 상호 호출은 다시 Windows 경로를 탄다(추론).
5. **지연 모사 권고(상세 §5)**: Linux에서는 `fanotify`의 `FAN_OPEN_EXEC_PERM`/`FAN_OPEN_PERM`(커널 레벨, 정적 링크·직접 syscall 무관)이 minifilter 동기 검사의 구조적 아날로그로 가장 타당하다. `LD_PRELOAD`는 정적/Go 바이너리를 놓치고 ptrace는 느리며 seccomp-notify는 호출자 인자 읽기에 TOCTOU가 있다. Windows 러너는 이미지 빌드 스크립트가 Defender를 끄고 `C:\`, `D:\`를 제외 처리하므로 **기본 상태는 "보안 개입 없음"에 가깝다**. 다시 켤 수 있는지는 미확인이라 프로브 스텝부터 돌려야 한다.

---

## 1. 개입 메커니즘

### 1.1 경로별 정리

| 경로 | 개입 시점 | 비용이 붙는 곳 | 근거 |
|---|---|---|---|
| 프로세스 생성 커널 콜백 `PsSetCreateProcessNotifyRoutineEx` | 프로세스 생성 시 PASSIVE_LEVEL에서 호출. **생성하는 쪽(부모) 스레드의 컨텍스트에서 실행** | 부모의 `CreateProcess` 경로에 직렬로 얹힘(문서 문구상 동기 호출). 콜백이 생성을 거부할 수 있는지는 이번에 확인 못함(미확인) | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-pssetcreateprocessnotifyroutineex |
| 이미지 로드 콜백 `PsSetLoadImageNotifyRoutine` | EXE·DLL이 로드(매핑)될 때마다 통지. 동시 등록 드라이버 수 상한이 있고 Windows 8.1 업데이트 이후 64개 | **이미지 수에 비례하는 비용**(모든 DLL 로드에서 콜백). 콜백 내부가 동기인지는 문서에 직접 없음 | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-pssetloadimagenotifyroutine |
| 파일시스템 minifilter | 파일 연산마다 filter manager가 등록된 minifilter의 **사전 콜백을 altitude 높은 쪽부터 순서대로, 사후 콜백은 역순으로 호출**. AV는 altitude 320000–329999(`FSFilter Anti-Virus`) | open(IRP_MJ_CREATE)·close(cleanup)에서 I/O 경로에 직렬로 얹힘. 모든 exe/DLL 열기도 포함 | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/filter-manager-concepts , https://learn.microsoft.com/en-us/windows/dev-drive/ (altitude 범위) |
| Defender 실시간 보호 | 파일 open 시 스캔 시작. 성능 모드(Dev Drive)에서는 **open 완료 이후로 스캔을 미룸**("Open now, scan later") | 비성능 모드는 "Open now, scan now" = open 지연 | [1차] https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-endpoint-antivirus-performance-mode |
| AMSI | AMSI를 호출하는 **호스트 쪽에서** 스캔 요청: PowerShell(스크립트·대화형·동적 코드 평가), WSH, JS/VBScript, Office VBA, UAC | pwsh/powershell 고유 비용. 네이티브 `git.exe`는 AMSI 호스트가 아님 | [1차] https://learn.microsoft.com/en-us/windows/win32/amsi/antimalware-scan-interface-portal |
| EDR 사용자 모드 후킹(ntdll 패치) | 새 프로세스에 제품 DLL을 주입하고 ntdll 함수 앞부분을 jmp로 덮어씀. 주입은 커널 APC 방식이 흔하다고 서술 | **프로세스마다 DLL 하나 이상 추가 로드**(추론: 프로세스당 고정비). 제품별로 다르며 우리 제품은 미확인 | [2차] https://malwaretech.com/2023/12/an-introduction-to-bypassing-user-mode-edr-hooks.html (검색 요약으로만 확인, 본문 미열람) |
| Code Integrity / WDAC / HVCI | 이미지 검증이 `CreateProcess` 중 발생할 수 있다는 가설 | Device Guard를 켠 장비에서 반복 `CreateProcess`가 Win10 5–7분 → Win11 20–35분으로 늘었다는 질의 글. 원인은 **미확정**, Defender 폴더 제외는 효과 없었다고 보고 | [일화] https://learn.microsoft.com/en-us/answers/questions/5862177/windows-11-device-guard-slows-down-createprocess-p |
| 서명 모듈 검증의 CRL 조회 | pwsh 대화형 시작 시 서명된 PSReadLine 검증 중 인터넷 연결이 없으면 **기본 15초 타임아웃**까지 대기 가능 | 격리망·프록시 환경에서 pwsh 시작 지연. `pwsh -noninteractive`로 빨라지면 이 원인 | [1차] https://learn.microsoft.com/en-us/powershell/scripting/dev-cross-plat/performance/startup-performance |

**파일 open이 핵심이라는 공개 증거.** 미니필터를 AV 위에 쌓아 AV별 연산 지연을 잰 논문(Al-Saleh & Hamdan, JUCS 2019)의 초록은 "테스트한 AV의 오버헤드 대부분이 OPEN 연산에 부과되고, READ는 오히려 빨라지며, WRITE와 CLEANUP은 거의 차이가 없다"고 쓴다. 본문 수치는 PDF를 텍스트로 풀지 못해 읽지 못했다(초록만 확인). https://www.jucs.org/jucs_25_9/precise_performance_characterization_of/jucs_25_09_1089_1108_alsaleh.pdf

**minifilter 지연 계측법(제품 무관).** xperf로 `FLT_IO` 계열 이벤트를 켜고 `xperf -i x.etl -a minifilterdelay -min 100000`으로 임계 이상 지연(마이크로초 단위 호출·반환·소요, 프로세스명·모듈명·CREATE 여부·파일명)을 뽑는다. 해당 글의 예시는 WDK 샘플성 `scanner.sys`가 CREATE마다 약 5초 걸린 인위적 사례라서 실제 AV 수치로 읽으면 안 된다. https://learn.microsoft.com/en-us/archive/blogs/ntdebugging/hotfix-to-enable-mini-filter-performance-diagnostics-with-xperf-for-windows-server-2008r2

### 1.2 pwsh.exe가 유독 느린 이유

- **구조.** Microsoft는 시작을 세 단계로 설명한다: 프로세스 생성(호스트 창, 프로세스, **.NET 준비**), SessionState 초기화(설정 파일, 그룹 정책·WDAC 확인, 기본 모듈 `Microsoft.PowerShell.Core`와 `PSReadLine` 로드), 프로파일 실행. 설치·업그레이드 직후 첫 실행은 .NET 최적화 작업 때문에 더 느리다. 같은 문서에 `-NoProfile`로 프로파일 변수를 제거하는 법과, 비대화형(`-noninteractive`)에서는 PSReadLine 로드가 빠져 CRL 지연이 사라진다는 설명이 있다. [1차] https://learn.microsoft.com/en-us/powershell/scripting/dev-cross-plat/performance/startup-performance
- **JIT.** PowerShell Core 6.x 시절 PR #8341이 시작 시 JIT 시간을 쟀다: Windows PowerShell 24.7 ms(83회 컴파일) 대 pwsh 191.6 ms(488회) → 개선 후 98.9 ms(422회). 시작 시간은 `pwsh.exe -noprofile -c echo 1` 기준 pwsh 6.1.0 평균 540.5 ms, Windows PowerShell 332.9 ms. 조건: i7-6700, Windows 10 1809, .NET Core 2.1.6, BenchmarkDotNet. **오래된 수치**라서 지금 구조를 그대로 말하지는 않는다. [2차/PR] https://github.com/PowerShell/PowerShell/pull/8341
- **최근 수치(PowerShell 7.6, 한 프로젝트가 자기 쉘을 홍보하며 잰 것).** Ryzen 3 7330U, Windows 11 26100, Defender ON, 60회 중 최소값: `pwsh -c exit` 570 ms, `powershell -c exit`(5.1) 271 ms, Git Bash `bash -c exit` 236 ms, `cmd /c exit` 12.9 ms, `hostname.exe` 20 ms. 같은 문서는 "Windows에서 프로세스 하나 비용은 누가 띄우든 약 10 ms"라고 주장한다. 출처 신뢰도 낮음([일화/2차]). https://raw.githubusercontent.com/S42yt/FreSH/master/docs/benchmarks.md
- **2021 Microsoft 블로그.** `pwsh -noprofile -command 1`을 100회 평균해 1176 ms를 기준선으로 썼다(PowerShell 버전·하드웨어는 본문에서 확인하지 못함). https://devblogs.microsoft.com/powershell/optimizing-your-profile/
- **AV와의 상호작용(일화).** pwsh 느린 시작이 실시간 보호를 끄면 1초 미만으로 줄었다는 Kaspersky 포럼 글, `C:\Windows\assembly\NativeImages...` 제외로 해결됐다는 Microsoft Q&A 글이 있다(둘 다 Windows PowerShell 5.1 환경 가능성이 높음, 확인 안 함). 위 검색 결과의 링크: https://forum.kaspersky.com/topic/slow-22-seconds-to-open-powershell-24941 , https://learn.microsoft.com/en-us/answers/questions/900598/powershell-command-runs-really-slow-on-first-run-t . JetBrains가 2026-09에 "Defender가 .NET 프로세스를 예상보다 오래 스캔했다"는 글을 냈다는 검색 요약이 있으나 본문이 403이라 읽지 못했다(미확인). https://blog.jetbrains.com/dotnet/2026/09/09/why-rider-and-resharper-were-slow-to-start-and-how-microsoft-helped-fix-the-problem/
- **어셈블리·모듈 로드 개수: 미확인.** 공개 문서에서 `pwsh` 시작 시 로드되는 어셈블리/이미지 총수를 명시한 곳을 찾지 못했다. PR #8341은 "15개 이미지 제거, 19개 변경"처럼 차분만 기록한다. 직접 재려면 `pwsh -NoProfile -Command "(Get-Process -Id $PID).Modules.Count"`와 `[AppDomain]::CurrentDomain.GetAssemblies().Count`, 또는 Procmon의 Load Image 필터를 쓰면 되지만 이번에 실행해 검증하지는 않았다.
- **비교 대상인 작은 native exe의 이미지 수.** Git for Windows 개발 PR이 직접 수치를 준다. `git.exe`는 `git --version`에서 이미지 23개를 매핑하던 것을 user32 지연 로드로 17개로 줄였고(2.2 ms 절감), `cmd\git.exe`·`bin\bash.exe` 래퍼는 15개 중 6개면 충분하다고 쓰고 user32/shell32/shlwapi 제거로 약 3.7 ms를 줄였다. https://github.com/git-for-windows/git/pull/6512 , https://github.com/git-for-windows/MINGW-packages/pull/230 (둘 다 gh API로 본문 읽음). 이 PR들이 이미지 수 감소를 이유로 든 것은 시작 비용이지 AV가 아니다. **이미지 수가 AV 비용에 비례한다는 해석은 추론.**

### 1.3 작은 native exe는 얼마나 덜 내는가 (공개 측정)

| 측정 | 값 | 조건 | 출처 |
|---|---|---|---|
| 빈 exe 반복 생성 | 약 200개/초 (≈5 ms/개) | 저자 PC, 2018, AV 언급 없음 | [2차] https://randomascii.wordpress.com/2018/10/15/making-windows-slower-part-2-process-creation/ |
| `git --version` | 13.2–15.5 ms | Windows 11 데스크톱, 100회 교차 실행 | https://github.com/git-for-windows/git/pull/6512 |
| `cmd\git.exe --version` | 26.8–30.5 ms | 같은 PC. 래퍼+실제 git 2프로세스 | https://github.com/git-for-windows/MINGW-packages/pull/230 |
| `bin\bash.exe -c true` | 29.4–33.7 ms | 같은 PC | 같은 PR |
| 위 래퍼 명령 | `--version` 약 149–161 ms, `rev-parse --git-dir` 약 113–122 ms, `bash -c true` 약 99–109 ms | "바쁜 CloudPC", 100회 교차 중앙값. **PR 저자가 "노이즈 큼, 결론적이지 않다"고 명시. 보안 제품 유무는 기재 없음** | 같은 PR |
| `git status --short` | 46–48 ms | Windows 11 데스크톱 | https://github.com/git-for-windows/git/pull/6512 |
| Defender가 컴파일러 실행당 지연 | 250 ms | Chrome 빌드용 goma 실행. 기록은 목록 한 줄이며 측정법 없음 | [일화] https://randomascii.wordpress.com/2018/02/11/zombie-processes-are-eating-your-memory/ |
| 대형 exe 실행 시 멈춤 | 약 3.5 s | Avast가 361 MB 바이너리 서명 검사, 이슈 보고자 추정. 같은 글에서 실시간 보호를 꺼도 약 2.2 s가 남았다는 서술이 있어 원인 단정 불가 | [일화] https://github.com/anthropics/claude-code/issues/111408 |
| Electron 유틸리티 프로세스 시작 | 1.5–3 s | Defender 실시간 보호, 폴더 제외나 보호 해제 시 소멸 보고 | [일화] https://github.com/electron/electron/issues/29868 |

해석.
- **ON/OFF 짝 측정은 없다.** 위 표에서 "작은 exe가 보안 제품 아래서 얼마냐"에 가장 가까운 것은 CloudPC 수치(`cmd\git.exe --version` ≈150 ms)인데 환경 정보가 부족하다. 사내 PC가 이 수준이라면 git 호출 1회에 `cmd\git.exe` 래퍼 + 실제 git = 100–150 ms대일 수 있다는 정도의 감만 얻는다.
- 크기와 신규성이 비용을 키운다는 일화(361 MB exe)가 있으므로, 시제품 exe가 작고 정적 링크일수록 유리하다는 가설은 세울 수 있다. 검증은 안 됐다.
- nextest 문서는 "실시간 AV를 꺼도 Windows에서 프로세스 생성이 Unix보다 크게 느리다"고 쓰며 프로세스당 하나씩 띄우는 설계에 불리하다고 경고한다(수치 없음). https://nexte.st/docs/installation/windows/

### 1.4 백신·EDR이 git/빌드에 주는 부하의 공개 벤치

통제된 벤치는 드물다. 조건을 붙여 정리한다.

- **Microsoft, Dev Drive vs NTFS**: "복제·빌드·복사·패키지 복원 평균 약 25% 개선". 하드웨어·프로젝트·방법론 기재 없음. Defender "Async"에 대한 수치는 없고 권고만 있음. https://devblogs.microsoft.com/visualstudio/devdrive/
- **Windows-Dev-Performance 이슈 #87**: git 2.31.1, Windows 10.0.18363, NTFS SSD, 약 23 GB Chromium 미러. 로컬 미러 clone Windows 약 12.4분 대 Linux ext4 약 24초, 태그 전환 약 15.75분 대 약 22초, 작업 트리 삭제 약 7.4분 대 약 5.6초. 같은 스레드에서 Dev Drive 사용 후 태그 체크아웃이 약 15분 → 약 2.98분(2024-12). Microsoft 직원 Steve Dower는 시스템 드라이브에는 모든 파일 연산을 가로채는 필터 드라이버가 더 많아 오버헤드가 크다고 답했다. Defender 제외 여부 질문에는 직접 답이 안 보였다. https://github.com/microsoft/Windows-Dev-Performance/issues/87
- **Git 도구 쪽 일화**: 터미널 시작 5–15초 대 1초(실시간 보호 ON/OFF), `git status` 7초 등. 비교군·재현 정보 없음. 검색 결과 중 https://www.eschrade.com/page/really-slow-git-on-windows-aka-windows-antimalware-service-executable-is-making-it-slow/ 등. [일화]
- **Cargo 이슈 #5028**: Defender 제외 후에도 "여전히 스캔이 일어남"이라는 후속 코멘트가 있다. 제외는 부분 효과라는 일화 증거. https://github.com/rust-lang/cargo/issues/5028
- **반례**: 한 Rust 사용자는 Defender를 꺼도 차이가 없었다고 보고. https://users.rust-lang.org/t/extremely-slow-windows-compile-times/60688

결론: 공개 자료는 "크게 느려질 수 있다"를 지지하지만 "작은 exe 하나당 몇 ms"를 줄 자료는 없다. 사내에서 재야 한다.

---

## 2. Git for Windows 쪽 사실

기준 시점: Git for Windows 최신 릴리스 `v2.56.1.windows.2`(2026-11-30), 프리릴리스 `v2.98.0-rc1.windows.1`(2026-12-09) — `gh api repos/git-for-windows/git/releases`로 읽음. 업스트림 Git master는 2026-12-07 커밋 `dbf0ae4b`에서 읽음.

### 2.1 `cmd\git.exe` 래퍼와 `mingw64\bin\git.exe`

- 래퍼는 "환경 변수 몇 개를 설정하고 실제 프로그램을 **spawn**하는 것이 유일한 목적"이다. 설정하는 것: `PATH`(Git 쪽 bin을 앞에 둠), `HOME`, `MSYSTEM`(MINGW 계열), `PLINK_PROTOCOL`. 래퍼 시작 비용이 "git을 수만 번 부르는 스크립트에서" 눈에 띄므로 `<Git>\mingw64\bin\git.exe`를 절대경로로 직접 호출하라고 안내하고, PR 2506부터 지원한다고 쓴다. https://gitforwindows.org/git-wrapper
- 이슈 #2283(dscho)은 `cmd\git.exe`와 `bin\git.exe`가 같은 래퍼의 복사본이며, 래퍼가 실제 `git.exe`를 찾아 환경을 설정하고 자식으로 띄운 뒤 **기다린다**고 설명한다. 초기에는 "`cmd\git.exe`만 공식 지원"이었다가 2020년 2월 해당 이슈가 닫히며 직접 호출이 가능해졌다. 실제 바이너리는 `mingw64\bin\git.exe`와 `mingw64\libexec\git-core\git.exe` 두 곳에 해시 동일(하드링크)로 있다는 서술이 검색 요약에 있다. https://github.com/git-for-windows/git/issues/2283
- **프로세스 수**: 래퍼 경유 1회 호출 = 래퍼 프로세스 1 + 실제 git 1 = **최소 2개**(두 문서의 서술로부터 도출한 값. 직접 세지는 않았다). 래퍼→실제 git 사이에서 래퍼가 추가로 다른 프로세스를 띄우지는 않는 것으로 읽히지만 소스 전체를 읽지는 않았다.
- 래퍼 최적화는 계속 진행 중이다: 사용자 모드 DLL(user32 등)을 쓰지 않도록 고친 PR이 2026-12-01 머지됐고, 릴리스 노트에는 "launchers ... now start faster"가 미릴리스 섹션에 있다. git.exe 쪽 user32 지연 로드도 2026-11-13 머지. https://github.com/git-for-windows/MINGW-packages/pull/230 , https://raw.githubusercontent.com/git-for-windows/build-extra/main/ReleaseNotes.md
- 실측 시사: 래퍼 경유 `git --version` 26.8 ms 대 직접 `git --version` 13.2 ms(둘 다 같은 데스크톱, 서로 다른 PR 수치를 나란히 둔 것이라 정확한 비교는 아님). 어림으로 래퍼가 시작 비용을 약 2배로 만든다.

### 2.2 MSYS2 `sh.exe`의 fork 에뮬레이션

- Git for Windows 문서는 MSYS의 `fork()`가 에뮬레이션이며 "훨씬 느리고 다소 불완전", 부모 메모리를 복사하고 파일 디스크립터를 다시 열며 DLL 선로딩 때문에 실패할 수도 있다고 쓴다. MINGW(네이티브) 빌드에는 `fork()`가 없다. 수치는 없다. https://gitforwindows.org/windows-vs-linux-fork-and-exec-semantics
- Cygwin 메일링 리스트: fork·exec에 Windows 네이티브 대응이 없고, 부모·자식이 시작 중 서로 기다리는 복잡한 절차라는 설명, 2020년 한 사용자가 "1000개 프로세스 fork+exec+종료 약 16.7초(Defender 켬)"를 보고(다른 설정에서는 약 61.7초). 모두 [일화]이고 현재 Cygwin 버전과 다를 수 있다. 검색 결과로만 확인했고 개별 글 본문은 열지 않았다(어느 글에 어떤 수치가 있는지 대응은 미확인). 예: https://inbox.sourceware.org/cygwin-apps/f953d417-b148-5df3-4f57-ba96e258eb83@gmail.com/t/ ("Optimising cygwin fork performance").
- 공개 수치로는 위 FreSH 문서의 `bash -c exit`(Git Bash) 236 ms와 PR #230의 `bin\bash.exe -c true` 약 29–34 ms(데스크톱)가 있으나 서로 환경이 달라 일치하지 않는다. 비교하지 말고 사내 실측으로 대체한다.
- **정리**: 네이티브 `git.exe` 경로는 fork 에뮬레이션을 안 탄다. `sh.exe`를 띄우는 순간(훅, 셸 스크립트 git 명령, `core.fsmonitor` 훅 모드 등) MSYS2 런타임 비용이 붙는다. 이 문장의 "훅이 `sh`로 실행된다"는 직접 근거 문서는 이번에 못 읽었다(Git 일반 동작으로 알려져 있으나 미확인).

### 2.3 현재 버전에서 아직 셸·perl·python 스크립트인 git 명령

업스트림 `Makefile`(master `dbf0ae4b`, 2026-12-07)의 목록이다. https://raw.githubusercontent.com/git/git/master/Makefile

- 셸(`SCRIPT_SH`): `git-difftool--helper`, `git-filter-branch`, `git-merge-octopus`, `git-merge-one-file`, `git-merge-resolve`, `git-mergetool`, `git-quiltimport`, `git-request-pull`, **`git-submodule`**, `git-web--browse`. 라이브러리: `git-mergetool--lib`, `git-sh-i18n`, `git-sh-setup`. 그리고 `git-instaweb`(별도 규칙).
- perl(`SCRIPT_PERL`): `git-archimport`, `git-cvsexportcommit`, `git-cvsimport`, `git-cvsserver`, `git-send-email`, `git-svn`.
- python: `git-p4`. Git for Windows는 Python 없이 배포되어 `git p4`를 지원하지 않는다(릴리스 노트).
- **빠진 것(= 이미 C 내장)**: `git-add--interactive`, `git-bisect`, `git-rebase--*`는 위 목록에 없다. 이 사실은 "목록에 없음"으로만 확인했고 각 명령이 내장인지 소스 파일을 열어 확인하지는 않았다.
- 우리에게 중요한 것: `git submodule`이 셸 스크립트라는 점은 VS Code의 서브모듈 감지(`git.detectSubmodules`)나 프롬프트의 서브모듈 상태 표시가 Windows에서 `sh.exe`를 부를 수 있다는 의미다(Makefile 사실에서 이은 **추론**, 실제 호출 경로 미검증).
- Windows 쪽 상태: `perl`·`bash`·`tcl/tk` 등이 번들로 함께 배포된다. https://raw.githubusercontent.com/git-for-windows/build-extra/main/ReleaseNotes.md . 한 Word 문서 diff 헬퍼는 Perl에서 Rust로 이식됐다는 항목도 있다(같은 문서).

### 2.4 `core.fscache`, 내장 fsmonitor, `core.untrackedCache`, `feature.manyFiles`, Scalar

- **`core.fscache`**: Git for Windows 전용. "디렉터리 전체의 lstat 데이터를 일괄로 읽어 캐시(파일별 lstat 대신)". https://raw.githubusercontent.com/git-for-windows/git/main/Documentation/config/core.adoc . 설치 프로그램은 "Enable file system caching" 체크박스가 **기본 체크**이고 설명이 "`core.fscache`를 `true`로 설정, 상당한 성능 향상"이다(코드에서 `ReplayChoice(...)<>'Disabled'`로 기본 켬). https://raw.githubusercontent.com/git-for-windows/build-extra/main/installer/install.iss . 포터블 버전도 기본 켠다고 릴리스 노트가 쓴다. MinGit 등 설치 프로그램을 안 거치는 배포는 미확인.
- **내장 fsmonitor(`core.fsmonitor=true`)**: 업스트림 `core.adoc`는 "현재 지원 플랫폼은 Windows와 macOS"라고 쓰고, 같은 시점의 `git-fsmonitor--daemon` 매뉴얼은 Linux inotify 구현을 서술해 **두 문서가 서로 어긋난다**(Linux 추가가 core.adoc에 반영되지 않은 듯하나 추론). https://raw.githubusercontent.com/git/git/master/Documentation/config/core.adoc , https://git-scm.com/docs/git-fsmonitor--daemon . 매뉴얼의 주요 주의: **네트워크 마운트 저장소는 기본 거부**(`fsmonitor.allowRemote`로 풀 수 있고 실험적), 서브모듈은 모름, 데몬은 **작업 트리당 장수 프로세스**. 훅 기반 구버전과 불리언 값 호환성 경고(Git 2.35.1 이하는 "true"를 훅 경로로 해석). Git for Windows에서는 더 이상 실험적이 아니며 설치 프로그램 옵션이 아니라 저장소별 설정이다("`scalar clone`은 자동으로 켠다"). https://raw.githubusercontent.com/git-for-windows/build-extra/main/ReleaseNotes.md
  - **시사점(데몬 후보와의 관계)**: Git 자체가 이미 "작업 트리마다 상주 데몬 + 클라이언트가 IPC로 질의"라는 구조를 `git status` 가속에 쓴다. 우리 시제품의 상주 데몬 설계와 직접 비교 대상이다.
- **`core.untrackedCache`**: 기본 `keep`, `true`면 추가. `feature.manyFiles`가 켜면 `true`가 기본. 설정 전에 mtime이 제대로 동작하는지 확인하라고 문서가 경고한다. https://raw.githubusercontent.com/git/git/master/Documentation/config/core.adoc
- **`feature.manyFiles`**: `index.skipHash=true`, `index.version=4`, `core.untrackedCache=true` 등(문서 일부만 읽음). 앞의 두 항목에는 구버전 Git 호환 경고가 붙는다. https://raw.githubusercontent.com/git/git/master/Documentation/config/feature.adoc
- **`core.preloadIndex`**: 기본 true, 병렬로 index를 파일시스템과 비교해 "IO 지연이 높은 파일시스템에서 중첩 IO"로 이득. https://raw.githubusercontent.com/git/git/master/Documentation/config/core.adoc
- **Scalar**: `scalar clone/register`가 `gc.auto=0`, `index.version=4`, `index.skipHash=true`, `status.aheadBehind=false`, `fetch.unpackLimit=1`, `core.autoCRLF=false`, 커밋 그래프 등을 설정하고 **스케줄러 기반 백그라운드 유지보수**를 켠다. 상주 Scalar 데몬은 없다고 서술. **Windows에서는 `core.untrackedCache=true`를 설정하지 않는다**("Windows 파일시스템에서 버그가 확인됨"). https://git-scm.com/docs/scalar . 이 페이지 요약에서는 fsmonitor 값을 못 읽었다(미확인). Git for Windows 릴리스 노트는 `scalar clone`이 fsmonitor를 자동으로 켠다고 쓴다.
  - **시사점**: 프로세스 수를 줄이는 관점에서 `gc.auto=0` / `maintenance.auto=false` 류는 `git gc --auto` 자식 프로세스 생성을 없앤다. trace2 문서 예시에서 `git fetch`가 `git gc --auto`를 자식으로 띄운다(child_start[3]). https://raw.githubusercontent.com/git/git/master/Documentation/technical/api-trace2.adoc

### 2.5 `GIT_TRACE2_PERF`로 자식 프로세스 세기

- 켜기: `GIT_TRACE2_PERF=<경로>`(또는 `trace2.perfTarget`). `GIT_TRACE2_PERF_BRIEF=1`이면 시각·파일·줄을 생략. 같은 문서의 PERF 예시는 `d0 | main | start | ... | git status` 형식으로 줄이 찍힌다. https://raw.githubusercontent.com/git/git/master/Documentation/technical/api-trace2.adoc
- **`child_start` 이벤트** = git이 자식을 띄우기 직전(`child_id`, `child_class`(editor/pager/transport/hook/`?`), `argv`, 훅이면 `hook_name`). `child_exit`는 waitpid 후, `t_rel`(관측된 실행 시간), `pid`. `exec` 이벤트는 `git foo` 외부 명령으로 exec할 때. git 자식은 trace2 컨텍스트를 상속해 계층(`fetch/gc`)을 기록한다. 같은 문서.
- 세는 법(내가 제안하는 명령. 이번에 실행해 검증하지는 않음): `GIT_TRACE2_PERF=/tmp/t.perf GIT_TRACE2_PERF_BRIEF=1 git status; grep -c '| child_start |' /tmp/t.perf` 로 git이 띄운 자식 수, `grep -c '| start |'`로 trace2를 출력한 **git 프로세스 수**(자식 git 포함).
- **한계(중요)**: trace2는 git 프로세스가 아는 것만 센다. **`cmd\git.exe` 래퍼 프로세스는 보이지 않는다**(래퍼는 trace2 이전 단계). `sh.exe` 자식은 부모 쪽 `child_start`로만 보이고 그 내부에서 일어나는 프로세스는 보이지 않는다. 호출자(VS Code, 프롬프트)가 부른 git 횟수는 호출자 쪽 로그나 ETW `Microsoft-Windows-Kernel-Process`, Procmon으로 따로 세야 한다.

---

## 3. 데몬이 아닌 우회책

### 3.1 Dev Drive(ReFS)와 성능 모드가 서드파티 보안 제품에도 통하는가

- **성능 모드는 Defender 기능**이다. 요건: Defender가 기본(primary) 백신, 실시간 보호 ON, 플랫폼 4.18.2303.8 이상, Windows 11. 신뢰(trusted)된 Dev Drive에서만, 스캔을 "open 이후로 지연"하는 비동기 방식이며 폴더 제외보다 보호가 강하다고 주장. https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-endpoint-antivirus-performance-mode
- **서드파티는 명시적으로 적용 안 됨**: "다른 백신과 함께 쓰면 성능 모드는 적용되지 않는다. 다만 Dev Drive에 붙는 보안 필터의 허용 목록을 조정해 균형을 맞출 수는 있다." 같은 문서에서 "백신 필터(Defender와 **서드파티 백신 필터 모두**)가 기본으로 Dev Drive에 붙는다". https://learn.microsoft.com/en-us/windows/dev-drive/
- **필터 정책**: filter manager는 기본적으로 Dev Drive의 모든 필터를 끄되 백신 필터(altitude 320000–329999)는 예외. `fsutil devdrv enable /disallowAv`는 **모든 Dev Drive에 적용**되며 백신 필터까지 떼어낸다. 기업 환경에서는 그룹 정책이 우선하고 보안 관리자가 Dev Drive 보안 정책을 설정해야 기능이 켜진다. 같은 문서.
- **그 외 제약(같은 문서)**: Windows 11 빌드 10.0.22621.2338 이상, 권장 RAM 16 GB, 최소 50 GB, 로컬 관리자 권한, 기존 볼륨 변환 불가(포맷 시점에만 지정), VHD 지원, 이동식 디스크 불가. VHD 기반은 파티션 기반보다 약간 느리다. 다른 머신으로 옮기면 신뢰 상태가 사라진다.
- 필터 목록에서 `MsSecFlt`(Defender for Endpoint EDR 센서)와 `WdFilter`가 개별 이름으로 나온다. 즉 **Dev Drive에서 EDR 필터를 선택적으로 허용·차단하는 모델**이다. 우리 제품의 필터 이름은 미확인.
- **한계**: 프로세스 생성 콜백·이미지 로드 콜백·사용자 모드 후킹은 **볼륨이 아니라 시스템 전체**에서 동작하므로 Dev Drive가 줄여 주는 것은 minifilter 경로의 파일 연산 비용 쪽이다(추론, 문서가 이 구분을 직접 서술하지는 않음). 도구·SDK는 C:에 두라는 권고가 있고 Dev Drive에 실행 파일을 두면 비동기 스캔의 보안 트레이드오프를 평가하라고 한다.

### 3.2 제외 경로 없이 할 수 있는 것

1. **Dev Drive + Defender 성능 모드**: 제외 경로가 아니라 비동기 스캔. 단 Defender가 primary일 때만(§3.1).
2. **프로세스·파일 연산 수 줄이기**(제품 무관): 래퍼 우회(`mingw64\bin\git.exe` 직접), 훅·`sh.exe` 회피, `git gc --auto` 같은 자식 제거, 호출 횟수 축소(§3.4), 시제품의 단일 장수 프로세스화. 이것이 본 프로젝트의 본질 후보이며 "제외 없이" 가능한 거의 유일한 범주다.
3. **실행 파일 작게·이미지 수 적게**: Git for Windows의 최근 PR(user32/shell32/shlwapi 제거, 2–4 ms)이 방향을 보여 준다. 효과가 AV 비용에 비례하는지는 추론.
4. **WSL2 내부에서 작업**(§3.3).
5. Defender "contextual exclusions"나 프로세스 제외는 **제외의 한 종류**이므로 이 항목에서 제외. 사내 정책상 못 쓸 가능성이 높다(미확인).
6. 진단: Defender라면 `New-MpPerformanceRecording -RecordTo x.etl` → `Get-MpPerformanceReport -Path x.etl -TopFiles ... -TopScansPerFile ...`로 어떤 파일·프로세스·확장자가 스캔 시간을 먹는지 본다. `SkipReason` 열에 `Optimization`/`User skipped`도 나온다. https://learn.microsoft.com/en-us/defender-endpoint/tune-performance-defender-antivirus . 서드파티 제품이면 이 도구가 안 통하므로 xperf `minifilterdelay`(§1.1)나 Procmon을 쓴다. 필터 목록은 `fltmc filters`(Dev Drive 문서가 언급)로 본다. 사내 제품 식별 수단으로 유용하나 이번에 실행해 보지는 않았다.

### 3.3 WSL2에서 git을 돌리면

- **Windows 보안 제품이 WSL2 내부를 보는가**: Microsoft 문서는 WSL2가 "가상화로 격리"되며, Defender for Endpoint가 내부를 보려면 **WSL 플러그인**(MSI, Plan 2 필요, WSL 2.0.7.0 이상, 호스트가 MDE에 온보딩되어야 함)을 설치해 격리된 서브시스템에 "플러그인으로 들어간다"고 쓴다. 플러그인이 주는 것은 **파일·프로세스·네트워크 이벤트 가시성**이며 "항맬웨어 등 다른 기능은 WSL 논리 장치에 제공되지 않는다"고 명시한다. 따라서 **플러그인이 없으면 호스트 쪽 필터는 VM 안의 프로세스 생성·ext4 파일 연산을 직접 보지 못하고, 플러그인이 있어도 이는 EDR 텔레메트리이지 온액세스 스캔이 아니다**(문서 서술로부터의 추론. "플러그인 없이는 안 보인다"를 직접 문장으로 말하지는 않는다). 온보딩에 최대 30분, 맞춤 커널은 미지원. https://learn.microsoft.com/en-us/defender-endpoint/mde-plugin-wsl
- **ext4.vhdx 자체**는 호스트의 파일이므로 호스트에서 그 파일을 여는 프로세스가 스캔 대상이 될 수 있으나 이번에 근거를 찾지 못했다(미확인). 서드파티 제품이 WSL을 다르게 처리하는지도 미확인.
- **`/mnt/c`**: Microsoft는 "OS 사이를 넘나드는 작업을 권하지 않는다. Linux 명령줄에서 작업하면 파일을 WSL 파일시스템에 두라"고 한다. https://learn.microsoft.com/en-us/windows/wsl/filesystems . `/mnt/c`는 DrvFs로 마운트된다(wsl-config 문서). https://learn.microsoft.com/en-us/windows/wsl/wsl-config . 정량 근거는 일화뿐이다: 한 WSL 이슈에서 open·write·read·stat 루프가 `/mnt/c`에서 1.498 s, Linux 쪽에서 0.053 s(머신·Windows 버전에 따라 변동). https://github.com/microsoft/WSL/issues/9430 (검색 요약 기준, 본문 미열람). 다른 글은 `/mnt/c` git status가 약 5 s라고 보고. 모두 [일화]. 이 경로가 호스트 쪽 파일 연산으로 이어지므로 Windows 필터가 보게 된다는 점은 **추론**(9P 서버가 호스트에서 파일 I/O를 수행한다는 서술이 일화 글에 있으나 서로 충돌: https://devblogs.microsoft.com/commandline/?p=4788 , https://forum.proxmox.com/threads/wsl2-broken-down.171914/ ).
- **상호 호출**: WSL에서 `*.exe`를 부르면 일반 Windows 프로세스로 실행되고 작업 관리자에도 보인다(문서). 즉 `git.exe` 호출은 완전한 Windows 비용을 낸다. 반대로 Windows에서 `wsl.exe <명령>`을 부르면 WSL 기본 사용자로 실행된다. 같은 문서. **`wsl.exe` 호출 1회의 시작 비용은 공개 측정을 못 찾았다(미확인)**. 일반 Windows 프로세스이므로 `wsl.exe` 자체는 보안 제품의 프로세스 생성 비용을 낸다고 보는 것이 합리적(추론).
- **VM 유지**: `vmIdleTimeout` 기본 60000 ms(Windows 11), `instanceIdleTimeout` 기본 15000 ms. 호출 사이에 VM이 내려가면 콜드 스타트 비용이 생긴다. 보안 제품과 무관하나 설계에 영향. https://learn.microsoft.com/en-us/windows/wsl/wsl-config
- **Dev Drive 문서의 WSL 항목**: Dev Drive 파일을 WSL에서 쓰는 것은 가능하나 WSL은 Windows 파일시스템 범위 밖이라 "성능 향상을 기대하지 말라"고 한다. `metadata` 마운트 옵션은 ReFS에서 지원되지 않는다. https://learn.microsoft.com/en-us/windows/dev-drive/
- **함의**: "WSL 안에 데몬+git"은 보안 제품 개입을 크게 피할 수 있는 후보이지만 (a) 사내 정책상 WSL 자체가 허용되는지, (b) 편집기·셸이 Windows 쪽 파일을 다뤄야 하는지, (c) WSL 플러그인이 설치되어 있는지에 따라 달라진다. 모두 미확인.

### 3.4 호출자 쪽에서 git 호출 수를 줄이는 방법

- **VS Code 내장 Git 확장 설정**(microsoft/vscode `extensions/git/package.nls.json`, main에서 읽음): `git.enabled`, `git.autorefresh`("자동 새로고침"), `git.autofetch`+`git.autofetchPeriod`, `git.autoRepositoryDetection`(true/false/subFolders/openEditors), `git.repositoryScanMaxDepth`, `git.openRepositoryInParentFolders`, `git.untrackedChanges`(mixed/separate/hidden), `git.statusLimit`, `git.detectSubmodules`(+Limit), `git.detectWorktrees`, `git.decorations.enabled`, `git.blameEditorDecoration.enabled`, `git.blameStatusBarItem.enabled`, `git.timeline.showUncommitted`, `git.path`(git 실행 파일 경로, 배열 가능). https://raw.githubusercontent.com/microsoft/vscode/main/extensions/git/package.nls.json . 어느 설정이 호출 수를 얼마나 줄이는지의 **정량 근거는 못 찾았다(미확인)**. `git.path`로 `mingw64\bin\git.exe`를 직접 지정하면 래퍼 프로세스를 피한다는 것은 §2.1에서 이은 추론이다. VS Code는 일부 백그라운드 호출에 `GIT_OPTIONAL_LOCKS=0`을 쓴다(`git.ts` 2942행). https://raw.githubusercontent.com/microsoft/vscode/main/extensions/git/src/git.ts
- **`GIT_OPTIONAL_LOCKS=0` / `--no-optional-locks`**: 선택적 락이 필요한 하위 작업을 안 하므로 `git status`가 index를 갱신하지 않는다. 백그라운드 프로세스가 락 경합을 일으키지 않게 하는 용도. 호출 수가 아니라 경합을 줄인다. https://raw.githubusercontent.com/git/git/master/Documentation/git.adoc
- **프롬프트 도구**: Starship은 `git_status`에 기본으로 `gitoxide`를 써서 `git` 실행 파일을 부르지 않는다(`use_git_executable=false`가 기본). `command_timeout`(기본 500 ms), `scan_timeout`(기본 30 ms)으로 시간 상한을 둔다. 단 WSL에서 Windows 경로의 `git_status`는 비활성화하거나 `windows_starship`을 쓰라고 안내한다. https://raw.githubusercontent.com/starship/starship/master/docs/config/README.md . **gitstatus(zsh/bash)는 상주 데몬 `gitstatusd`(libgit2 기반 C++)에 파이프로 요청**하는 구조이며 핫 런에서 대안보다 크게 빠르다고 자기 벤치를 싣는다. 상주 데몬 접근의 선행 사례다. https://raw.githubusercontent.com/romkatv/gitstatus/master/README.md
- **hook 구성**: 훅은 `child_class=hook`으로 trace2에 잡히며(§2.5) 각 훅 실행이 프로세스(그리고 Windows에서는 `sh.exe`일 가능성)를 만든다. 필요 없는 훅 제거, `core.hooksPath`로 일원화, 훅 안에서 git 재호출 최소화가 호출 수 감소로 이어진다는 점은 일반 원리이며 이번에 Windows 측정 근거는 확보하지 못했다(미확인).
- **git 설정**: `status.aheadBehind=false`(Scalar 권장 값 중 하나), `gc.auto=0`/`maintenance.auto`, `core.fsmonitor=true`(§2.4), `feature.manyFiles`(Windows는 Scalar가 untrackedCache를 끈 점 주의).

---

## 4. 지연 모사 기법

### 4.1 Linux에서 프로세스 시작과 파일 open에 지연을 주입하는 방법 비교

로컬 환경 확인(이 머신, WSL2 `6.18.58.1-microsoft-standard-WSL2`): 커널 설정에 `CONFIG_FANOTIFY=y`, `CONFIG_FANOTIFY_ACCESS_PERMISSIONS=y`, `CONFIG_SECCOMP_FILTER=y`, `CONFIG_FUSE_FS=y`, `CONFIG_BPF_SYSCALL=y`가 있다(`/proc/config.gz`). 현재 사용자 uid는 1000이고 `sudo`는 비밀번호가 필요하다. GitHub 호스트 ubuntu 러너는 "passwordless sudo"로 돈다고 문서화되어 있다. https://docs.github.com/en/actions/reference/runners/github-hosted-runners

| 방법 | 프로세스 시작 지연 | 파일 open 지연 | 놓치는 경우 | 측정 왜곡 | 근거 |
|---|---|---|---|---|---|
| **`LD_PRELOAD`** (생성자에서 sleep, `open`/`openat` 가로채기) | 생성자에서 가능. 단 동적 로더가 로드한 뒤이므로 로더 이전 비용은 제외 | libc 래퍼를 가로채면 가능 | **정적 링크 바이너리**(로더가 안 쓰임), **libc를 안 쓰는 바이너리(Go 비-cgo는 raw syscall)**, 직접 `syscall(2)`/인라인 asm, `setuid` 등 secure-execution 모드(변수 제거), 환경을 비우고 exec하는 중간 프로그램 | 지연이 **프로세스 안에서** 발생(커널 필터 대기와 달리 해당 프로세스의 CPU 스케줄 위에서 sleep). 자식 상속은 환경 변수에 의존. `fopen`→`openat` 내부 호출은 PLT를 안 타서 놓칠 수 있음(추론) | [1차] https://man7.org/linux/man-pages/man8/ld.so.8.html (secure-execution 시 LD_PRELOAD 제거, 정적은 문서가 직접 말하지 않고 "동적 링크가 아니면" 문맥), Go: https://metalbear.com/blog/hooking-go-from-rust-hitchhikers-guide-to-the-go-laxy ([2차] raw syscall을 후킹해야 했다는 서술) |
| **seccomp user notification** | `execve`/`execveat` 통지로 가능 | `open`/`openat`/`openat2` 통지로 가능 | 필터는 target이 **스스로 설치**하거나 상속(래퍼 필요). 한 스레드에 listener 필터 하나. 이미 존재하는 다른 필터가 더 높은 우선순위 동작을 반환하면 우회될 수 있음(문서: "보안 정책이 아님"). 필터가 fork·exec을 거쳐 상속된다는 점은 man 요약에서 확인하지 못했고 일반 seccomp 동작에서 이은 추론 | 통지 1회당 감독자 왕복. 커널 선행 벤치에서 동기 모드 `gettid`당 약 2.9 µs, 기본 모드 약 8.7 µs(단일 머신·단일 syscall). **포인터 인자는 `/proc/<tid>/mem`로 읽으며 TOCTOU 주의**. 지연 구현 자체(응답 전 sleep)는 단순 | [1차] https://man7.org/linux/man-pages/man2/seccomp_unotify.2.html , 벤치 [2차] https://lkml.iu.edu/2210.2/07733.html (검색 요약, 본문 미열람) |
| **ptrace** (`PTRACE_O_TRACEEXEC`, `PTRACE_SYSCALL`, `PTRACE_O_TRACESECCOMP`) | exec 이벤트에서 정지 후 sleep | syscall 진입 정지에서 | Yama `ptrace_scope=1`이면 후손만 추적 가능(래퍼 아래에서 띄우면 OK). 이미 추적 중인 프로세스는 재추적 불가(EPERM). 디버거·strace와 충돌 | 문서: syscall 정지가 진·출입에서 **시스콜당 두 번** 발생해 비용이 큼. `PTRACE_O_TRACESECCOMP`로 필터가 매칭된 시스콜만 정지시키면 줄일 수 있음(seccomp+ptrace 조합). **측정 대상(git·시제품)이 느려져서 A/B에 비대칭 왜곡**. 공개 per-syscall 수치는 못 찾음(미확인) | [1차] https://man7.org/linux/man-pages/man2/ptrace.2.html |
| **PATH 래퍼** (`git` 앞에 지연 셸/바이너리 두기) | 가능(래퍼가 sleep 후 exec) | 불가(open 지연 아님) | **절대경로 호출**, 스크립트 안의 `/usr/bin/git`, 데몬이 `git`을 `exec` 대신 라이브러리로 쓰는 경우, 다른 도구(`ssh`, `gpg`)는 별도 래퍼 필요 | 래퍼 자체가 **추가 프로세스 하나**를 만들어 Windows의 `cmd\git.exe` 래퍼와 닮은 비용이 섞임(이건 우연히 현실과 유사하나 의도한 모델과는 다름). 간단하고 정적/Go 바이너리 무관 | (원리 설명, 별도 출처 없음) |
| **fanotify 권한 이벤트** `FAN_OPEN_PERM`, `FAN_OPEN_EXEC_PERM` | `FAN_OPEN_EXEC_PERM`(Linux 5.0 이상)로 **exec 파일 open 시점에 커널이 사용자 공간 응답을 기다림** | `FAN_OPEN_PERM`으로 모든 open | 권한 이벤트는 `FAN_CLASS_CONTENT`/`PRE_CONTENT` 필요. **CAP_SYS_ADMIN 필요**(5.13부터 비특권 fanotify는 있으나 권한 이벤트는 불가). 인터프리터가 스크립트를 읽는 경우 `FAN_OPEN_EXEC_PERM`은 직접 exec만 잡음. FUSE/네트워크 FS는 제약. 마운트·파일시스템 단위 마크(`FAN_MARK_FILESYSTEM` 4.20+) | 구조가 **Linux AV 온액세스 스캔과 같음**(응답자가 허용/거부를 쓸 때까지 요청 프로세스가 커널에서 대기). 정적/Go/직접 syscall 모두 포착. 응답자 스레드 수·큐잉이 병렬 open을 직렬화할 수 있어 설계 필요. 응답자 프로세스 자체의 open은 이벤트에서 제외해야 함(자기 이벤트에 대한 데드락 회피) | [1차] https://man7.org/linux/man-pages/man7/fanotify.7.html , https://man7.org/linux/man-pages/man2/fanotify_init.2.html , https://man7.org/linux/man-pages/man2/fanotify_mark.2.html |
| **FUSE 지연 파일시스템** | exec 대상 파일 open도 FUSE 경유 | 모든 open/lookup이 사용자 공간 왕복 | 저장소를 FUSE 위에 둬야 함. fanotify는 FUSE에서 제약. 캐시·페이지 캐시 효과로 지연이 사라질 수 있음 | 파일시스템 자체 성능(FUSE 왕복 수십 µs 이상)이 섞임. 이번에 별도 근거를 읽지는 않음 | 로컬 커널에 `CONFIG_FUSE_FS=y`(확인), 나머지는 일반 지식(미검증) |

주의.
- `fanotify`의 `FAN_OPEN_PERM`이 **요청 프로세스를 막는다**는 점은 fetch 요약에서 "함의됨"으로 나왔고 man 페이지에서 직접 문장으로 확인하지 못했다. 설계 전에 7번 man 페이지의 해당 단락을 직접 읽어야 한다(권한 이벤트 응답 대기 서술은 널리 알려진 동작이나 이번 확인은 불완전하다).
- 위 방법 모두 **Windows의 프로세스 생성 콜백이 부모의 `CreateProcess` 경로에서 도는 구조**와 정확히 같지는 않다. fanotify exec 지연은 "자식이 실행 파일을 열 때" 지연되므로 부모가 `posix_spawn`에서 돌려받는 시점이 다르다(추론). 측정 대상이 `fork+exec` 완료 시각을 기준으로 하면 거의 동일한 합이 나온다.

### 4.2 GitHub Actions 러너에서

#### (a) `windows-latest`에서 Defender 실시간 감시는 기본으로 켜져 있는가

- **러너 이미지 빌드 스크립트가 Defender를 끈다.** `actions/runner-images` 저장소 `images/windows/scripts/build/Configure-WindowsDefender.ps1`("Desc: Disables Windows Defender")는 `Set-MpPreference`로 `DisableRealtimeMonitoring=$true`, `DisableBehaviorMonitoring`, `DisableIOAVProtection`, `DisableScriptScanning`, `DisableArchiveScanning`, `MAPSReporting=0`, `EnableControlledFolderAccess=Disable` 등을 설정하고, **`ExclusionPath = @("D:\", "C:\")`**를 추가한다. 또 `HKLM:\SOFTWARE\Policies\Microsoft\Windows Advanced Threat Protection` 키가 있으면 `ForceDefenderPassiveMode=1`로 Defender를 passive 모드로 둔다. 이 스크립트는 `build.windows-2025.pkr.hcl`과 `build.windows-2025-vs2026.pkr.hcl` 템플릿(둘 다 확인)에서 호출된다. 파일 마지막 변경은 2026-04-15(Windows 11용 `DisableBlockAtFirstSeen` 조정). 읽은 시점 저장소 main HEAD는 2026-12-09. https://raw.githubusercontent.com/actions/runner-images/main/images/windows/scripts/build/Configure-WindowsDefender.ps1 , https://raw.githubusercontent.com/actions/runner-images/main/images/windows/templates/build.windows-2025-vs2026.pkr.hcl
- `windows-latest`는 README 기준 `windows-2025`/`windows-2025-vs2026`로 매핑된다(gradual migration). 읽은 `Windows2025-VS2026-Readme.md`의 OS는 `10.0.26100 Build 33828`, 이미지 버전 `20261129.326.1`. 공개 저장소 러너는 4 vCPU/16 GB, 비공개 2 vCPU/8 GB. https://github.com/actions/runner-images/blob/main/README.md , https://docs.github.com/en/actions/reference/runners/github-hosted-runners
- **결론**: 이미지 빌드 시점에는 실시간 보호가 꺼지고 `C:\`·`D:\` 전체가 제외된다. 그러나 **실행 시점의 실제 상태(서비스 동작, WdFilter 부착, 이 설정이 부팅 후에도 유지되는지)는 확인하지 못했다(미확인)**. 이 스크립트가 이미지를 만든 뒤 일반화(sysprep) 과정에서 초기화되는지 등을 모르기 때문이다. 러너 안에서 `Get-MpComputerStatus`와 `fltmc filters`로 직접 확인하는 프로브 스텝이 필요하다.
- 일화: `windows-latest` 느림 이슈에서 한 기여자가 Defender를 꺼도 큰 차이 없다고 보고. https://github.com/actions/runner-images/issues/7320 (검색 요약 기준).

#### (b) `Set-MpPreference`로 끄고 켤 수 있는가

- Windows VM은 **관리자 권한·UAC 해제**로 구성된다(GitHub 문서). 이미지 스크립트가 같은 cmdlet으로 껐으므로 **껐다 켜는 것 자체는 원리상 가능**하다. `-DisableRealtimeMonitoring`: "$False를 주거나 지정하지 않으면 실시간 보호를 쓴다". https://learn.microsoft.com/en-us/powershell/module/defender/set-mppreference
- 제한 요인: **Tamper Protection이 켜져 있으면** 실시간 보호·행위 모니터링·제외 수정 등을 못 바꾼다(레지스트리 수정도 차단). 관리형 장비에서는 정책 변경이 성공한 듯 보여도 차단된다. https://learn.microsoft.com/en-us/defender-endpoint/tamper-protection-overview . 러너가 이 보호 아래인지는 미확인. 같은 이유로 `ForceDefenderPassiveMode`가 적용된 상태라면 `Set-MpPreference`로 켜도 **수동 모드라서 실시간 스캔이 실제로 돌지 않을 수 있다**(문서 문구에서 이은 추론, 미검증).
- 되돌리기(켜기)에는 `DisableRealtimeMonitoring $false`와 `Remove-MpPreference -ExclusionPath C:\,D:\`(cmdlet 존재는 일반 지식, 이번에 문서 확인 안 함)가 필요하고, 제외 목록이 `C:\`·`D:\` 전체라서 이것을 지우지 않으면 켜도 우리 작업 디렉터리는 스캔되지 않는다. 이 판단은 스크립트 내용에서 직접 도출했다.
- Dev Drive 성능 모드(`Set-MpPreference -PerformanceModeStatus Enabled`)는 Windows 11 대상이다. 러너는 Windows Server 2025이므로 해당 없음으로 보는 게 맞다(Server는 지원 OS 목록에 없음). https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-endpoint-antivirus-performance-mode . `windows-11-arm` 라벨은 별개이며 거기서는 미확인.

#### (c) Windows에서 프로세스 시작에 인위적 지연을 넣는 방법의 실현 가능성

| 방법 | 동작 | 실현성 | 왜곡·한계 | 근거 |
|---|---|---|---|---|
| **IFEO `Debugger`** | `CreateProcess` 사용자 모드 구간에서 대상 exe 이름의 `Debugger` 값을 읽어 **그 "디버거"를 대신 실행**하고 원래 명령줄을 뒤에 붙임 | 쉬움(레지스트리 한 줄, 관리자 권한 있음) | 호출자가 돌려받는 핸들·PID가 **디버거의 것**. `DEBUG_PROCESS` 플래그로 IFEO를 우회하므로 래퍼 exe가 자기 자식을 만들 때 그 플래그를 써야 함. stdio 상속·종료 코드 전달을 래퍼가 맡아야 함. 래퍼 exe 자체의 생성 비용이 추가됨 | [2차] https://learn.microsoft.com/en-us/archive/blogs/greggm/inside-image-file-execution-options-debugging , https://learn.microsoft.com/en-us/archive/blogs/junfeng/image-file-execution-options (검색 요약) |
| **PATH 래퍼 exe** | `git.exe` 자리에 지연 후 진짜 git을 spawn하는 shim | 가장 쉽고 안전 | 절대경로 호출은 못 막음. Git for Windows 구조(래퍼→실제)와 비슷해 의도 구분이 필요 | (원리) |
| **Detours류 주입** | `DetourCreateProcessWithDll`이 부모가 자식을 만들 때 자식의 import table에 DLL을 끼워 "앱 코드가 실행되기 전"에 로드. 그 DLL에서 지연·후킹 | 중간. 벤치 하네스(부모) 쪽 코드 변경 필요, **32/64비트별 DLL**, 자식의 자식까지 가려면 DLL 안에서 다시 후킹 | 부모가 하네스일 때만 확실. 래퍼가 중간에 끼면 전파가 깨질 수 있음 | https://github.com/microsoft/Detours/wiki/OverviewHelpers |
| **AppInit_DLLs** 등 전역 주입 | 모든 GUI 프로세스에 DLL 주입 | 낮음 | Secure Boot 환경에서 막힌다는 서술은 KAPC 주입에 대한 것(§1.1)이며 AppInit_DLLs 동작은 이번에 확인하지 않음 | 미확인 |
| **커널 드라이버**(프로세스 생성 콜백·minifilter) | 진짜 AV와 같은 경로에서 지연 | 낮음 | 서명 필요(테스트 서명 모드·재부팅). GitHub 호스트 러너에서 가능한지 미확인. WDK 샘플 `scanner` minifilter가 존재하고 xperf로 지연을 볼 수 있다는 점만 확인 | https://learn.microsoft.com/en-us/archive/blogs/ntdebugging/hotfix-to-enable-mini-filter-performance-diagnostics-with-xperf-for-windows-server-2008r2 |
| **Defender를 실제로 켜기** | 진짜 minifilter+프로세스 콜백 경로 | 중간(§4.2-b 프로브 필요) | Defender 특성이지 사내 제품이 아님. 이미지가 passive로 둔 경우 동작 불확실 | §4.2-a |

---

## 5. 종합: 우리 벤치에서 "보안 프로그램 개입"을 어떻게 모사할 것인가

### 5.1 모델부터 정한다

공개 자료가 지지하는 구조는 아래 선형 모델이다(추론이며 사내 실측으로 검증해야 한다).

```
T(작업) ≈ N_proc × c_proc + N_open × c_open + (pwsh 호출 수) × c_pwsh + 순수 실행 시간
```

- `c_proc`: 프로세스당 고정비(생성 콜백 + 이미지 로드 + 주입 DLL). 래퍼·sh까지 포함하면 git 호출 1회의 N_proc는 2 이상.
- `c_open`: 파일 open당 비용(minifilter 사전 생성 콜백). 논문 초록이 OPEN에 집중된다고 보고.
- `c_pwsh`: pwsh 고유 비용. 이미 알려진 약 1초(사용자 관측)에는 .NET/JIT/AMSI/서명 검증이 모두 섞여 있다(§1.2).
- 우리 후보 구조는 N_proc와 N_open을 줄이는 방식이므로, **c_proc, c_open을 독립 파라미터로 스윕하는 벤치**가 구조 비교에 맞다. 특정 제품 한 개의 재현이 목적이 아니다.

### 5.2 권고 (우선순위)

1. **선행: 사내 PC에서 파라미터를 실측한다.** (a) 시제품과 같은 종류의 빈 native exe를 1000회 spawn해 `c_proc`, (b) 작은 파일 N개 open 루프로 `c_open`, (c) `cmd\git.exe --version`과 `mingw64\bin\git.exe --version` 비교로 래퍼 비용, (d) `pwsh -NoProfile -Command 1`로 `c_pwsh`. 비교용으로 같은 exe를 보안 제품이 제외한 경로가 가능하다면 그곳에서도 잰다(정책 허용 시). Defender라면 `New-MpPerformanceRecording`, 제품 무관이면 xperf `minifilterdelay`/Procmon으로 minifilter 지연과 프로세스 생성 지연을 분리한다. 이 수치가 있어야 모사 파라미터가 임의가 아니게 된다.
2. **Linux(WSL2)에서의 주 모사 도구는 `fanotify` 권한 이벤트**로 한다. 이유는 (i) 커널 레벨이라 정적 링크·Go·직접 syscall을 놓치지 않는다(§4.1), (ii) 요청 프로세스가 응답을 기다리는 동기 모델이라 minifilter 사전 콜백 대기와 구조가 같다, (iii) 로컬 WSL2 커널에 필요한 옵션이 있고(확인) 호스트 ubuntu 러너는 passwordless sudo다(문서). 구성: `FAN_OPEN_EXEC_PERM`에 `c_proc`, `FAN_OPEN_PERM`에 `c_open` 지연을 적용하고 대상 파일시스템(벤치 작업 디렉터리)을 `FAN_MARK_FILESYSTEM` 또는 마운트로 지정. 응답자는 스레드 풀로 병렬 지연하고 **자기 자신과 측정 하네스의 open은 제외**한다. 이 방식이면 후보 A(데몬)·B(셸 함수·MCP)·C(라이브러리 내장)·D(설정 튜닝) 모두 같은 규칙에서 공정하게 비교된다. 데몬은 상주하므로 `c_proc`를 한 번만 내고, git을 매번 exec하는 대안은 매번 낸다.
3. **보조(교차검증)로 `LD_PRELOAD`와 PATH 래퍼**를 쓴다. 구현이 쉬우므로 fanotify 결과를 대략 재현하는지 확인하는 용도다. 단 정적 링크된 시제품(Rust musl 등)과 Go 클라이언트는 놓치므로 **주 도구로 쓰지 않는다**. ptrace는 측정 대상을 직접 느리게 해 비대칭 왜곡이 크므로 제외, seccomp-notify는 에이전트 설계와 TOCTOU 주의 때문에 fanotify로 충분하면 쓰지 않는다.
4. **Windows 러너는 "개입 없음(기본) / Defender 켬" 2조건으로 돌리되 프로브 스텝을 먼저 넣는다.** 프로브: `Get-MpComputerStatus`(RealTimeProtectionEnabled, AMRunningMode 등 필드 이름은 이번에 문서 확인 못했으니 출력 전체를 로그에 남길 것), `fltmc filters`, 레지스트리 `ForceDefenderPassiveMode` 존재 여부, `Set-MpPreference -DisableRealtimeMonitoring $false` 후 EICAR류가 아닌 **빈 exe 루프 지연 변화**. 켜기가 안 먹으면 그 사실을 결과에 명시하고 Windows 러너는 "무보안 대조군 + 구조적 프로세스·I/O 수 계측" 용도로만 쓴다. 인위적 지연이 필요하면 PATH 래퍼(가장 안전) 또는 하네스 한정 Detours를 쓴다. IFEO는 PID·핸들 의미가 바뀌어 측정 하네스와 충돌하므로 비권장.
5. **보고서에는 반드시 절대값이 아닌 `N_proc`, `N_open`(trace2 child_start 수, ETW/strace로 센 open 수)을 함께 싣는다.** 지연 파라미터가 바뀌어도 구조 비교가 유지되게 한다.

### 5.3 이 모사의 한계 (숨기지 말 것)

- **제품 불일치**: 사내 제품이 무엇인지 모르므로 Defender 기반 재현은 대표성이 없다. 제품별로 동기/비동기 스캔, 캐시, 클라우드 평판 조회가 다르다(추론).
- **캐시·평판 효과 미모사**: 실제 제품은 "이미 본 파일은 건너뛰기"(Defender 진단 출력의 `SkipReason=Optimization` 등)가 있을 수 있다. 첫 실행과 반복 실행의 비용 차이, 파일 크기·서명에 따른 차이를 상수 지연으로는 못 담는다. 일화(361 MB exe)가 크기 의존을 시사한다.
- **프로세스당 비용이 이미지 수·주입 DLL에 따라 다를 수 있는데 모사는 상수 하나로 뭉친다.** 시제품 exe가 이미지 수를 얼마나 줄이는지에 따른 이득은 이 방식으로 못 본다(실측 필요).
- **Linux 자체가 프로세스 생성이 싸다**: Windows의 기본 프로세스 비용(빈 exe 약 5–10 ms)과 MSYS2 fork 에뮬레이션, 래퍼 이중 프로세스는 Linux에 없다. `c_proc`에 그 기본치를 포함해 설정하지 않으면 격차가 과소평가된다. 반대로 포함하면 순수 보안 개입분이 섞인다. 파라미터를 분리해 기록할 것.
- **fanotify 지연 모델의 비동기성**: 응답 지연을 스레드 sleep으로 구현하면 실제 AV의 CPU 점유·디스크 읽기 경쟁(스캔 엔진이 파일을 읽음)이 없다. 병렬 open이 많을 때 실제 제품이 직렬화(스캔 서비스 병목)하는지 여부도 미확인이라 응답자 병렬도를 변수로 두어야 한다.
- **GitHub 러너는 공유 인프라**라 노이즈가 크다. 반복·교차 실행·중앙값과 신뢰구간 보고가 필요하다(Git for Windows PR이 100회 교차 실행과 구간을 싣는 방식이 참고가 된다).
- **EDR 텔레메트리 비용 미모사**: 사용자 모드 후킹과 ETW 비동기 전송 등은 지연 주입으로 재현되지 않는다.
- **WSL2 내부는 Windows 보안 개입을 거의 안 받는다(§3.3)**. WSL2에서 도는 벤치 결과를 "Windows 사내 PC의 성능"으로 번역하려면 지연 주입 모델의 타당성이 곧 결과 타당성이다.

---

## 6. 미확인 항목 (한곳에 모음)

1. 보안 제품 ON/OFF 통제 A/B로 작은 native exe 1회 실행 비용을 잰 공개 측정.
2. `pwsh` 시작 시 로드되는 어셈블리·이미지 총수(공개 문서).
3. 프로세스 생성 콜백이 생성을 거부할 수 있는지, 이미지 로드 콜백이 동기 대기를 하는지(이번 문서에서 직접 문장 확인 못함).
4. AMSI가 .NET `Assembly.Load`를 스캔하는지(근거 못 찾음).
5. 서드파티 EDR/AV 제품 중 WSL2를 어떻게 취급하는지, 플러그인 없는 Defender가 WSL 내부를 실제로 못 보는지에 대한 직접 문장.
6. `wsl.exe` 호출 1회의 시작 비용 공개 측정.
7. `windows-latest` 러너의 **실행 시점** Defender 상태, 서비스 동작, WdFilter 부착, Tamper Protection 여부, 재활성화 가능성.
8. IFEO의 전역·자식 전파 동작을 상세히, AppInit_DLLs 동작(이번에 확인 안 함).
9. 호스트드 Windows 러너에서 커널 드라이버(테스트 서명) 로드 가능성.
10. VS Code 설정별 git 호출 감소량의 정량 근거, 훅·서브모듈 호출이 Windows에서 `sh.exe`를 실제로 거치는지의 직접 근거.
11. Git for Windows MinGit/포터블 외 배포에서의 `core.fscache` 기본값, Scalar가 설정하는 fsmonitor 값.
12. Al-Saleh & Hamdan 논문 본문 수치(PDF 텍스트 추출 실패, 초록만 확인).
13. JetBrains 2026-09 블로그 본문(403), malwaretech 글 본문(검색 요약만).
14. `fanotify` 권한 이벤트가 요청 프로세스를 실제로 막는다는 man 문장(요약상 "함의"로만 확인).
15. 사내 보안 제품의 이름·필터 altitude·동기/비동기 여부.

---

## 부록: 이번에 읽은 주요 출처 목록

- Dev Drive: https://learn.microsoft.com/en-us/windows/dev-drive/ , 성능 모드: https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-endpoint-antivirus-performance-mode , Defender 성능 분석기: https://learn.microsoft.com/en-us/defender-endpoint/tune-performance-defender-antivirus , Tamper protection: https://learn.microsoft.com/en-us/defender-endpoint/tamper-protection-overview
- WSL: https://learn.microsoft.com/en-us/defender-endpoint/mde-plugin-wsl , https://learn.microsoft.com/en-us/windows/wsl/filesystems , https://learn.microsoft.com/en-us/windows/wsl/wsl-config
- 커널 콜백·필터: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-pssetcreateprocessnotifyroutineex , https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-pssetloadimagenotifyroutine , https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/filter-manager-concepts , https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/about-file-system-filter-drivers , AMSI: https://learn.microsoft.com/en-us/windows/win32/amsi/antimalware-scan-interface-portal
- PowerShell: https://learn.microsoft.com/en-us/powershell/scripting/dev-cross-plat/performance/startup-performance , https://github.com/PowerShell/PowerShell/pull/8341 , https://devblogs.microsoft.com/powershell/optimizing-your-profile/
- Git for Windows: https://gitforwindows.org/git-wrapper , https://github.com/git-for-windows/git/issues/2283 , https://github.com/git-for-windows/MINGW-packages/pull/230 , https://github.com/git-for-windows/git/pull/6512 , https://raw.githubusercontent.com/git-for-windows/build-extra/main/ReleaseNotes.md , https://raw.githubusercontent.com/git-for-windows/build-extra/main/installer/install.iss , https://gitforwindows.org/windows-vs-linux-fork-and-exec-semantics
- Git 업스트림: https://raw.githubusercontent.com/git/git/master/Makefile , https://raw.githubusercontent.com/git/git/master/Documentation/config/core.adoc , https://raw.githubusercontent.com/git/git/master/Documentation/config/feature.adoc , https://git-scm.com/docs/git-fsmonitor--daemon , https://git-scm.com/docs/scalar , https://raw.githubusercontent.com/git/git/master/Documentation/technical/api-trace2.adoc
- 러너: https://raw.githubusercontent.com/actions/runner-images/main/images/windows/scripts/build/Configure-WindowsDefender.ps1 , https://github.com/actions/runner-images/blob/main/README.md , https://docs.github.com/en/actions/reference/runners/github-hosted-runners
- Linux man: https://man7.org/linux/man-pages/man7/fanotify.7.html , https://man7.org/linux/man-pages/man2/fanotify_init.2.html , https://man7.org/linux/man-pages/man2/fanotify_mark.2.html , https://man7.org/linux/man-pages/man2/seccomp_unotify.2.html , https://man7.org/linux/man-pages/man2/ptrace.2.html , https://man7.org/linux/man-pages/man8/ld.so.8.html
- 호출자 쪽: https://raw.githubusercontent.com/microsoft/vscode/main/extensions/git/package.nls.json , https://raw.githubusercontent.com/starship/starship/master/docs/config/README.md , https://raw.githubusercontent.com/romkatv/gitstatus/master/README.md
- 측정·일화: https://randomascii.wordpress.com/2018/10/15/making-windows-slower-part-2-process-creation/ , https://randomascii.wordpress.com/2018/02/11/zombie-processes-are-eating-your-memory/ , https://nexte.st/docs/installation/windows/ , https://github.com/microsoft/Windows-Dev-Performance/issues/87 , https://devblogs.microsoft.com/visualstudio/devdrive/ , https://raw.githubusercontent.com/S42yt/FreSH/master/docs/benchmarks.md , https://www.jucs.org/jucs_25_9/precise_performance_characterization_of/jucs_25_09_1089_1108_alsaleh.pdf
