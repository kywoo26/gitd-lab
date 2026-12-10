# R11. 보안 제품이 프로세스와 파일을 다루는 방식과 그것을 닮은 모사 모델

- 작성일: 2026-12-10. URL은 이날 연 것이다. 본문을 열지 못하고 검색 요약으로만 본 것은 "(검색 요약)"으로 표시했다.
- 표기
  - **[1차]**: 벤더·Microsoft 공식 문서, 공식 소스, 특허.
  - **[2차]**: 블로그, 논문, 시험기관 보고서.
  - **[일화]**: 포럼이나 이슈에 올라온 개인 측정.
  - **도출**: 공개 수치를 내가 나눗셈 등으로 바꾼 값.
  - **추정**: 근거 문서가 직접 말하지 않아 내가 이어 붙인 것. 이유를 함께 적는다.
  - **미확인**: 찾지 못했거나 열지 못한 것.
- 범위: 성능 영향을 이해하고 벤치에서 재현하는 데까지다. 보안 제품을 우회하거나 끄는 방법은 다루지 않는다. 완화책은 정책 안에서 승인받아 쓰는 것만 적는다.
- 앞선 문서: [R4](R4-windows-interception.md)(개입 경로와 모사 기법 비교). 이 문서는 R4의 선형 모델 `T ≈ N_proc × c_proc + N_open × c_open`을 메커니즘 수준으로 쪼개고, 모사기 v2의 명세(§5)를 준다.
- 사내 PC에 깔린 제품의 이름과 설정은 모른다. 제품별 동작은 공개 문서가 있는 것(주로 Microsoft Defender, 일부 ESET·Kaspersky·AhnLab·국내 DRM 특허)에서 가져왔다. 다른 제품으로 넓힌 일반화는 모두 추정이다.

---

## 0. 요약

1. **비용은 상수가 아니라 "처음 보느냐"에 달려 있다.** 백신은 파일 신원(볼륨, FileId)과 변경 표지로 검사 결과를 캐시하고, 쓰기나 시그니처 갱신이 있으면 다시 검사한다. 근거는 다음과 같다.
   - Microsoft 컨테이너 AV 지침 [1차], ESET [1차], Kaspersky [1차], Defender의 `SkipReason=Optimization` [1차].
   - 러너 실측: Defender를 켜자 `git submodule status` 첫 실행은 +903 ms, 반복 실행은 +40 ms 안팎이었다(§2.3).
   - 공개 일화: 80초 동안의 검사 18,654건 가운데 99.8%가 "이미 아는 파일"로 건너뛰어졌고 중앙값은 0.24 ms였다.

   따라서 "프로세스당 고정 지연"이라는 v1 모델은 반복 호출 비용을 과대평가하고, 새로 빌드한 exe와 새로 쓴 파일의 비용은 과소평가한다.
2. **동기로 기다리게 하는 지점은 넷이다.** 하나는 프로세스 생성 콜백인데, 부모 스레드에서 돌고 생성을 거부할 수 있다[1차]. 나머지 셋은 실행 이미지의 section 생성, 파일 열기(Defender 기본은 "Open now, scan now"[1차]), 쓰기 핸들의 마지막 닫기(WDK scanner 예제의 `PreCleanup` 재검사[1차], Microsoft 보안 블로그의 "handle을 닫을 때"[1차])다. 읽기·쓰기·rename·속성 조회 자체에는 검사가 거의 붙지 않는다. 논문[2차]과 일화[일화]가 이를 말한다. EDR의 ETW 수집은 대상 스레드를 막지 않는 비동기 버퍼이고[1차], 비용은 다른 프로세스의 CPU 사용으로 나타난다.
3. **검사 엔진은 작업자 수가 정해진 서비스다.** WDK scanner 예제는 사용자 모드 스레드 2개(최대 64)에 미결 요청 10개를 두고, 커널은 `FltSendMessage`로 응답을 무기한 기다린다[1차]. 동시 요청이 작업자 수를 넘으면 요청한 스레드가 줄을 선다. MsMpEng의 실제 작업자 수는 미확인이다. Cursor 사례[1차 포럼]에서는 분당 git 500개가 몰리자 `rev-parse`가 10 ms에서 10.6 s로 늘었다.
4. **DRM은 프로세스마다 DLL을 넣는다.** 비대상 프로세스도 예외가 아니었다. python.exe와 java.exe에 Fasoo DLL 3~5개가 올라온 기록이 있다[일화]. 비용은 평균보다 꼬리에서 나타난다. 240번에 1번꼴로 약 20 s 멈췄고, 한 번은 17분 멈췄으며, 초기화 직후 stdout이 사라진 경우가 30번에 20번이었다[일화]. 국내 커뮤니티에서 수치가 붙은 "DRM·백신 때문에 git·npm이 느리다" 사례는 찾지 못했다(미확인).
5. **모사기 v2**(§5)의 구성은 다음과 같다.
   - `LD_PRELOAD` shim과 `LD_AUDIT`의 `la_objopen`이 자식 프로세스 안에서 가로챈다.
   - 가로챈 요청은 별도 **검사 에이전트** 프로세스에 Unix socket으로 동기 요청을 보낸다.
   - 에이전트는 요청마다 실제로 파일을 읽고 해시를 계산하며, 그 결과를 (dev, ino, size, mtime) 캐시에 둔다. 작업자 수는 제한하고 요청은 FIFO 대기열에 넣는다. 쓰기 뒤 닫을 때는 재검사한다.
   - shim은 프로세스가 시작할 때 주입 모듈 초기화(실제 파일 매핑과 CPU 사용)를 낸다.
   - 프로파일은 P0(개입 없음), P1(Defender 수준, 러너로 보정), P2(백신+DRM/DLP+EDR, 무거운 사내 PC), P3(Dev Drive 성능 모드, 비동기 검사)이고, 꼬리 멈춤 오버레이 F를 덧붙일 수 있다.
6. **러너 실측에 해석 문제가 있다(§2.3).** Defender를 켜자 프로세스 하나짜리 호출(`rev-parse`, `log`)이 반복 실행에서도 +18~26 ms씩 늘었다. 프로세스 50개짜리 `submodule`의 반복 증가분은 +40 ms였으니 프로세스 수로는 설명되지 않는다. 유력한 후보 하나는 벤치 하네스가 실행마다 비우는 `GIT_TRACE2_EVENT` 로그 파일이다. git이 그 파일에 쓰고 닫을 때 검사가 붙는다(추정). 측정 계획(§6)에서 이를 가른다.

---

## 1. 구성 요소별 동작 (시점별)

### 1.1 백신 실시간 감시

**프로세스 생성부터 종료까지**

| 시점 | 무엇을 하나 | 동기 여부 | 근거 |
|---|---|---|---|
| 부모가 `CreateProcess`를 부름. 첫 스레드가 삽입될 때 | `PsSetCreateProcessNotifyRoutineEx` 콜백이 **생성하는 스레드(부모)의 문맥**에서 PASSIVE_LEVEL로 돈다. `PS_CREATE_NOTIFY_INFO.CreationStatus`에 오류를 넣으면 생성이 막힌다 | 동기. 부모의 `CreateProcess` 시간에 그대로 더해진다 | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-pssetcreateprocessnotifyroutineex , https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_ps_create_notify_info |
| 같은 시점, Defender | 엔진이 "process creation callback을 통해 프로세스 생성 시점에 파일 내용을 검사"한다 | 동기 | [1차] https://www.microsoft.com/security/blog/2022/06/30/using-process-creation-properties-to-catch-evasion-techniques |
| exe·DLL의 image section 생성 | minifilter가 `IRP_MJ_ACQUIRE_FOR_SECTION_SYNCHRONIZATION`(`SyncTypeCreateSection`, `PageProtection`)을 받아 실행용 매핑을 알아본다. WdFilter가 여기서 `FltSendMessage`로 MsMpEng의 답을 기다리는 스택이 관찰됐고, OSR의 답변자는 "A/V가 이 콜백에서 검사를 거는 것은 매우 흔하다"고 했다 | 동기 | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/flt-parameters-for-irp-mj-acquire-for-section-synchronization , [일화] https://community.osr.com/t/wdfilter-deadlocks-with-fltcreatesectionfordatascan/58187 |
| 이미지가 매핑된 뒤, 진입점 전 | `PsSetLoadImageNotifyRoutine` 콜백. 주 exe면 새 프로세스 문맥에서 돈다. 반환값이 없어 거부는 못 한다. 등록 상한은 64 | 통지(이 콜백 자체의 대기 여부는 문서에 없음) | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nc-ntddk-pload_image_notify_routine |
| 서명되지 않은 바이너리 실행 | "binary(.exe, .dll…)가 실행될 때 디지털 서명이 없으면 Defender는 실시간 보호 검사를 시작한다" | 동기로 추정(문서는 "검사를 시작한다"까지만 말함) | [1차] https://learn.microsoft.com/en-us/defender-endpoint/troubleshoot-performance-issues |
| 처음 보는 exe의 신뢰 판정 | 성능 분석기 출력에 `Reason=TrustCheck` 행이 있다. 처음 실행한 `mise.exe` 하나에 6.4 s(그 밖에 OnOpen 1.1 s)가 걸린 기록이 있다. 공식 정의는 미확인 | 동기로 보임 | [일화] https://github.com/GUYI-AI/gugu/pull/3469 |
| 프로세스 종료 | 검사와 관련된 공개 근거 없음 | — | 미확인 |

- 사용자 모드 엔진에 파일 내용을 넘기는 표준 경로는 `FltCreateSectionForDataScan`이다. minifilter가 section을 만들어 사용자 모드 검사 엔진에 핸들로 건넨다[1차]. https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/fltkernel/nf-fltkernel-fltcreatesectionfordatascan
- 설치 위치가 비용을 바꾼다. Dev Drive 문서는 도구가 "administrator or per-user location"에 있느냐에 따라 Defender 동작이 달라진다고 쓴다[1차]. https://learn.microsoft.com/en-us/windows/dev-drive/
  - JetBrains는 2026-09 글에서 쓰기 보호 경로(관리자 설치)의 프로세스가 더 넓은 신뢰를 받는다고 썼다.
  - 사용자 경로(`%LOCALAPPDATA%\Programs`)에 설치한 IDE는 콜드 스타트 검사가 10–40 s였다.
  - Microsoft는 Defender 1.449.454.0에서 이를 개선했다[1차].
  - 출처: https://blog.jetbrains.com/dotnet/2026/09/09/why-rider-and-resharper-were-slow-to-start-and-how-microsoft-helped-fix-the-problem/
- 서명된 파일의 실시간 검사를 건너뛴다는 Defender 공식 문서는 찾지 못했다(미확인). 위 두 근거를 합치면 "서명 + 쓰기 보호 경로 = 신뢰"로 읽는 것이 가장 가깝다(추정).

**파일 열기·읽기·쓰기·닫기**

| 시점 | 무엇을 하나 | 근거 |
|---|---|---|
| 열기(`IRP_MJ_CREATE`), 비성능 모드 | Defender 기본은 **동기**다: "Opening a file initiates a real-time protection scan … Open now, scan now" | [1차] https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-endpoint-antivirus-performance-mode |
| 열기, 신뢰된 Dev Drive의 성능 모드 | **비동기**다: "Open now, scan later". Windows 11에서 Defender가 주 백신일 때만 쓸 수 있다 | [1차] 같은 문서 |
| 열기, WDK scanner 예제 | `PostCreate`에서 대상 확장자(기본 `doc`)면 파일 앞 `max(1024, 섹터)` 바이트를 non-cached로 읽고 `FltSendMessage(Timeout=NULL)`로 보낸 뒤 무기한 기다린다. 쓰기 권한으로 열렸으면 stream handle context에 `RescanRequired`를 단다. 실제로 쓰지 않아도 단다 | [1차] https://github.com/microsoft/Windows-driver-samples/tree/main/filesys/miniFilter/scanner |
| 읽기(`IRP_MJ_READ`) | 예제는 등록하지 않는다. 논문은 AV 아래서 READ가 오히려 빨라졌다고 했다(AV가 먼저 읽어 캐시를 데움) | [1차] 예제, [2차] 논문(§2.2) |
| 쓰기(`IRP_MJ_WRITE`) | 예제는 쓰기 버퍼 앞 1024 B를 동기로 보낸다. 주석은 "메모리 매핑 쓰기까지 다루려면 close 때 검사해야 한다"고 쓴다. 논문에서는 WRITE 지연이 모든 경우 3 ms 미만이었다 | [1차] 예제, [2차] 논문 |
| 마지막 핸들 닫기(`IRP_MJ_CLEANUP`) | 예제는 `RescanRequired`면 다시 **동기 검사**한다. Microsoft 보안 블로그는 파일 쓰기를 "handle을 닫을 때마다" 검사한다고 쓴다. Szorc는 다른 I/O가 수십 µs일 때 `CloseHandle()`이 1–10+ ms였다고 관측했다 | [1차] 예제, [1차] 2022 보안 블로그(위), [2차] https://gregoryszorc.com/blog/2021/04/06/surprisingly-slow/ |
| 쓰기 뒤 첫 읽기용 열기 | "first read-data open after write costs a full scan, later opens cached". 서명 없는 DLL 하나에 약 20–30 ms였다. **`FILE_READ_ATTRIBUTES`만으로 연 것은 검사를 부르지 않았다** | [일화] https://github.com/velopack/velopack/issues/1129 |
| rename(`IRP_MJ_SET_INFORMATION`) | 예제는 등록하지 않는다. rename 시점에 검사하는 옵션은 Sophos 구버전 옵션만 찾았다 | 미확인(검색 요약) |
| 속성 조회(stat 상당) | 위 velopack 관측 외에 공개 근거 없음. `IRP_MJ_QUERY_OPEN`의 FLT_PARAMETERS 문서는 있지만 어떤 호출이 이것을 만드는지는 문서에서 확인 못 함 | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/flt-parameters-for-irp-mj-query-open , 나머지 미확인 |

- 쓰고 닫을 때 검사하는지, 다음 열기에서 검사하는지는 근거끼리 갈린다(위 velopack 대 보안 블로그·Szorc). 모사에서는 스위치로 둔다(§5.5).
- 다른 제품의 검사 시점
  - ESET는 기본으로 "opened, created, or executed" 때 검사한다[1차]. https://help.eset.com/eis/20/en-US/idh_config_amon.html
  - Defender `RealTimeScanDirection`: 0=들어오고 나가는 파일 모두(기본), 1=들어오는 것, 2=나가는 것, NTFS 한정[1차]. https://learn.microsoft.com/en-us/powershell/module/defender/set-mppreference
  - AhnLab V3의 실시간 검사 시점 옵션은 공개 매뉴얼에서 찾지 못했다(미확인).

**사용자 모드 검사 서비스와의 통신, 작업자 수**

- `FltSendMessage`의 Timeout은 100 ns 단위다[1차]. NULL이면 무기한 기다린다. 미리 걸린 `FilterGetMessage`가 없으면 보내는 쪽이 대기한다. https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/fltkernel/nf-fltkernel-fltsendmessage
- WDK scanner 예제의 사용자 모드 쪽[1차]
  - 스레드는 `SCANNER_DEFAULT_THREAD_COUNT 2`, `SCANNER_MAX_THREAD_COUNT 64`.
  - 스레드마다 `FilterGetMessage`를 5개씩 미리 건다. 따라서 미결 요청은 10개다.
  - IOCP 하나에서 꺼내 `FilterReplyMessage`로 답한다.
  - 통신 포트는 `MaxConnections=1`이다.
  - 스캐너 자신의 프로세스가 연 파일은 `PreCreate`에서 바로 통과시킨다(재귀 방지).
- MsMpEng의 실시간 검사 스레드 수: 미확인.
- 처리 속도의 단서: Defender on Linux 문서의 예시 통계를 나누면 파일당 약 12–81 ms다(도출). 조건을 알 수 없는 예시 출력이다[1차]. https://learn.microsoft.com/en-us/defender-endpoint/linux-support-perf
- 비용 성격(추정): 기다리는 것은 요청 스레드이고 CPU는 엔진 프로세스가 쓴다. 따라서 코어가 적은 PC에서는 엔진 CPU가 git과 경쟁한다.

**캐시**

| 제품 | 키 | 무효화 | 근거 |
|---|---|---|---|
| Microsoft 지침(컨테이너 AV) | "volume GUID와 FileId로 색인한 검사 캐시" | 시그니처 갱신 뒤에는 skip하지 말 것 | [1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/anti-virus-optimization-for-windows-containers |
| Defender | 공개 안 됨. 단서: `SkipReason=Optimization`, `DisableCacheMaintenance`, 릴리스 노트의 "internal Defender file cache", "persistent user mode cache", "real-time protection cache" | 미확인 | [1차] https://learn.microsoft.com/en-us/defender-endpoint/tune-performance-defender-antivirus , https://learn.microsoft.com/en-us/defender-endpoint/msda-updates-previous-versions-technical-upgrade-support |
| ESET Smart optimization | 이미 검사한 파일은 수정되지 않으면 다시 검사하지 않음 | 수정, 엔진 갱신 직후 | [1차] https://help.eset.com/eis/20/en-US/idh_config_amon.html |
| Kaspersky iChecker/iSwift | DB 릴리스 날짜, 마지막 검사일, 설정 | 위 셋 중 하나가 바뀔 때. iSwift는 NTFS 전용, iChecker는 큰 파일 제외 | [1차] https://support.kaspersky.com/KESWin/12.5/en-us/133733.htm |
| Symantec SEP | 깨끗한 파일 캐시, 재부팅 뒤 유지 | 정의 갱신 때 재검사하거나 비움 | [1차, 검색 요약] https://knowledge.broadcom.com/external/article/156652 |
| AhnLab V3 | "Smart Scan: 새 파일과 바뀐 파일만 검사" | 실시간 검사의 캐시 규칙은 미확인 | [1차] https://help.ahnlab.com/cpp/1.0.2/en_us/policy_v3net90_advanced_scan.htm |

**클라우드 평판**

- Block at First Sight는 "인터넷에서 받았거나 Internet zone에서 온" 실행 파일에만 클라우드를 쓴다. 판정이 날 때까지 기본 10 s, 최대 60 s 실행을 막는다[1차].
  - https://learn.microsoft.com/en-us/defender-endpoint/configure-block-at-first-sight-microsoft-defender-antivirus
  - https://learn.microsoft.com/en-us/defender-endpoint/configure-cloud-block-timeout-period-microsoft-defender-antivirus
- 로컬에서 빌드한 exe에는 MOTW(Zone.Identifier)가 없으므로 이 경로를 타지 않는다고 본다(추정, 문서 조건에서 도출).
- MOTW가 없는 파일에도 일반 클라우드 메타데이터 조회가 일어나는지는 미확인이다.
- 클라우드 응답 시간 사례: 초기 판정 312 ms, 시그니처 회신 약 5 s(2017, 1건)[1차 블로그]. https://www.microsoft.com/security/blog/2017/07/18/windows-defender-antivirus-cloud-protection-service-advanced-real-time-defense-against-never-before-seen-malware
- Smart App Control(Windows 11)은 서명이 없고 평판이 없는 실행 파일을 **막는다**. 지연이 아니라 차단이다. "모든 실행 파일에 적용되며 다운로드한 파일만이 아니다"[1차]. https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation
  - 이것은 비용 모델이 아니라 배포 조건(서명 필요)이다.
- App Control for Business의 ISG 옵션[1차]
  - 처음 보는 해시는 클라우드에 묻고, 결과를 `$KERNEL.SMARTLOCKER.ORIGINCLAIM` EA로 캐시한다.
  - 이 EA는 OS 볼륨에서만 신뢰된다.
  - https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/use-appcontrol-with-intelligent-security-graph
- AhnLab V3에는 파일이 존재한 일수, 사용자 수, 행위 점수로 판단하는 "평판 기반 분석"이 있다[1차]. 조회 지연은 미확인이다. https://help.ahnlab.com/cpp/1.0.2/en_us/policy_v3net90_realtime_scan.htm

### 1.2 문서 DRM과 정보유출방지(DLP)

**프로세스에 붙는 방식**

| 근거 | 내용 |
|---|---|
| Fasoo EP2704004B1 (2011) [1차] https://patents.google.com/patent/EP2704004B1/en | 기존 방식(SetWindowsHookEx, CreateRemoteThread, 레지스트리)은 실행 뒤 주입이라 서로 충돌한다고 지적한다. 제안은 대상을 suspended로 만들고 엔트리포인트에 LoadLibrary 스텁을 넣어 **대상 코드보다 먼저** 주입하는 것이다 |
| Fasoo US8468543B2 (2008) [1차] https://patents.google.com/patent/US8468543B2/en | 렌더링 앱 프로세스에 모듈을 넣고 IAT 교체나 코드 덮어쓰기로 API를 후킹하는 것이 "가장 일반적"이라고 쓴다 |
| MarkAny KR20090059694A (2007) [1차] https://patents.google.com/patent/KR20090059694A/ko | 커널 드라이버가 파일 I/O와 캡처·클립보드·인쇄를 후킹한다. 프로세스 시작을 감시하다가 "지원 가능한 프로세스"에만 manager를 주입한다. **EXE/DLL/OCX/SYS는 파일 I/O 대상에서 뺀다** |
| Samsung SDS EP2453378A2 (2010) [1차] https://patents.google.com/patent/EP2453378A2/en | DRM 목록에 있는 앱에만 엔진을 주입한다. 커널 native API 후킹 뒤 권한 확인, 복호화, 캐시를 한다 |
| 현장 관측 [일화] https://github.com/khkim-922/PAISetup/issues/32 , https://github.com/zeromq/jzmq/issues/372 | 특허와 달리 **문서 앱이 아닌 python.exe와 java.exe에도** Fasoo DLL(`f_im.dll`, `f_nxa.dll`, `f_sps.dll` 등)이 올라왔다. python.exe에는 5개였고, `f_im.dll`은 python 자신의 DLL보다 먼저 로드됐다 |
| 크래시 스택 [일화] https://github.com/mullvad/mullvad-browser/issues/597 | `f_sps`와 `f_logcore`가 `ntdll!LdrpResolveDllName` 경로에 보인다. DLL 로드 경로가 후킹된 것으로 보인다(추정) |

- 결론(추정): 사내 PC에서 git.exe, sh.exe, node.exe도 DRM 주입 DLL을 로드할 가능성이 높다. 근거는 위 일화가 특허 문구보다 최근이고 실물이라는 점이다. 사내 PC에서 `tasklist /m` 등으로 확인해야 한다.

**파일을 열 때**

- minifilter 등록[1차] https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/allocated-altitudes
  - SoftCamp `SCEfd.sys`(FSFilter Encryption 대역), `scred.sys`
  - Fasoo `f_pmf.sys`, MarkAny `maProtector.sys`, 지란지교 계열 여럿(Activity Monitor 대역)
  - 모든 파일 I/O가 이 필터들을 지난다.
- 블루문소프트 KR20160024265A[1차] https://patents.google.com/patent/KR20160024265A/ko
  - Create/Read/Write/Close마다 pre/post 콜백을 둔다.
  - Create 때 헤더로 암호화 여부를 판정해 **스트림 컨텍스트에 캐시**한다. 보안 영역은 256바이트다.
  - 허용 프로세스가 아니면 복호화하지 않는다.
- Fasoo FED 5 CC 보안목표명세[1차] https://www.commoncriteriaportal.org/files/epfiles/FED%205%20SP1_ST_1.2_en.pdf
  - 본문은 ARIA-CTR로 암호화한다. DEK는 KEK로 감싸 헤더에 넣고, 헤더에 HMAC을 붙인다. KEK는 서버가 배포한다.
  - 대상은 문서·유형·경로로 지정하고, 지원 앱은 Office, 한컴, Acrobat 등이다.
- 비등록 프로세스(git, node)가 비대상 파일을 열 때의 비용(추정): 헤더 판정과 필터 통과 비용만 든다. 크기는 미확인이다.
- 파수는 2023년에 소스코드 DRM을 내며 "속도 저하 거의 없음"을 주장했다[2차]. 2026-09 가상화 방식을 내놓을 때는 동기로 "파일마다 반복 암호화 연산의 부하"를 들었다[2차].
  - https://byline.network/2023/03/0307_04/ , https://byline.network/2026/09/2-437/
  - 파일 단위 DRM이 개발 도구에 부담을 준다는 것을 벤더가 간접적으로 인정한 셈이다. 수치는 없다.
- 벤더 내부 수치: 대규모 C++ 빌드에서 파일 단위 DRM이 기준선 대비 135%, 커널 방식 FED v6가 104%였다고 한다. 블로그 본문은 403이었다(검색 요약, 조건 미확인). https://en.fasoo.ai/?p=78479

**콘솔 프로그램과 짧게 사는 프로세스**

| 관측 | 수치 | 출처 |
|---|---|---|
| `python --version` 반복 | 평소 0.05–0.17 s. 1회는 CPU 0.28 s만 쓰고 **17분** 멈췄고 `taskkill /F`가 거부됐다 | [일화] https://github.com/khkim-922/PAISetup/issues/26 |
| 프로브 프로세스 반복 | 약 **1/240** 비율로 시작 지연 약 20.0 s(그 뒤 종료 0). 원인 에이전트(Fasoo인지 AYC/Wwc/Gn인지)는 가리지 못했다 | [일화] https://github.com/khkim-922/PAISetup/issues/74 |
| stdout 유실 | `python --version`의 stdout이 30번 중 20번 비었고 종료 코드는 0. `-c print(1)`에서는 0/25. 초기화 창에서만 생긴다 | [일화] https://github.com/khkim-922/PAISetup/issues/32 |

- 함의: 출력이 사라지는 문제는 성능이 아니라 정확성 문제다. 우리 프로젝트의 "출력이 진짜 git과 다르면 수치를 버린다" 규칙에 걸리고, 제품에서는 재시도 설계가 필요하다(추정).

**DLP와 매체제어**

- 지란지교시큐리티 KR101488196B1[1차] https://patents.google.com/patent/KR101488196B1/ko
  - 받은 파일에 입력처를 기록해 두고, 유출 시도(메일, FTP, 메신저, 매체)가 있을 때 판단한다.
  - 파일을 열 때마다 검사하는 방식이 아니다.
- 소만사 Privacy-i의 주입·후킹 방식: 미확인. 회사는 DLP와 EDR 에이전트가 각각 메모리를 쓰는 것을 문제로 들었다[2차]. https://byline.network/2019/11/19-81/
- 매체제어 일반 구조는 PnP 알림, 규칙 엔진, minifilter다[2차]. 로컬 git 작업에 프로세스당 비용이 붙는지는 미확인이다. https://static.codeproject.com/Articles/5341729/Storage-Device-Restriction-Using-a-Minifilter-Driv

### 1.3 EDR

| 항목 | 내용 | 동기 여부 | 근거 |
|---|---|---|---|
| 커널 콜백과 텔레메트리 | ESET은 "kernel callbacks, ETW, and hooking"을 쓰고, Carbon Black은 일부 탐지에 user-mode hook을 쓴다. MDE는 WdFilter 콜백과 EtwTi에 크게 기대고, CrowdStrike는 EtwTi를 구독한다. **이 논문에는 성능 수치가 없다** | — | [2차] https://www.mdpi.com/2624-800X/1/3/21 |
| 사용자 모드 후킹 | 주입 DLL이 ntdll 함수 앞부분을 바꾼다는 설명은 공격 측 글에만 있다. 제품별 주입 DLL과 경로는 공식 문서가 없다 | 프로세스당 고정비로 추정 | 미확인 |
| ETW | 이벤트는 세션 버퍼에 쓰이고, 버퍼가 차거나 FlushTimer가 지나면 내보낸다. 버퍼가 넘치면 생산자를 막지 않고 **이벤트를 버린다** | **비동기** | [1차] https://learn.microsoft.com/en-us/windows/win32/api/evntrace/ns-evntrace-event_trace_properties |
| Sysmon 1 ProcessCreate | 프로세스마다 이미지 파일 **전체 해시**를 남긴다. 캐시 여부는 문서에 없다 | 미확인 | [1차] https://learn.microsoft.com/en-us/sysinternals/downloads/sysmon |
| Sysmon 7 ImageLoad | 기본 꺼짐. 켜면 로그가 매우 많다. 서명 정보는 "성능 때문에 비동기"로 만든다 | 비동기 | [1차] 같은 문서 |
| Sysmon 11 FileCreate, 29 FileExecutableDetected | 파일 생성마다, 그리고 PE 파일 생성마다 이벤트가 난다. cargo로 exe를 만들 때마다 29가 나간다 | 비동기 | [1차] 같은 문서 |
| Sysmon 17/18 Pipe | 파이프 생성과 연결 이벤트. read/write 이벤트 종류는 없다 | — | [1차] 같은 문서 |
| 이벤트 양 | Elastic 사내 측정에서 워크스테이션당 48k events/h였고, 조정 후 12k/h였다. 짧은 프로세스 대량 실행(`ps` 월 1.53억 회)이 주원인이었다 | — | [2차] https://www.elastic.co/security-labs/how-elastic-infosec-optimizes-defend |
| 이벤트 필터와 CPU | Elastic Defend의 event filter는 "CPU 사용을 줄이지 않는다". 수집과 분석은 계속하고 전송만 줄이기 때문이다 | — | [1차] https://www.elastic.co/docs/solutions/security/manage-elastic-defend/optimize-elastic-defend |
| 자식 프로세스 체인 | 트리는 ProcessGuid로 짠다. 자식이 많을수록 행위 분석 비용이 는다는 정량 자료는 없다 | — | [1차] Sysmon, 나머지 미확인 |
| AMSI | 통합 대상은 UAC, PowerShell, WSH, JS/VBScript, Office VBA, .NET 4.8+ 어셈블리, WMI이고, Python·Perl은 지원하지 않는다. git.exe, sh.exe, node.exe, Rust 데몬은 대상이 아니다 | 호스트 안에서 동기 | [1차] https://learn.microsoft.com/en-us/windows/win32/amsi/antimalware-scan-interface-portal , https://learn.microsoft.com/defender-endpoint/amsi-on-mdav |

- 상한 사례[2차]: 이름을 밝히지 않은 상용 AV에서 minifilter가 section 생성 경로에서 `FltSendMessage`로 엔진을 기다렸다. `CreateProcess`가 611 ms(AV 끔 72 µs)였고, bash.exe 기동 체인 전체 대기는 3.6 s였다. https://shellbombs.github.io/Windows-Performance-Toolkit
- 행위 기반 제품[일화]: F-Secure DeepGuard 아래서 git 명령 하나가 약 2 s였고, Git 설치 폴더를 예외로 두자 28 ms가 됐다. https://community.f-secure.com/en/discussion/comment/121639/
- Node가 AMSI를 부른다는 근거는 없다. 부르지 않는다는 공식 문서도 찾지 못했다(미확인).

### 1.4 매체제어·자산관리·NAC 에이전트

- Genians의 "Terminate Process"와 SW 정보 수집은 "Periodic Interval (Seconds – months)"로 도는 **주기적 폴링**이다[1차].
  - https://docs.genians.com/release/en/endpoints/terminate-process.html
  - https://docs.genians.com/release/en/endpoints/software-info.html
- AhnLab EPP의 프로세스 차단 정책이 생성 콜백으로 동작하는지는 미확인이다. https://help.ahnlab.com/epp/1.0.2/en_us/apm_policy_processblock_add.htm
- 결론(추정): 이 부류가 프로세스 생성 경로에 동기 비용을 넣는다는 근거는 없다. 다만 PAISetup #74의 20 s 멈춤 원인 후보에 "Gn"이 있어 배제할 수도 없다. 모사에서는 주기적 CPU 부하로만 둔다(기본 꺼짐).

---

## 2. 비용의 성질

### 2.1 무엇에 비례하나

| 비용 | 비례 대상 | CPU인가 대기인가 | 처음 대 반복 | 근거 |
|---|---|---|---|---|
| 프로세스 생성 콜백 | 프로세스 수(건당 고정) | 부모가 대기, 엔진이 CPU | 엔진이 캐시하면 반복이 싸다(추정) | §1.1, §1.3 |
| 이미지 검사(exe·DLL) | 로드하는 이미지 수 × (캐시 적중이면 작은 고정비, 아니면 크기 비례) | 대기 + 엔진 CPU | 첫 실행이 7–11배 비쌌다 [일화] https://github.com/ThornswoodRP/Thornswood/issues/4048 ; 빌드 직후 첫 실행 10–15 s, 두 번째 2–3 s [1차] https://learn.microsoft.com/en-us/archive/blogs/calvin_hsia/visual-studio-slowdown-because-virus-threat-protection-windows-defender-antivirus-is-scanning-this-file | §1.1 |
| 서명 없는 exe의 신뢰 판정 | 새 해시 수 | 대기 | 첫 실행에만(추정). 다만 문서는 "실행할 때마다 검사"라고 써서 반복에도 남을 수 있다 | §1.1 |
| 파일 열기 검사 | 연 파일 수(적중 시 고정비) + 처음 보는 파일의 크기 | 대기 + 엔진 CPU | 적중이면 중앙값 0.24 ms [일화] | §1.1 |
| 쓰기 뒤 재검사 | 쓰고 닫은 파일 수 × 크기 | 닫는 스레드(또는 다음 여는 스레드)가 대기 | 새로 쓴 파일은 언제나 "처음 보는 파일" | §1.1 |
| 동시 요청 | 엔진 작업자 수를 넘는 몫이 줄을 선다 | 대기 | — | §1.1 작업자 |
| DRM 주입 | 프로세스 수 × 주입 DLL 수(3–5) | 프로세스 안 CPU, 정책 질의 대기 | 매번(DLL 초기화는 캐시되지 않는다, 추정) | §1.2 |
| DRM 파일 판정 | 연 파일 수(헤더 판정) | 요청 스레드 | 스트림 컨텍스트에 캐시(열린 동안) | §1.2 |
| EDR 텔레메트리 | 이벤트 수(프로세스, 이미지, 파일 생성, 파이프) | 다른 프로세스의 CPU | 매번 | §1.3 |
| 꼬리 멈춤 | 프로세스 수 × 드문 확률 | 대기 | 무작위 | §1.2 |

### 2.2 공개 실측 (조건과 함께)

**파일 단위**

| 측정 | 값 | 조건 | 출처 |
|---|---|---|---|
| tar 풀기 119,954 파일(852 MB) | Defender 켬 28m38s / 폴더 예외 3m14s / 실시간 보호 끔 1m29s / WSL2 15s | Win10 19041, Surface Book 1, 2020 | [1차] https://github.com/microsoft/Windows-Dev-Performance/issues/27 |
| ↳ 파일당 | 켬 14.3 ms, 예외 1.62 ms, 끔 0.74 ms, WSL2 0.125 ms → **동기 검사 몫 ≈ 13.6 ms/파일**, 예외 판정 잔여 ≈ 0.9 ms/파일 | 평균 7 KB 파일, 쓰기 포함 | 도출 |
| git checkout 539,180 파일 | Windows 1.75 ms/파일, Linux 41 µs/파일, Dev Drive 약 0.33 ms/파일 | Win10 18363, git 2.31.1. Defender 원인은 미확정 | [1차] https://github.com/microsoft/Windows-Dev-Performance/issues/87 , 도출 |
| 파일 77개 닫기 | 3.5 s → 예외 뒤 60 ms. 즉 45 ms → 0.8 ms/파일 | 2013, WPA 분석 | [1차 개인 블로그] https://weblogs.asp.net/george_v_reilly/turn-off-windows-defender-on-your-builds , 도출 |
| 이미 아는 파일 건너뛰기 | 80 s 동안 18,654건 중 18,619건 skip. 중앙값 0.24 ms, 최대 17.9 ms | Defender 성능 분석기 | [일화] https://github.com/alexander-shamray/blueprint-harness/issues/408 |
| 대량 OnOpen | 56,202건, 중앙값 7.7 ms, 최대 1.69 s | 동기화 클라이언트 | [일화] https://github.com/nextcloud/desktop/issues/10580 |
| 쓰기 뒤 첫 열기 | 서명 없는 DLL 하나 20–30 ms | 성능 분석기 | [일화] https://github.com/velopack/velopack/issues/1129 |
| 연산별 지연 | AVG의 DLL CREATE 평균 94.43 ms. READ는 AV 쪽이 더 빠름(2.85 대 33.87 ms). WRITE는 모두 3 ms 미만, CLEANUP은 차이 거의 없음 | Win7 SP1, i7-860, HDD, AV 5종(2015년 무렵), 1 KB–10 MB 파일 20개씩 | [2차] https://www.jucs.org/jucs_25_9/precise_performance_characterization_of/jucs_25_09_1089_1108_alsaleh.pdf |
| `CloseHandle()` | 1–10+ ms (다른 I/O는 수십 µs) | Mercurial·rustup 작업 중 관측 | [2차] https://gregoryszorc.com/blog/2021/04/06/surprisingly-slow/ |

**프로세스 단위**

| 측정 | 값 | 조건 | 출처 |
|---|---|---|---|
| CreateProcess 회귀 | 약 11 ms. 모든 것을 제외 폴더에 둬도 0이 아님 | ninja, 2019 | [1차] https://github.com/ninja-build/ninja/issues/1638 |
| gomacc.exe 실행 | 250 ms (정상 4–5 ms) | Defender, 2018 | [1차] https://groups.google.com/a/chromium.org/g/chromium-dev/c/PA08hu52-v8 |
| 프로세스 시작 한 번의 Defender CPU | 약 4.5 ms(`git --version`, `cmd /c exit`, `node -e 0`이 4.3–4.8 ms로 비슷). 벽시계가 아니라 MsMpEng CPU다 | 성능 분석기 | [일화] https://github.com/ThornswoodRP/Thornswood/issues/3835 |
| 새 서명 없는 exe 한 번 열기 | 655–673 ms. GOCACHE 산출물은 약 9 ms | Go `*.test.exe` | [일화] https://github.com/CtrlCarlitos/dotfiles/pull/468 |
| TrustCheck | 처음 실행한 exe 하나에 6.4 s | 성능 분석기 | [일화] https://github.com/GUYI-AI/gugu/pull/3469 |
| 상한 사례 | CreateProcess 611 ms (끔 72 µs) | 이름 없는 AV, WPT | [2차] https://shellbombs.github.io/Windows-Performance-Toolkit |
| 행위 기반 | git 1회 약 2 s → 예외 뒤 28 ms | F-Secure DeepGuard | [일화] 위 §1.3 |
| 포화 | 분당 git 500개, `rev-parse` 평균 10.6 s (유휴 약 10 ms) | 회사 노트북, 이름 없는 endpoint agent | [1차 포럼] https://forum.cursor.com/t/multi-root-workspace-agent-branch-tracker-and-per-file-git-root-lookups-spawn-500-git-processes-minute/171642 |
| 일반 경험칙 | "새 프로세스는 10–30 ms를 잡아라" | Windows 일반 | [2차] Szorc(위) |

**처리량(MB/s)**: 공개 수치를 찾지 못했다(미확인). §5.8의 값은 모두 추정이고, §6에서 회귀로 구한다.

### 2.3 러너 실측 다시 읽기 (`.scratch/bench-run1/results-windows-latest/`)

조건: `windows-latest`(Server 2025). Defender는 실시간 보호만 다시 켜고 `C:\`·`D:\` 예외를 지웠다. 행동 감시, IOAV, 클라우드는 이미지 기본값대로 꺼져 있다(§6.1). 시나리오마다 5회 실행했다. a0는 `mingw64\bin\git.exe`를 직접 부르고, a0w는 `cmd\git.exe` 래퍼를 거친다.

| 시나리오 (a0) | 기본 실행별 ms | Defender 켬 실행별 ms | 중앙값 차 |
|---|---|---|---|
| status | 128, 106, 106, 106, 103 | 114, 113, 111, 123, 117 | +8 |
| rev-parse | 40, 39, 44, 40, 44 | 54, 64, 59, 58, 55 | +18 |
| log | 42, 42, 44, 41, 41 | 69, 71, 45, 68, 65 | +26 |
| diff | 103, 111, 101, 107, 110 | 116, 110, 115, 113, 115 | +8 |
| submodule (프로세스 50개) | 839, 792, 796, 767, 729 | **1742**, 865, 829, 832, 817 | 첫 회 +903, 중앙값 +40 |

읽을 수 있는 것은 셋이다.
- **첫 실행 비용이 뚜렷하다.** submodule 첫 회의 +903 ms는 처음 보는 이미지(sh.exe, sed.exe, basename.exe, MSYS DLL 등)의 검사로 보인다(추정).
  - a0w의 submodule 첫 회는 870 ms(기본 780 ms)로 덜 늘었다. a0가 먼저 돌아 캐시를 데웠기 때문이다(추정). 이것은 캐시가 변형 사이에서도 이어진다는 정황이다.
- **반복 실행에서는 프로세스 수에 비례하지 않는다.** 프로세스 50개인 submodule이 +40 ms(프로세스당 약 0.8 ms)인데, 프로세스 1개인 rev-parse와 log는 +18~26 ms다.
- **후보 해석**
  - (가) 하네스 탓(유력, 추정). `gitd-bench`는 Windows에서 실행마다 `GIT_TRACE2_EVENT` 로그 파일을 비우고(`fs::write(&self.log, [])`), git이 그 파일에 쓰고 닫는다(`crates/gitd-bench/src/main.rs`의 `measure`). 쓰기 뒤 닫기 검사(§1.1)가 측정 구간 안에 들어간다. tar 사례의 13.6 ms/파일(쓰기 포함)과 크기가 맞는다. 다만 status와 diff의 증가가 +8 ms로 작은 것은 이 가설만으로 설명되지 않는다.
  - (나) 프로세스당 동기 고정비. 이 경우 submodule 반복 결과와 맞지 않는다.
  - (다) 표본 5개의 잡음.
  - §6.3의 실험 E1이 이를 가린다.
- 결론: 러너 수치를 "Defender = 프로세스당 +18 ms"로 읽으면 안 된다. v1의 투영(`프로세스 수 × 추가 지연`)도 이 수치로 보정하면 틀린다.

---

## 3. git 작업에 닿는 지점

열 이름은 줄였다. AV열기 = 백신 열기 검사(캐시 적중이면 작음), AV이미지 = 실행 이미지 검사, AV닫기 = 쓰기 뒤 닫기 재검사, DRM = 주입 DLL 초기화와 파일 헤더 판정, EDR = 비동기 텔레메트리 CPU, 대기열 = 작업자 수 초과 시 줄서기.

| git·시제품 동작 | AV 생성 콜백 | AV이미지 | AV열기 | AV닫기 | DRM | EDR | 대기열 | 비고 |
|---|---|---|---|---|---|---|---|---|
| `cmd\git.exe` 래퍼 → `mingw64\bin\git.exe` | 2회 | 2 exe + DLL(git.exe는 user32 지연 로드 뒤 약 17개, 래퍼는 약 6개면 충분 [1차] https://github.com/git-for-windows/git/pull/6512 , https://github.com/git-for-windows/MINGW-packages/pull/230) | — | — | 주입 2회 | 프로세스·이미지 이벤트 | 동시 호출 시 | 서명된 Program Files 설치라 반복은 적중(추정) |
| 훅·`git submodule`의 `sh.exe`, `sed.exe` 등 | 러너 실측 50개/호출 | MSYS DLL 포함 | — | — | ×50 | ×50 | 동시 호출 시 | 첫 실행 +903 ms(§2.3) |
| index, `HEAD`, refs, config 읽기 | — | — | 파일마다. 적중 0.24 ms 중앙값 [일화] | — | 헤더 판정(비대상) | — | — | index 크기가 크면 첫 검사가 커짐(크기 비례, 추정) |
| pack·`.idx` 읽기(mmap) | — | (데이터 매핑은 실행 매핑이 아님) | 첫 열기에만 크게, 이후 적중 | — | 헤더 판정 | — | — | 압축 파일 검사(`DisableArchiveScanning`)가 `.pack`에 걸리는지는 미확인 |
| `index.lock` 쓰기 → rename `index` | — | — | 새 파일 열기 | **있음**(새로 쓴 파일) | 헤더 판정 | 파일 생성 이벤트 | — | rename 자체 검사는 근거 없음. 신원(FileId)이 유지되면 rename 뒤 첫 열기는 적중(추정) |
| loose object 생성(commit, add, stash) | — | — | 새 파일 | **객체마다** | 헤더 판정 | 이벤트 | 많으면 줄섬 | 확장자 없는 git 객체 검사에 1.70 s를 쓴 기록 [일화] blueprint-harness#408 |
| 수만 개 파일 속성 조회(`status`) | — | — | 속성만 여는 경로는 검사 없음 [일화] velopack#1129 | — | 필터 통과 비용(미확인) | — | — | Git for Windows `core.fscache`는 디렉터리 일괄 열거로 바꾼다(R4 §2.4) |
| 작업 트리 파일 내용 읽기(`diff`, `add`) | — | — | 파일마다, 처음엔 크기 비례 | — | DRM 대상 확장자면 복호화(허용 프로세스만) | — | — | 문서 확장자 파일이 저장소에 있으면 DRM 비용이 커짐(추정) |
| 데몬 상주(gitd) | **1회** | 1회 | 여는 파일마다(대개 적중) | 쓰는 파일마다 | 주입 1회 | 시작 이벤트 1회 | — | 상주가 줄이는 것은 생성·이미지·주입이다. 열기 검사는 줄지 않는다 [1차 근거 조합] |
| named pipe 생성·연결(Node → gitd) | — | — | `IRP_MJ_CREATE_NAMED_PIPE`는 create와 "much the same" [1차] https://learn.microsoft.com/windows-hardware/drivers/ifs/irp-mj-create-named-pipe | — | — | Sysmon 17/18 | — | 메시지 read/write를 검사한다는 근거 없음(추정: 메시지당 ≈0). 파이프 이름은 고정 접두어로 문서화해 보안팀 허용 목록에 넣기 쉽게 한다 [2차] https://www.splunk.com/en_us/blog/security/named-pipe-threats.html |
| 새로 빌드한 서명 없는 `gitd.exe`, `gitc.exe` | 있음 | **첫 실행 큼**(655 ms~수 s, 일화). 문서상 서명 없으면 실행마다 검사 | 링커가 쓴 뒤 닫기 검사 | 빌드 때 | 주입 | Sysmon 29 | — | SAC가 켜진 PC에서는 지연이 아니라 차단된다. 배포에는 서명과 쓰기 보호 경로 설치가 필요하다 |
| Node(Electron)에서 `child_process.spawn('git')` | 부모(node) 스레드에서 대기 | git 이미지 | — | — | 주입 | 이벤트 | 동시 호출이 많으면 | Cursor 사례: 분당 500개에서 포화 |

---

## 4. 개발 도구와의 충돌 사례와 완화책

### 4.1 사례

§2.2의 표에 더해 다음이 있다.

| 도구·작업 | 측정 | 조건 | 출처 |
|---|---|---|---|
| cargo 전체 재빌드 | 예외 없음 143 s / 폴더 예외 92 s / toolchain 직접 경로 84 s / 둘 다 83 s. 서명은 효과 없었다고 함 | 2018 | [1차] https://github.com/rust-lang/cargo/issues/5028 |
| Chromium 빌드 | 약 30분 → 90분 이상 | Defender, 2018 | [1차] https://groups.google.com/a/chromium.org/g/chromium-dev/c/PA08hu52-v8 |
| Go 빌더 tarball 해제(7,908 파일) | 약 56 s → Defender 제거 뒤 6.8 s | Server 2016, CI VM | [1차] https://github.com/golang/go/issues/26055 |
| IDE 콜드 스타트 | JetBrains IDE 10–40 s, MS IDE 1 s 미만, CLI 에이전트 2 s 미만. 사용자 경로 설치가 불리 | 매번 재부팅한 콜드 스타트, 10회 | [1차] JetBrains(§1.1) |
| yarn install | 900 s → 180 s(실시간 보호 끔. 정책상 권장 아님, 수치만) | 2019 | [일화] https://travis-ci.community/t/yarn-network-troubles/333/7 |
| pnpm install | 5분 이상 → 스토어 예외로 수 초 | pnpm 문서에 반영 | [일화] https://github.com/pnpm/pnpm.io/pull/684 |
| pnpm install(국내) | Windows 14분, npm 108 s, Mac 11 s. 원인 미확인 | 2025 | [일화] https://velog.io/@jihyeonjeong11/Windows-pnpm이-너무-느리다 |
| Dev Drive | 평균 약 25%(빌드·클론·복사·복원), Maven 2분 남짓 → 45 s | MS | [1차] https://devblogs.microsoft.com/visualstudio/devdrive/ , https://devblogs.microsoft.com/java/speed-up-your-java-development-on-windows-with-microsoft-dev-drive/ |

반례도 있다.
- Defender를 꺼도 Rust 빌드가 그대로였다는 보고. https://users.rust-lang.org/t/extremely-slow-windows-compile-times/60688
- 예외를 둬도 효과가 작았다는 Mozilla 1441918. 이것은 보안 제품 말고도 Windows 파일 시스템 자체의 비용이 크다는 뜻이다(#87의 Linux 대비 43배 참조).

**국내 자료**: OKKY, 클리앙, GeekNews, tistory, 네이버에서 "보안프로그램·DRM·V3 때문에 git·npm·빌드가 느리다"는 글 가운데 전후 수치가 있는 것은 찾지 못했다(미확인).

### 4.2 승인된 완화책 (출처에 있는 것만)

1. **Dev Drive와 Defender 성능 모드**: 비동기 검사다. Microsoft는 폴더 예외보다 보호가 "significantly better"하다고 쓴다.
   - 조건: Windows 11, Defender가 주 백신, 실시간 보호 켬.
   - 관리: Intune `PerformanceModeStatus`, 그룹 정책, `Set-MpPreference -PerformanceModeStatus Enabled`.
   - 다른 회사 백신에는 성능 모드가 없다. 그 대신 관리자가 Dev Drive의 필터 허용 목록(`fsutil devdrv setfiltersallowed`, 그룹 정책)을 정한다. DRM·DLP 필터를 붙일지는 IT의 보안 정책 결정이다.
   - 출처[1차]: https://learn.microsoft.com/en-us/windows/dev-drive/ , performance-mode 문서(위)
2. **Defender 예외의 의미**[1차] https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-antivirus-exclusions-overview
   - 프로세스 예외는 그 프로세스가 *여는 파일*만 뺀다. 실행 파일 자체는 경로 예외를 따로 둬야 한다.
   - 예외를 둬도 해당 여부를 가리는 "minimal evaluation"은 남는다(tar 사례의 0.9 ms/파일과 맞음).
   - **Contextual exclusion**(`경로\:{Process:"…",ScanTrigger:OnAccess}`)으로 "git.exe가 저장소를 열 때만"처럼 좁게 정할 수 있다. 플랫폼 4.18.2205.7 이상.
   - Microsoft는 예외를 아껴 쓰라고 권한다.
3. **배포 쪽**[1차]
   - 서명한다.
   - 관리자 권한으로 쓰기 보호 경로(Program Files)에 설치한다.
   - 압축 파일 배포보다 서명된 설치본이 낫다(Microsoft의 Rich Turner, WDP #27).
   - 우리 시제품에 바로 해당한다.
4. **도구별 공식 안내**
   - Chromium 빌드 문서: src와 빌드 폴더 예외, "Defender가 프로세스 시작을 늦추는 것이 흔한 원인". https://chromium.googlesource.com/chromium/src/+/main/docs/windows_build_instructions.md
   - pnpm: 스토어 예외.
   - nextest: Dev Drive 또는 예외. https://nexte.st/docs/installation/windows/
5. **AhnLab V3 Net 관리 콘솔**: 폴더·파일·확장자 예외를 최대 50개 둘 수 있다. exe·dll·ocx 확장자 예외는 안 되고, 프로세스 예외는 그 페이지에 없다[1차]. https://help.ahnlab.com/cpp/1.0.2/en_us/policy_v3net90_scan_exception.htm
6. **국내 DRM**: "개발자 예외"나 "프로세스 예외 등록"을 명시한 공개 벤더 문서는 찾지 못했다(미확인). 특허에 "허용 프로세스" 정책 항목이 있으니 기능은 있다.
7. **진단**
   - Defender 성능 분석기(§6).
   - JetBrains defender_performance_tool. https://github.com/JetBrains/defender_performance_tool
   - 제품과 무관하게 쓸 수 있는 것: `fltmc filters`, xperf minifilter 지연(R4).

---

## 5. 모사 모델 명세 (v2)

이 절만 보고 모사기 v2를 만들 수 있게 쓴다. 값과 근거는 §5.8, 검증 시험은 §5.12에 있다.

### 5.1 목표, 그리고 v1과 달라지는 점

| | v1 (`crates/spawn-tax` 지금) | v2 |
|---|---|---|
| 프로세스 비용 | `.init_array`에서 상수 sleep | 생성 시 에이전트에 동기 요청. 이미지마다 캐시를 조회하고, 처음 보는 이미지는 실제로 읽고 해시. 주입 모듈 초기화를 프로세스 안에서 실제로 수행 |
| 파일 열기 | `open*`마다 상수 sleep | 정규 파일을 열면 에이전트에 동기 요청. 캐시 적중이면 작은 고정비, 아니면 내용을 읽고 해시 |
| 쓰기 | 없음 | 쓰기 권한 fd를 닫을 때 재검사(동기, 스위치) |
| 동시성 | sleep은 무한 병렬 | 에이전트 작업자 N개와 FIFO 대기열. 넘치는 요청은 줄 선다 |
| CPU | 쓰지 않음(sleep) | 검사·텔레메트리가 실제 CPU를 써서 측정 대상과 경쟁 |
| 처음 대 반복 | 구분 없음 | 캐시로 자연히 갈림. 보고서에 첫 실행과 반복을 따로 싣는다 |
| 가로채는 함수 | `open`, `open64`, `openat`, `openat64`, `__open*_2` | 여기에 `fopen`·`fopen64`, `close`, `creat`·`creat64`, `connect`(AF_UNIX), `dlopen`, stat 계열(셈만)을 더하고 `LD_AUDIT` `la_objopen`도 쓴다 |

sleep을 쓰는 곳은 셋뿐이다. 네트워크 대기를 흉내 내는 평판 조회(`reputation_ms`), 꼬리 멈춤 오버레이(F), 그리고 v1 호환 모드다. 나머지 비용은 모두 실제 IPC, 실제 읽기, 실제 CPU 사용으로 만든다.

### 5.2 구성

```
측정 대상 프로세스 (git, sh, node, gitd …)                검사 에이전트 (별도 프로세스, 1개)
┌──────────────────────────────────────────┐             ┌─────────────────────────────────────┐
│ libspawn_tax.so (LD_PRELOAD 인스턴스)      │  SEQPACKET  │ 수신: 연결마다 읽기 → 대기열(FIFO)    │
│  - .init_array: PROC_START, 주입 모듈 비용 │ ──요청──▶   │ 작업자 N개: 캐시 조회 / 읽기+해시 /    │
│  - open*/fopen*/close/connect/dlopen 훅   │ ◀──응답──   │   고정 CPU / 평판 대기                 │
│ libspawn_tax.so (LD_AUDIT 인스턴스)        │             │ 텔레메트리 스레드: 비동기 CPU 사용      │
│  - la_objopen: IMAGE                      │             │ 캐시: (dev,ino) → (size,mtime,세대)    │
└──────────────────────────────────────────┘             │ 기록: 요청마다 JSONL 한 줄             │
                                                         └─────────────────────────────────────┘
```

- **crate 경계**
  - shim은 지금의 `crates/spawn-tax`를 넓힌다. Linux 전용이고 `unsafe`는 이 crate의 `[lints]` 안에서만 쓴다.
  - 에이전트는 새 crate `crates/spawn-tax-agent`(바이너리)로 둔다. `unsafe`는 쓰지 않는다(아래 IPC 설계가 fd 전달을 피하는 이유).
  - 요청·응답 형식과 프로파일 해석, 비용 함수 같은 순수 로직은 에이전트 crate의 lib 모듈에 두고 단위 시험으로 덮는다.
  - 이 규약은 gitd 전송 규약(`docs/PROTOCOL.md`)과 무관한 벤치 내부 규약이다. 원본 문서는 `crates/spawn-tax/README.md`에 두고 버전 번호를 함께 바꾼다.
- **띄우는 순서**: 하네스(`gitd-bench`)가 한다.
  1. 에이전트를 띄운다. 환경에서 `LD_PRELOAD`와 `LD_AUDIT`를 지운 상태로 띄운다.
  2. 에이전트가 socket을 `listen`한 뒤 stdout에 `ready <경로>` 한 줄을 쓰면, 하네스는 그것을 기다린다.
  3. 측정 대상의 환경에 `LD_PRELOAD`, `LD_AUDIT`, `SPAWN_TAX_AGENT=<socket 경로>`를 넣는다.
  4. 시나리오가 끝나면 에이전트에 `FLUSH`를 보내 기록을 닫는다.
  5. 프로파일이 바뀌면 에이전트를 새로 띄운다. 데몬(gitd)도 같은 환경에서 새로 띄운다(DESIGN의 "지연 단계마다 데몬을 새로 띄운다"와 같다).
- **자기 제외**: 에이전트는 시작할 때 자기 환경의 `LD_PRELOAD`와 `LD_AUDIT`를 확인하고, 있으면 실패로 끝낸다. 자기 검사 재귀와 교착을 막기 위해서다. WDK 예제가 스캐너 자신의 open을 `PreCreate`에서 통과시키는 것과 같은 뜻이다.

### 5.3 가로챌 지점

모두 **자식 쪽**에서 가로챈다. 이 머신(glibc 2.43)에서 확인한 사실은 다음과 같다.

- `posix_spawn`은 내부 `execve`를 PLT로 부르지 않는다. Rust `std::process::Command`는 `posix_spawnp`를 쓴다(`nm -D`로 확인).
- 따라서 부모 쪽 `execve` 훅은 exec를 놓친다. 새 이미지의 `.init_array`와 `la_objopen`이 확실한 지점이다.
- Windows에서는 생성 콜백이 부모 스레드에서 돌지만, 호출자가 "띄우고 끝날 때까지 기다리는" 시간은 같다. 차이는 §5.11에 적는다.

측정 대상의 실제 import(`nm -D --undefined-only`, 2026-12-10, 이 머신):

| 바이너리 | 파일 관련 import |
|---|---|
| `/usr/bin/git` 2.56.0 | `open64`, `__open64_2`, `fopen64`, `opendir`, `stat64`, `lstat64`, `fstat64`, `rename`, `unlink`, `link`, `close`, `execve`, `execvp`, `fork`, `socket`, `connect`, `mmap64`, `pread64`, `fsync`, `ftruncate64` |
| node 26.14.0 | `open`, `open64`, `openat`, `openat64`, `rename`, `close`, `execve`, `execvp`, `fork`, `statx`(weak) |
| Rust 바이너리(`gitd-bench`) | `open`, `open64`, `openat64`, `stat64`, `lstat64`, `fstat64`, `statx`(weak), `close`, `posix_spawnp`, `execvp`, `fork`, `syscall` |

**지점별 명세**

| # | 지점 | 가로채는 방법 | 무엇을 보내나 | 언제 보내나·조건 | 대응하는 Windows 동작 |
|---|---|---|---|---|---|
| H1 | 프로세스 시작 | `LD_AUDIT` 인스턴스의 첫 `la_objopen`(주 프로그램). `LD_AUDIT`가 없으면 `LD_PRELOAD` 인스턴스의 `.init_array`가 대신한다 | `PROC_START{pid, ppid, exe 경로(/proc/self/exe), exe 신원}` | 프로세스마다 1회. 응답이 올 때까지 막힌다 | 생성 콜백(부모 문맥, 동기)과 Defender의 생성 시점 검사 |
| H2 | 이미지 로드 | `la_objopen`. dlopen으로 나중에 올라오는 것도 같은 경로로 잡힌다. 폴백은 `.init_array`에서 `dl_iterate_phdr`로 시작 시점 목록을 보내고, `dlopen` 훅으로 나중 것을 잡는다 | `IMAGE{경로, 신원}`. vdso처럼 파일이 없는 객체는 뺀다 | 객체마다 1회, 동기 | section 생성 검사, 이미지 로드 콜백 |
| H3 | 파일 열기 | `open`, `open64`, `openat`, `openat64`, `__open_2`, `__open64_2`, `__openat_2`, `__openat64_2`, `creat`, `creat64`, `fopen`, `fopen64` (`fopen`은 실제 호출 뒤 `fileno`로 fd를 얻음) | `OPEN{fd, flags, 신원}` | **진짜 열기를 먼저 하고**, 성공했으며 `fstat`이 정규 파일일 때만 보낸다. 그 뒤 응답을 받고 나서 fd를 돌려준다. `O_PATH`, 디렉터리, 실패한 열기는 보내지 않고 센다. 쓰기 의도(`O_WRONLY`, `O_RDWR`, `O_CREAT`, `O_TRUNC`, `fopen`의 w·a·+)면 fd 표에 표시한다 | `IRP_MJ_CREATE` 사전·사후 검사. 속성만 여는 것은 검사하지 않음 [일화] |
| H4 | 닫기 | `close` | 표시된 fd면 `CLOSE_WRITTEN{fd, 신원}` | 진짜 `close` **전에** 보낸다. 에이전트가 `/proc/<pid>/fd/<fd>`로 같은 파일을 읽을 수 있어야 하기 때문이다. `write_scan=on_close`면 응답을 기다리고, `on_next_open`이면 무효화 통지만 보내고 기다리지 않는다. `fclose`는 내부 `close`가 PLT를 타지 않을 수 있으므로 `fclose`도 훅해 `fileno`로 처리한다 | `IRP_MJ_CLEANUP` 재검사 |
| H5 | rename·unlink·link | `rename`, `renameat`, `renameat2`, `unlink`, `unlinkat`, `link` | 보내지 않음(셈만) | 캐시 키가 신원(dev, ino)이므로 rename은 캐시를 깨지 않는다 | 근거 없음(미확인)이라 비용 0. 스위치 `rename_us`(기본 0) |
| H6 | 속성 조회 | `stat`, `stat64`, `lstat`, `lstat64`, `fstat`, `fstat64`, `fstatat`, `fstatat64`, `statx`, 구형 `__xstat` 계열 | 보내지 않음(셈만) | 프로세스 안에서 `stat_us` CPU 사용(기본 0) | `FILE_READ_ATTRIBUTES`만 여는 것은 검사 없음 [일화] |
| H7 | 로컬 IPC 연결 | `connect`(AF_UNIX 경로 socket만) | `PIPE{경로}` | 연결마다 1회, 동기. 메시지 read/write는 가로채지 않는다 | `IRP_MJ_CREATE_NAMED_PIPE`, Sysmon 18 |
| H8 | 프로세스 종료 | `.fini_array`(정상 종료만) | `BYE{셈 값들}` | 기다리지 않음. 응답 없음 | — |

**신원**: `(st_dev, st_ino, st_size, st_mtime 나노초)`. Windows의 (volume GUID, FileId) + 변경 표지에 대응한다[1차 MS 지침]. ctime은 넣지 않는다. Linux에서는 rename이 ctime을 바꿀 수 있어 `index.lock` → `index` 뒤 첫 열기가 불필요하게 캐시를 놓치기 때문이다.

**shim 내부 규칙**
- shim 자신이 쓰는 socket·read·write·open은 모두 `libc::syscall`로 직접 부른다. 자기 훅을 다시 타지 않게 하기 위해서다(지금 로그 열기가 `SYS_openat`을 쓰는 것과 같은 방식).
- errno는 훅에 들어올 때 저장하고, 진짜 호출의 errno를 그대로 돌려준다.
- 연결은 **스레드마다** 하나(thread-local)다. 필요할 때 처음 만든다.
  - node의 libuv 작업자처럼 한 프로세스 안에서 동시에 일어나는 열기가, Windows처럼 서로 막지 않고 엔진 대기열에서 만나게 하려는 것이다.
  - 연결할 때 pid를 기록한다. `fork`만 하고 exec하지 않은 자식은 pid가 다르면 다시 연결한다.
- 응답에는 `queue_wait_us`, `service_us`, `hit`가 실려 온다. shim은 이것을 프로세스별로 합쳐 둔다.

### 5.4 IPC 규약 (요청·응답)

- 전송: `AF_UNIX`, `SOCK_SEQPACKET`. 메시지 경계가 보존되므로 길이 접두어가 필요 없다. socket 경로는 하네스가 정한 임시 디렉터리 아래에 둔다.
- 피어 pid는 에이전트가 `SO_PEERCRED`로 얻는다. connect 시점의 pid, uid, gid를 돌려준다[1차]. https://man7.org/linux/man-pages/man7/unix.7.html
- **fd 전달 대신 `/proc/<pid>/fd/<fd>`**: 요청한 스레드가 응답을 기다리는 동안에는 fd가 열려 있다. 에이전트(같은 uid)는 이 경로를 `std::fs::File::open`으로 다시 열어 같은 파일을 읽는다.
  - `SCM_RIGHTS`를 쓰지 않으므로 에이전트 쪽에 `unsafe`나 추가 의존성이 필요 없다.
  - 다시 연 파일의 `fstat` 신원이 요청의 신원과 다르면 `mismatch`로 기록하고 검사는 건너뛴다.
  - 이미지(H2)는 경로로 연다.
- 요청 및 응답의 바이트 배치와 버전은 [shim README의 v2 IPC 규약](../../crates/spawn-tax/README.md#v2-검사-에이전트-ipc-버전-1)을 따른다. 접근 차단은 모사하지 않는다.
- **에이전트가 없거나 죽었을 때**: shim은 *fail-open*으로 동작한다. 비용 없이 진행하고, 프로세스별 `agent_unavailable` 셈을 올리고, 로그에 한 번만 적는다.
  - 하네스는 이 셈이 0이 아닌 실행을 **무효**로 표시한다. 멈추지 않고 결과를 버리는 쪽을 택했는데, Windows에서 `FltSendMessage`에 timeout을 주는 제품도 있으므로 모사가 멈출 이유는 없다(추정).
- **스레드 모델**(에이전트)
  - 수신 스레드 1개가 `epoll`로 모든 연결을 읽어 요청을 전역 FIFO 대기열에 넣는다.
  - 작업자 N개가 꺼내 처리하고, 해당 연결에 응답을 쓴다.
  - `queue_wait_us`는 대기열에 넣은 시각부터 작업자가 꺼낸 시각까지다. `service_us`는 처리 시간이다.

### 5.5 검사 에이전트의 동작

작업자가 요청 하나를 처리하는 절차는 다음과 같다. 모든 "CPU 사용"은 sleep이 아니라 실제 연산이다. 고정 반복 해시 루프를 쓰고, 시작할 때 1 ms당 반복 수를 보정해 둔다.

```
handle(req):
  burn(req_fixed_us)                                   # 필터→서비스 왕복, 정책 평가
  match req.kind:
    PROC_START: burn(proc_sync_us); telemetry(proc_event_cpu_us); maybe_stall()   # F 오버레이
    IMAGE | OPEN | CLOSE_WRITTEN:
      if kind == CLOSE_WRITTEN: cache.invalidate(id); if write_scan == on_next_open: return
      if kind == OPEN and async_scan(path): enqueue_background(scan(req)); return  # P3
      if cache.hit(id, generation): return hit
      scan(req)
    PIPE: burn(pipe_us); telemetry(pipe_event_cpu_us)
    HELLO_POLICY: burn(policy_us)

scan(req):
  n = min(size, scan_max_bytes)
  read n bytes (pread, 64 KiB 단위) and hash (SHA-256)  # 실제 디스크·페이지 캐시 읽기
  burn(max(0, n / scan_mbps − 실제 걸린 시간))          # 목표 처리량까지 CPU로 맞춤
  burn(kind ∈ {IMAGE, PROC_START exe} ? image_fixed_us : scan_fixed_us)
  if kind ∈ {IMAGE, PROC_START} and not trusted(path): sleep(untrusted_image_ms) once per id   # TrustCheck
  cache.insert(id, generation)
  telemetry(file_event_cpu_us)  if kind == CLOSE_WRITTEN
```

- **캐시**
  - 키는 `(dev, ino)`, 값은 `(size, mtime_ns, generation)`이다. size와 mtime이 모두 같고 세대가 현재와 같을 때만 적중이다.
  - 무효화 조건은 다섯이다. (1) `CLOSE_WRITTEN`, (2) size·mtime 불일치(바깥에서 바뀜, 다시 빌드), (3) `BUMP_GENERATION`(시그니처 갱신. ESET·MS 지침[1차]), (4) LRU 용량 `cache_entries` 초과, (5) 에이전트 재시작(재부팅). SEP처럼 재부팅 뒤에도 유지하는 제품이 있지만 기본은 비운다.
  - 근거: §1.1 캐시 표.
- **신뢰(서명 상당)**: `trusted(path)`는 파일과 모든 상위 디렉터리가 root 소유이고 group·other 쓰기 권한이 없을 때 참이다.
  - "서명되고 쓰기 보호 경로에 설치된 바이너리"(Program Files의 git)를 흉내 낸다. 근거는 JetBrains와 Dev Drive 문서[1차], 서명 없는 바이너리 검사 문장[1차]이다.
  - `target/release/gitd`처럼 사용자가 빌드한 것은 신뢰하지 않는다.
  - `untrusted_exec_policy`
    - `cached`(기본): 신뢰 판정을 신원당 1회만 한다.
    - `every_launch`: Defender 문서 문장을 글자 그대로 따라 실행할 때마다 `image_fixed_us`를 낸다.
    - 어느 쪽이 맞는지는 §6.3의 E3로 정한다.
- **쓰기 뒤 재검사(`write_scan`)**: `on_close`(동기, 기본), `on_next_open`(닫을 때는 무효화만 하고 다음 열기에서 놓침), `off` 중 하나다. 근거가 갈리므로(§1.1) 스위치로 두고 §6.3의 E4로 정한다.
- **비동기 검사(`async_prefix`)**: 경로가 이 접두어 아래에 있는 `OPEN`은 `req_fixed_us`만 낸 뒤 바로 응답한다. 검사는 같은 작업자 대기열 뒤에 넣는다. CPU는 여전히 쓰고 캐시도 채운다. Dev Drive 성능 모드의 "Open now, scan later"에 대응한다[1차]. 이미지(H1, H2)는 비동기 대상이 아니다. 도구는 C:에 두라는 Dev Drive 권고에 대응한다.
- **텔레메트리(EDR)**: 이벤트마다 정해진 CPU를 쓰는 별도 스레드 `telemetry_threads`개(기본 1)를 둔다. 요청 스레드에 대한 응답은 텔레메트리 처리 전에 보낸다(비동기[1차 ETW]). 대기열이 `telemetry_queue_max`를 넘으면 이벤트를 버리고 센다(ETW의 이벤트 유실에 대응[1차]).
- **꼬리 멈춤 오버레이(F)**: `PROC_START`에서 확률 `stall_prob`로 `stall_ms`만큼 sleep한다. 작업자를 점유한 채로 멈출지(`stall_blocks_worker`)는 스위치로 둔다. 성능 프로파일에는 넣지 않는다. 제품의 시간 제한과 재시도 시험용이다.
- **기록**
  - 요청마다 JSONL 한 줄: `t, pid, tid, kind, path, id, hit, queue_wait_us, service_us, bytes_read, trusted`.
  - 종료 시 요약: 종류별 건수, 적중률, 대기 p50/p90/max, 작업자 사용률, 텔레메트리 유실 수.
  - shim의 프로세스별 `O` 줄을 넓힌다: 열기, 닫기, stat, rename, 연결, 대기 합, 서비스 합, `agent_unavailable`.

### 5.6 프로세스 안에서 드는 비용 (주입 DLL 초기화 상당)

`LD_PRELOAD` 인스턴스의 `.init_array`에서, `PROC_START` 응답을 받은 뒤 다음을 한다.

1. **주입 모듈 로드**: 에이전트가 시작할 때 만들어 둔 모듈 파일 `inject_modules`개를 하나씩 처리한다. 파일 크기는 `inject_module_kb`이고 사용자 쓰기 가능 경로에 둔다. 처리는 셋이다.
   - (a) 그 파일을 `IMAGE`로 에이전트에 보낸다. 백신이 주입 DLL도 검사하는 것에 대응하며, 처음에만 비싸고 이후 적중한다.
   - (b) `mmap`하고 모든 페이지를 만진다(실제 페이지 폴트).
   - (c) `inject_init_us`만큼 CPU를 쓴다. API 후킹, 설정 해석에 대응한다.
2. **정책 질의**: `inject_policy=true`면 `HELLO_POLICY`를 동기로 보낸다. 에이전트는 `policy_us`를 쓴다. DRM·DLP 에이전트와의 통신에 대응한다[1차 특허, 추정].
3. **DRM 파일 판정**: H3에서 열기가 성공하면 `drm_header_bytes > 0`일 때 판정한다.
   - 정규 파일이고 실행 이미지가 아니면 프로세스 안에서 `pread`로 앞 `drm_header_bytes`를 읽고, `drm_open_us` CPU를 쓴다. 실행 이미지는 ELF 매직으로 판별하며, MarkAny 특허의 EXE/DLL 제외에 대응한다.
   - 대응하는 Windows 동작은 커널 필터의 헤더 판정이다. 요청 스레드에서 일어나므로 에이전트로 보내지 않는다.
   - 같은 fd에 대한 판정은 1회만 한다(스트림 컨텍스트 캐시[1차 블루문 특허]).

### 5.7 매개변수 목록

| 이름 | 단위 | 위치 | 뜻 |
|---|---|---|---|
| `workers` | 개 | 에이전트 | 검사 작업자 수 |
| `req_fixed_us` | µs CPU | 에이전트 | 모든 동기 요청의 고정비(적중 포함) |
| `proc_sync_us` | µs CPU | 에이전트 | 프로세스 생성 콜백의 동기 몫 |
| `scan_fixed_us` | µs CPU | 에이전트 | 처음 보는 데이터 파일의 고정비 |
| `image_fixed_us` | µs CPU | 에이전트 | 처음 보는 이미지의 고정비 |
| `scan_mbps` | MB/s | 에이전트 | 내용 검사 처리량(실제 읽기 + 해시 + 맞춤 CPU) |
| `scan_max_bytes` | B | 에이전트 | 파일당 검사 상한(0 = 무제한) |
| `untrusted_image_ms` | ms 대기 | 에이전트 | 신뢰 안 되는 이미지의 첫 판정(평판·TrustCheck) |
| `untrusted_exec_policy` | `cached`·`every_launch` | 에이전트 | 위 판정의 반복 여부 |
| `write_scan` | `on_close`·`on_next_open`·`off` | 에이전트 | 쓰기 뒤 재검사 시점 |
| `async_prefix` | 경로 | 에이전트 | 비동기 검사 영역(Dev Drive) |
| `cache_entries` | 개 | 에이전트 | 캐시 용량(LRU) |
| `pipe_us` | µs CPU | 에이전트 | AF_UNIX 연결 1회 |
| `telemetry_threads`, `proc_event_cpu_us`, `file_event_cpu_us`, `pipe_event_cpu_us`, `telemetry_queue_max` | 개, µs CPU | 에이전트 | EDR 비동기 CPU |
| `inject_modules`, `inject_module_kb`, `inject_init_us` | 개, KiB, µs CPU | shim | 주입 DLL 상당 |
| `inject_policy`, `policy_us` | bool, µs CPU | shim·에이전트 | DRM 정책 질의 |
| `drm_header_bytes`, `drm_open_us` | B, µs CPU | shim | DRM 열기 판정 |
| `stat_us`, `rename_us` | µs CPU | shim | 기본 0(근거 없음) |
| `stall_prob`, `stall_ms`, `stall_blocks_worker` | 확률, ms, bool | 에이전트 | 꼬리 오버레이 F |

프로파일은 에이전트가 읽는 TOML 파일 하나로 둔다. shim은 socket 경로만 환경 변수로 받고, shim 쪽 매개변수는 `PROC_START` 응답에 실어 받는다. 그러면 환경 변수 계약이 커지지 않고, 프로파일을 바꿀 때 에이전트만 새로 띄우면 된다.

### 5.8 프로파일

값의 표기: **[근거]** 공개 수치에서 직접, **[러너]** 우리 실측에서, **[추정]** 근거 없음(이유를 적음). 모든 [추정] 값은 §5.9의 절차로 사내 측정 결과로 바꾼다.

**P0 — 개입 없음**: shim도 에이전트도 쓰지 않는다. 그리고 **P0′ — 틀만**: shim과 에이전트를 쓰되 모든 비용을 0으로 둔다. 모사기 자체의 부하를 재기 위한 것이다(§5.12 T8).

**P1 — 백신만, Defender 수준**: 러너의 Defender를 켠 상태를 맞추는 프로파일이다. 러너에서는 행동 감시, 클라우드, DRM, EDR이 꺼져 있다.

| 매개변수 | 값 | 근거 |
|---|---|---|
| `workers` | 4 | [추정] MsMpEng 작업자 수는 미확인. 러너 vCPU 수(공개 저장소 4)에 맞췄다. §6 E5로 보정 |
| `req_fixed_us` | 200 | [근거] 이미 아는 파일 skip의 중앙값 0.24 ms(blueprint-harness#408, 일화) |
| `proc_sync_us` | 500 | [추정] 러너 submodule 반복 증가 ≈0.8 ms/프로세스(이미지 적중비 포함)에서 이미지 몫을 뺀 나머지 |
| `proc_event_cpu_us` | 4500 (비동기) | [근거] 프로세스 시작 한 번의 MsMpEng CPU 4.3–4.8 ms(Thornswood#3835, 일화). 벽시계 대기가 아니라 CPU라서 비동기로 둔다 |
| `scan_fixed_us` | 8000 | [근거] 대량 OnOpen 중앙값 7.7 ms(nextcloud#10580, 일화). tar 도출 13.6 ms/파일은 쓰기를 포함한 상한 |
| `image_fixed_us` | 20000 | [근거] 쓰기 뒤 서명 없는 DLL 첫 열기 20–30 ms(velopack#1129, 일화) |
| `scan_mbps` | 50 | [추정] 공개 처리량이 없다. 러너 submodule 첫 회 +903 ms를 이미지 약 15개(크기 합 수십 MB, 미측정)로 나눈 크기 정도로 맞췄다. §6 E2 회귀로 정한다 |
| `untrusted_image_ms` | 600 | [근거] 새 서명 없는 Go 테스트 exe 첫 열기 655–673 ms(dotfiles#468, 일화). 범위는 9 ms(GOCACHE)–6.4 s(TrustCheck) |
| `untrusted_exec_policy` | `cached` | [근거·충돌] VS F5 두 번째 실행이 빨랐다(1차 블로그) 대 "서명 없으면 실행마다 검사"(1차 문서). E3로 정한다 |
| `write_scan` | `on_close` | [근거] MS 보안 블로그(1차), WDK 예제(1차), Szorc(2차). velopack은 다음 열기라고 했다(일화) |
| `pipe_us` | 200 | [추정] create와 같은 처리라는 문서(1차)에 따라 `req_fixed_us`와 같게 했다 |
| `cache_entries` | 1,000,000 | [추정] 벤치 범위에서 넘치지 않게 잡았다 |
| DRM·주입·꼬리 | 0 | 러너 상태 |

**P2 — 무거운 사내 PC (백신 + DRM/DLP + EDR)**: 사내 체감("`pwsh` 한 번에 약 1초")에 맞춘 예상치다. 국내 제품의 공개 수치가 거의 없어 [추정]이 많다. **사내 측정 전에는 민감도 분석용**으로만 쓴다.

| 매개변수 | 값 | 근거 |
|---|---|---|
| `workers` | 2 | [근거 약함] WDK scanner 예제 기본 2 스레드(1차). 실제 제품 값은 미확인 |
| `req_fixed_us` | 500 | [추정] 필터가 여럿 쌓여(AV + DRM + DLP + EDR 필터) P1보다 크게 잡았다 |
| `proc_sync_us` | 20000 | [추정] 범위의 중간. ninja 11 ms(1차), gomacc +245 ms(1차), DeepGuard +2 s(일화), 상한 611 ms(2차) |
| `proc_event_cpu_us` | 10000 | [추정] P1의 약 2배(EDR 추가). Elastic의 짧은 프로세스 이벤트가 지배한다는 근거(2차) |
| `file_event_cpu_us` | 300 | [추정] Sysmon 11/29 상당 |
| `scan_fixed_us` | 13600 | [근거] tar 사례 도출 13.6 ms/파일(1차 이슈, 도출) |
| `image_fixed_us` | 94000 | [근거] AVG의 DLL CREATE 평균 94.43 ms(JUCS 2019, 2차, 구형 HDD 조건) |
| `scan_mbps` | 20 | [추정] P1보다 느린 엔진을 가정했다 |
| `untrusted_image_ms` | 2000 | [근거 범위] DeepGuard 2 s, VS F5 첫 실행 +8–12 s, TrustCheck 6.4 s |
| `write_scan` | `on_close` | P1과 같다 |
| `pipe_us` | 1000 | [추정] |
| `inject_modules` | 5 | [근거] python.exe에 Fasoo DLL 5개(PAISetup#32, 일화) |
| `inject_module_kb` | 1024 | [추정] 실제 DLL 크기는 미확인 |
| `inject_init_us` | 2000 | [추정] 모듈마다 API 후킹과 설정 해석. 참고로 시스템 DLL 6개 제거가 3.7 ms를 줄였다(1차 Git for Windows PR #230) |
| `inject_policy`, `policy_us` | true, 1000 | [추정] |
| `drm_header_bytes`, `drm_open_us` | 256, 50 | [근거] 256바이트 보안 영역(블루문 특허, 1차). 시간은 [추정] |

P2로 예측한 작은 git 1회는 다음과 같다(추정 계산). 반복 실행 기준 `proc_sync` 20 ms + 주입 5 × (2 ms + 적중 0.5 ms) + 정책 1 ms + 이미지 적중 약 18개 × 0.5 ms + 열기 적중 수십 개 × 0.55 ms를 합해 **약 50–60 ms**다. 첫 실행은 이미지 검사와 신뢰 판정이 더해져 **수 초**다. 이 값을 사내 측정과 대조하는 것이 §5.9의 첫 일이다.

**P3 — Dev Drive 성능 모드**: P1과 같게 두고 `async_prefix=<저장소 경로>`만 바꾼다. 근거는 Defender 성능 모드 문서[1차]와 평균 약 25% 개선[1차 블로그]이다. 러너(Server 2025)에서는 성능 모드를 쓸 수 없으므로 실물 대조는 Windows 11 PC에서만 할 수 있다(§6.4).

**F — 꼬리 오버레이**(어느 프로파일에나 덧붙임): `stall_prob = 1/240`, `stall_ms = 20000`, `stall_blocks_worker = false`. 근거는 PAISetup#74(일화)다. 성능 수치 보고에는 쓰지 않는다. Electron 클라이언트와 데몬의 시간 제한·재시도 시험에 쓴다.

### 5.9 사내 측정으로 보정하는 법

사내 PC에서 `gitd-probe`(일반 사용자 권한, `crates/gitd-probe`)를 돌린 결과를 다음처럼 매개변수에 대응시킨다. 같은 프로브를 러너(P1 조건)와 Linux 모사(각 프로파일)에서도 돌려 세 결과를 나란히 놓는다. 실행 순서와 결과 전달은 [사내 측정 안내](../FIELD-GUIDE.md)를 따른다.

| 프로브 행 | 대응 매개변수 | 계산 |
|---|---|---|
| `self` 반복 중앙값(사내) − `self`(Linux P0) − Windows 기본 생성비(러너 기본 상태 `self`) | `proc_sync_us + inject_* + 이미지 적중 × req_fixed_us` | 이미지 수는 사내 PC에서 `tasklist /m`이나 Procmon으로 센다 |
| `self x4 wall/child`, `self x8 wall/child` ÷ `self x1 wall/child` | `workers`의 하한 추정 | 건당 시간이 순차 실행에 가까우면 직렬화에 가깝고, 동시 실행 수에 반비례하면 병렬화에 가깝다 |
| `copied exe` 첫 회 − 이후 | `image_fixed_us + exe 크기/scan_mbps + untrusted_image_ms` | 크기를 바꾼 사본 여러 개로 회귀하면 항을 나눌 수 있다(프로브 확장 필요) |
| `changed exe` 첫 회 | 위와 같음(신원이 바뀜) | 캐시 무효화가 내용 기준인지 확인 |
| `create/write/close` | `req_fixed_us + scan_fixed_us + 크기/scan_mbps`(`on_close`일 때) | `open/read/close`와 비교해 `write_scan` 시점을 판정 |
| 크기별 `first open`과 `second open` | 적중이면 `req_fixed_us + drm_open_us` | 쓰고 닫은 직후 첫 열기와 둘째 열기의 차이를 비교한다. 차이가 파일 크기에 따라 늘면 `on_next_open`의 크기 항을 추정한다 |
| `IPC connect + verify`, `IPC new verified round trip`, `IPC reused round trip` | `pipe_us` | 새 연결의 왕복에서 재사용 왕복을 뺀 값과 연결·신원 확인 단독 행을 대조한다 |
| `stat`, `enumerate directory` | `stat_us` | 0에 가까우면 기본 0 유지 |
| `lock/write/rename` | 위 쓰기 비용 + `rename_us` | rename만 따로 비싸면 `rename_us`를 쓴다 |
| `pwsh` | P2 전체 점검용 | 모사에는 pwsh가 없으므로 정합성 점검만 한다 |

- `gitd-probe calibrate`는 1 KiB부터 64 MiB까지 새 데이터 파일을 재고, `ab`는 실제 Git 요청의 출력 일치와 방식별 벽시계를 비교한다. `copied exe`의 크기 회귀에는 크기가 다른 실행 파일이 더 필요하다.
- 사내 PC에서 성능 분석기를 쓸 수 있으면(Defender가 주 백신일 때만, 관리자 권한) §6.2 절차로 바로 나눌 수 있다. 서드파티 제품이면 xperf `minifilterdelay`나 Procmon의 Duration 열을 쓴다(R4 §1.1).

### 5.10 상수 지연(v1)과 무엇이 달라지나: 예측

v2를 만든 뒤 아래 예측이 맞는지 확인한다. 예측이 틀리면 매개변수가 아니라 모델을 고친다.

1. **반복 호출은 v1보다 싸진다.**
   - P1에서 이미 본 `git rev-parse`를 반복하면 추가 비용은 `proc_sync`(0.5 ms) + 이미지 적중 약 17 × 0.2 ms + 열기 적중 수십 × 0.2 ms로 **약 5–10 ms**다.
   - 따라서 "직접 git 대 데몬"의 차이는 v1(예: 100 ms/프로세스)보다 작게 나온다. 데몬의 이득이 가장 큰 곳은 첫 실행, 프로세스가 많은 명령(submodule), 동시 호출이다.
2. **처음 보는 exe는 v1보다 훨씬 비싸다.**
   - 새로 빌드한 `gitd`·`gitc`의 첫 실행은 P1에서 `untrusted_image_ms` 600 + 이미지 검사(크기/50 MB/s, 수 MB면 수십 ms)로 **수백 ms**다.
   - 두 번째부터는 적중이다. 벤치의 `first_ms`가 이 차이를 그대로 보여 줘야 한다.
   - 이것은 "배포 바이너리를 서명하고 보호 경로에 설치"하는 것의 값을 숫자로 준다. `trusted` 경로에 놓은 같은 바이너리와 비교하면 된다.
3. **동시 호출은 줄을 선다.**
   - Electron이 git 8개를 동시에 띄우고 `workers=2`이며 각 요청이 S를 쓰면, 마지막 요청은 약 4S를 기다린다.
   - v1의 sleep은 모두 병렬이라 줄이 생기지 않는다.
   - 따라서 v2에서는 호출 수를 줄이는 구조(데몬)의 이득이 꼬리 지연(p90, max)에서 더 크게 나온다.
4. **쓰는 작업이 읽는 작업보다 비싸진다.**
   - `add`·`commit`·`stash`의 loose object와 `index.lock`은 모두 새 파일이라 닫을 때마다 검사가 붙는다(P1 약 8 ms/파일 + 크기 항).
   - v1은 쓰기와 읽기를 구분하지 않는다. rename은 v2에서도 공짜다.
5. **`status`의 비용은 stat 수가 아니라 index·config 열기 몇 개로 정해진다.**
   - stat 계열은 검사가 없으므로 수만 파일 저장소에서도 AV 몫은 작다. 러너 status의 +8 ms와 맞는 방향이다.
   - DRM의 `drm_open_us`는 열기에만 붙는다.
6. **CPU 경쟁이 생긴다.** 검사와 텔레메트리가 실제 CPU를 쓰므로, 코어가 적은 머신에서 병렬 작업(`core.preloadIndex`, 병렬 checkout)이 느려진다. v1의 sleep은 CPU를 쓰지 않아 이것을 못 보인다.
7. **데몬도 열기 비용은 낸다.**
   - 상주 데몬은 생성·이미지·주입 비용을 한 번만 내지만, 여는 파일마다 `req_fixed_us`(대개 적중)를 낸다.
   - 연결마다 `pipe_us`도 낸다. 연결을 재사용하면 메시지당 비용은 0이다.
   - 데몬이 index를 메모리에 들고 있으면 이 몫도 줄어든다.

### 5.11 이 모사가 담지 못하는 것

- **부모 쪽 대기 위치**: Windows 생성 콜백은 부모 스레드에서 돌아 `CreateProcess`의 반환이 늦어진다. v2는 자식 안에서 대기하므로 `spawn()`의 반환은 빠르고 종료가 늦다. "띄우고 끝까지 기다리는" 총시간은 같지만, Node의 `spawn` 호출 자체가 이벤트 루프를 막는 시간은 재현하지 않는다.
- **Windows 자체의 기본 비용**: 빈 exe 생성 약 5 ms, NTFS 파일 생성(Linux 대비 수십 배, #87), MSYS2 fork 에뮬레이션은 보안 제품 비용이 아니다. 따라서 이 모사에 넣지 않는다. 섞이면 보안 몫이 과대평가된다. 필요하면 별도 매개변수로 두되 프로파일과 분리해 기록한다(R4 §5.3과 같은 판단).
- **엔진의 실제 판단**: 압축 파일 해제 검사, 에뮬레이션, 행위 점수, 휴리스틱 때문에 생기는 특정 파일의 긴 검사(최대 1.69 s 같은 꼬리)는 크기 비례로만 다룬다.
- **실제 클라우드 왕복**: `untrusted_image_ms`의 sleep으로 대신한다. 네트워크 상태에 따른 변동이 없다.
- **정적 링크·libc를 거치지 않는 바이너리**: `LD_PRELOAD`와 `LD_AUDIT` 모두 못 잡는다(v1과 같은 한계). 측정 대상(git, sh, node, 우리 Rust 바이너리)은 glibc 동적 링크다(확인).
- **`LD_AUDIT` 자체의 부하**: 감사 라이브러리가 있으면 동적 링커가 일부 경로를 다르게 탄다. `la_symbind*`와 `la_pltenter`를 정의하지 않으면 호출당 부하는 없다고 보지만(추정), P0′ 시험(T8)으로 확인한다.
- **stdout 유실 같은 DRM 오동작**: 출력을 바꾸면 "진짜 git과 출력 일치" 규칙에 따라 수치가 버려지므로 모사하지 않는다. 제품 쪽 위험으로 따로 기록한다.
- **AMSI, PowerShell 고유 비용**: 측정 대상이 아니다(§1.3).
- **메모리 검사, 주기적 전체 검사, 서명 갱신 시점의 부하**: `BUMP_GENERATION`으로 캐시를 비우는 효과만 낸다.
- **사내 제품의 정확한 값**: P2의 [추정] 값은 사내 측정 전까지 민감도 분석용이다.

### 5.12 모사기를 검증할 시험

`crates/spawn-tax/tests/`에 Linux 전용 통합 시험으로 두고, 시험마다 프로파일을 작게 만든다. 시간 비교는 비율과 여유를 두고 한다(공유 러너 잡음).

| # | 시험 | 기대 |
|---|---|---|
| T1 | 같은 exe(사용자 경로에 복사한 작은 바이너리)를 두 번 실행 | 첫 회 ≥ 둘째 회 + `untrusted_image_ms` × 0.8. 에이전트 로그에서 첫 회 `IMAGE` miss, 둘째 회 hit |
| T2 | exe를 다시 쓴다(내용 1바이트 추가, mtime 변경) | 다시 miss. `touch`만 해도 miss. **rename만 하면 hit**(신원 유지) |
| T3 | 작업자 2개·8개로 각각 첫 실행 exe 8개 시작, 별도 대기열 시험에서 요청 8개를 미리 넣고 작업자를 차례로 해제 | 에이전트의 실제 작업자 수와 8개 프로세스의 검사 로그가 일치. 대기열은 작업자 2개에서 FIFO 순으로 2건씩 네 번, 8개에서 8건을 한 번에 꺼냄. 에이전트 IPC 시험은 응답과 로그의 `queue_wait_us`가 일치하는지 확인 |
| T4 | 1 MiB 파일을 쓰고 닫고 다시 연다(`write_scan=on_close`) | `close()` 시간 ≥ `scan_fixed_us` + 1 MiB/`scan_mbps`. 다시 열기는 hit. `on_next_open`이면 close가 빠르고 다시 열기가 miss |
| T5 | `stat`, `O_PATH` 열기, 디렉터리 열기, 없는 파일 열기 | 에이전트 요청 0건. shim의 셈만 오름 |
| T6 | `fork` 뒤 exec 없이 자식에서 파일 열기 | 자식 pid로 새 연결이 생기고, 요청이 자식 pid로 기록됨 |
| T7 | 에이전트 없이 실행 | 프로세스는 정상 종료. `agent_unavailable` > 0. 하네스가 실행을 무효로 표시 |
| T8 | P0′(비용 0)의 부하 | `git status`(cargo 저장소) 중앙값이 P0 대비 +5% 이내, `git rev-parse`는 +1 ms 이내. 넘으면 그 값을 보고서의 측정 하한으로 적는다 |
| T9 | v1 등가 | 캐시 끔, `workers`=큰 수, 검사 0, `proc_sync_us=c`, `req_fixed_us=o`로 두면 v1의 `SPAWN_TAX_PROC_MS=c`, `SPAWN_TAX_OPEN_US=o` 결과와 ±10% 안에서 맞음. 단 CPU를 쓰는 점은 다름 |
| T10 | 신뢰 판정 | root 소유·쓰기 금지 경로의 같은 바이너리는 `untrusted_image_ms`를 내지 않음. 사용자 경로 사본은 냄. 이 시험은 root 권한이 필요하므로 러너(passwordless sudo)에서만 돌린다. 로컬에서는 판정 함수를 단위 시험으로 덮는다 |
| T11 | `BUMP_GENERATION` | 그다음 실행은 모든 이미지와 파일이 miss |
| T12 | 스레드 4개가 동시에 서로 다른 새 파일 열기(`workers=4`) | 요청 4건의 처리 구간이 겹친다. 한 프로세스 안에서도 병렬임을 확인 |
| T13 | 회계 | 단일 스레드 프로세스에서 shim이 합친 (대기 + 서비스) 합 ≈ 해당 프로세스의 P0 대비 벽시계 증가(±15%) |
| T14 | `la_objopen` 범위 | `/usr/bin/git`에 대해 `la_objopen`이 보낸 `IMAGE` 목록이 `dl_iterate_phdr` 목록(주 프로그램 포함, vdso 제외)과 같음. **`la_objopen`이 주 프로그램에도 불리는지는 man 페이지에서 확인하지 못했으므로** 이 시험으로 확정한다. 불리지 않으면 H1을 `.init_array`로 옮긴다 |
| T15 | 텔레메트리 비동기 | `proc_event_cpu_us`를 크게 해도 단일 프로세스의 대기 증가는 0에 가깝고, 에이전트 CPU 시간만 는다. `telemetry_queue_max`를 넘기면 유실 셈이 오른다 |
| T16 | `fopen`/`fclose` | git이 `fopen64`로 여는 config가 요청으로 잡힌다. v1은 놓친다 |

순수 로직은 파일 옆 단위 시험으로 덮는다. 대상은 요청·응답 직렬화, 프로파일 TOML 해석, 캐시 적중 판정, 비용 함수(바이트 수에서 목표 시간으로), `trusted` 판정, 쓰기 의도 flag 판정이다.

**구현 단위 제안**: 저장소 규칙상 PR 하나가 400줄 안팎이므로 이슈 셋으로 나눈다.
1. 에이전트 crate: 규약, 대기열, 작업자, 캐시, 기록, 단위 시험.
2. shim v2: H1–H8, 스레드별 연결, fail-open, T1–T7·T12–T16.
3. 프로파일 P0–P3·F, 하네스 연동(에이전트 띄우기, 무효 표시, 첫 실행과 반복 분리 보고), T8–T11.

---

## 6. Windows 실물 측정 계획 (GitHub Actions `windows-latest`)

### 6.1 출발점과 검사 수준 올리기

- 이미지 스크립트가 바꾼 것[1차]: https://raw.githubusercontent.com/actions/runner-images/main/images/windows/scripts/build/Configure-WindowsDefender.ps1
  - `$true`로 둔 것: `DisableArchiveScanning`, `DisableAutoExclusions`, `DisableBehaviorMonitoring`, `DisableIOAVProtection`, `DisableScriptScanning`, `DisableScanningNetworkFiles`, `DisableRealtimeMonitoring` 등.
  - 값으로 바꾼 것: `MAPSReporting=0`, `SubmitSamplesConsent=2`(Never send), `PUAProtection=0`, `EnableNetworkProtection=Disabled`, 예외 `C:\`·`D:\`.
  - Server 이미지에서는 `DisableBlockAtFirstSeen=$true`.
  - ATP 키가 있을 때만 `ForceDefenderPassiveMode=1`.
- 우리 워크플로는 실시간 보호를 켜고 예외를 지웠다. 나머지는 꺼진 그대로다. 이것이 P1의 보정 대상이다.
- **사내 PC에 가깝게 올리는 순서**: 클라우드가 필요 없는 것부터 한다. 문서는 Set-MpPreference[1차] https://learn.microsoft.com/en-us/powershell/module/defender/set-mppreference

| 단계 | 설정 | 실행·열기 비용과의 관계 | 비고 |
|---|---|---|---|
| L1 | `DisableRealtimeMonitoring $false`, `Remove-MpPreference -ExclusionPath C:\,D:\` | 열기 검사(핵심) | 이미 확인함 |
| L2 | `RealTimeScanDirection 0` | 0이어야 들어오고 나가는 파일 모두 검사 | NTFS만 |
| L3 | `DisableBehaviorMonitoring $false` | 프로세스·파일 활동 관찰. **성능 분석기가 재지 않는 몫**이다[일화 Thornswood#3835]. 경로 예외로도 없앨 수 없다[1차] https://learn.microsoft.com/en-us/defender-endpoint/troubleshoot-performance-issues | 벽시계 A/B로만 보인다 |
| L4 | `DisableArchiveScanning $false` | `.pack`이 압축 파일로 취급되는지는 미확인 | |
| L5 | `DisableScriptScanning $false` | AMSI 경로. git에는 무관하고 pwsh에 관련 | 문서 문장이 뒤집혀 있는 오기로 보인다 |
| L6 | `EnableFileHashComputation $true` | "more performance overhead". 크기 항이 커질 것(추정) | [1차] troubleshoot-performance-issues |
| L7 (클라우드) | `MAPSReporting Advanced`, `SubmitSamplesConsent SendSafeSamples`, `DisableBlockAtFirstSeen $false`, `CloudBlockLevel High`, `CloudExtendedTimeout` | BAFS는 Internet zone 파일에만 쓴다. 로컬 빌드 exe에는 걸리지 않는다고 본다(추정) | **샘플 전송 동의를 켜면 우리 빌드 산출물이 Microsoft로 올라갈 수 있다. 켤지는 사용자가 정한다.** [1차] https://learn.microsoft.com/en-us/defender-endpoint/cloud-protection-configure |
| L8 (클라우드) | ASR 규칙 `01443614-cd74-433a-b99e-2ecdc07bfc25`(보급도·나이·신뢰 목록 기준 실행 차단)를 **AuditMode**로 | 새 서명 없는 exe가 바로 대상이다. Block이면 시제품이 막힌다(추정). Server 2019 이상 지원 | [1차] https://learn.microsoft.com/en-us/defender-endpoint/attack-surface-reduction-rules-reference |

- 스캔 강도와 무관한 것: `ScanAvgCPULoadFactor`(예약 검사용)와 `DisableCpuThrottleOnIdleScans`(유휴 상태의 예약 검사)는 실시간 비용과 무관하다고 본다(추정, 문서 문구).
- 매개변수 이름 정정: 엔진 업데이트 채널은 `EngineUpdatesChannel`이다. `DisableIntrusionPreventionSystem`은 현재 문서에 없다.
- **상태 확인**: 각 단계 뒤 `Get-MpPreference`를 다시 읽어 바뀌었는지 확인한다. 측정 시작 때 아래를 JSON으로 남기고 확인한다.
  - `Get-MpComputerStatus`의 `AMRunningMode`(Normal이어야 함), `RealTimeProtectionEnabled`, `OnAccessProtectionEnabled`, `BehaviorMonitorEnabled`, `IsTamperProtected`, `AMEngineVersion`, `AMProductVersion`, `AntivirusSignatureVersion`, 그리고 러너 이미지 버전.
  - Tamper Protection이 켜져 있으면 설정이 조용히 실패할 수 있다(runner-images #14326, 실물 확인 없이 닫힘).
  - 출처[1차]: https://learn.microsoft.com/en-us/defender-endpoint/tamper-protection-overview , https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-antivirus-compatibility

### 6.2 성능 분석기로 프로세스·파일별 검사 시간 받기

- **요건**[1차]
  - 플랫폼 4.18.2108.7 이상, 관리자 권한, PowerShell 5.1 또는 7.x(7.x는 4.18.2201.10 이상), Server 2016 이상.
  - 기록하는 것은 Microsoft-Antimalware-Engine 이벤트와 NT kernel process 이벤트다.
  - 문서: https://learn.microsoft.com/en-us/defender-endpoint/tune-performance-defender-antivirus , https://learn.microsoft.com/en-us/defender-endpoint/performance-analyzer-reference , https://learn.microsoft.com/en-us/powershell/module/defenderperformance/new-mpperformancerecording , https://learn.microsoft.com/en-us/powershell/module/defenderperformance/get-mpperformancereport
- **CI에서 기록하는 법**
  - 대화형 모드는 ENTER로 멈춘다. 콘솔 없는 셸에서는 "The handle is invalid"로 실패한 보고가 있다[일화] https://github.com/CtrlCarlitos/dotfiles/pull/472
  - 그래서 **시간 지정 모드**를 백그라운드로 띄우고, 그동안 워크로드를 돌린다:
    ```powershell
    $rec = Start-Job { New-MpPerformanceRecording -RecordTo "$using:out\mp.etl" -Seconds 120 }
    # … 워크로드(아래 E1–E6) …
    Wait-Job $rec | Receive-Job
    $r = Get-MpPerformanceReport -Path "$out\mp.etl" -TopScans 100000 -Raw
    $r.TopScans | ConvertTo-Json -Depth 3 > "$out\scans.json"
    ```
  - Actions에서 이것이 실제로 되는지는 **미확인**이다. 첫 실험 항목이다. 이미 WPR 세션이 돌고 있으면 실패한다. 그때는 `wpr -cancel -instancename MSFT_MpPerformanceRecording`으로 기존 세션을 끊는다[1차].
- **결과 다루기**
  - `-Raw`에서 TimeSpan은 100 ns 단위 정수, 시각은 FILETIME이다[1차].
  - 숫자는 `.TopScans`, `.TopProcesses` 같은 컬렉션 안에 있다. 상위 객체를 그대로 출력하면 이름만 나온다[일화].
  - 구간은 `-MinStartTime`과 `-MaxEndTime`으로 자른다.
- **필드**
  - 문서는 "scan counts, duration (total/min/average/max/median), path, process, reason"까지만 쓴다.
  - 개별 필드 이름(ScanType, Reason, SkipReason, Path, ProcessPath, Duration 등)의 정확한 목록은 미확인이다. 첫 실행의 `-Raw` JSON으로 확정한다.
  - `SkipReason` 값은 Not Skipped, Optimization, User skipped다[1차].
  - 관측된 `Reason` 값은 OnOpen, OnClose, AMSI, TrustCheck, EDRSensor, 공란이다[일화]. 공식 목록은 미확인이다.
- **보조 자료**
  - `C:\ProgramData\Microsoft\Windows Defender\Support\MPLog-*.log`의 "Estimated Impact" 줄: 프로세스별 TotalTime, Count, MaxTime, MaxTimeFile[2차]. https://kostaskoutrou.github.io/2026/01/17/performance-troubleshooting-mde.html
  - WPR `MDAV.wprp!WD.Verbose`[1차]. https://learn.microsoft.com/en-us/defender-endpoint/troubleshoot-av-performance-issues-with-wprui

### 6.3 실험과 매개변수 맞추기

각 실험은 실시간 보호를 켠 상태(L1 또는 L1–L3)와 끈 상태(이미지 기본)를 교차로 돌린다. 반복은 최소 31회로 하고, 첫 회를 따로 적는다. git 출력은 진짜 git과 대조한다.

| # | 실험 | 받는 것 | 맞추는 매개변수 |
|---|---|---|---|
| E1 | **러너 해석 가르기**(§2.3): `rev-parse`, `log`, `status`를 (a) `GIT_TRACE2_EVENT` 켜고 (b) 끄고 (c) 하네스가 로그 파일을 비우지 않고 이어 쓰게 해서 실행 | (a)−(b) 차이, 성능 분석기의 OnClose 행 대상이 trace 파일인지 | 차이가 나면 §2.3 (가)가 맞다. P1 `proc_sync_us`는 (b)에서 정한다. **v1 투영에 쓴 러너 수치도 (b)로 다시 낸다** |
| E2 | 크기를 1 KB–64 MB 로그 간격으로 나눈 새 파일 K개를 쓰고 닫은 뒤 처음 읽기용으로 열고, 다시 연다 | OnClose와 OnOpen Duration, SkipReason | 첫 검사의 Duration을 `a + size/b`로 회귀해 a = `scan_fixed_us`, b = `scan_mbps`. 재열기 중앙값은 `req_fixed_us`. 확장자 효과(`.pack`, `.idx`, 확장자 없음, `.exe`)도 따로 본다 |
| E3 | 서명된 `git.exe --version` N회, 그리고 매번 바이트를 바꾼 서명 없는 작은 exe와 같은 사본을 N회 실행 | TrustCheck·OnOpen 행을 PID별로, 벽시계 | `untrusted_image_ms`, `image_fixed_us`. 같은 서명 없는 사본의 반복에도 검사가 붙으면 `untrusted_exec_policy=every_launch` |
| E4 | 쓰고 닫은 직후 다시 연다. OnClose 행이 있는지, 다음 OnOpen이 skip인지 | 시점 판정 | `write_scan` |
| E5 | E2의 새 파일 열기를 동시성 1, 2, 4, 8, 16으로 | 처리량이 꺾이는 지점, Duration과 벽시계의 차 | `workers` |
| E6 | 같은 작은 exe를 N회(캐시된 상태). 성능 분석기 합계, 벽시계 A/B, MsMpEng CPU 증가분(`Get-Process MsMpEng`의 CPU 전후 차 ÷ N) | 동기 몫과 비동기 몫 | 벽시계 차 − 기록기 합 = 행동 감시 등 잔차는 `proc_sync_us`. MsMpEng CPU/N은 `proc_event_cpu_us` |
| E7 | `git submodule status` 첫 회와 반복, 이미지 목록(`Get-Process -Module` 또는 ETW) | 이미지 수와 첫 회 차 | E2·E3 값으로 첫 회 +903 ms를 설명하는지 대조. 안 맞으면 모델을 고친다 |
| E8 | L3(행동 감시)과 L6(해시 계산)을 각각 켜고 E3·E6 반복 | 각 설정의 몫 | P2 쪽 값의 하한 |

보정 결과는 P1 표의 값을 바꾸고, 근거 열을 [러너]로 바꾼다. 같은 실험을 Linux v2(P1)에서 돌려 같은 표가 나오는지 대조한다. 이것이 모사기의 외부 검증이다.

### 6.4 러너에서 안 되거나 확인이 필요한 것

- **Dev Drive 성능 모드**와 **Smart App Control**: Windows 11 전용이다[1차]. Server 2025 러너에서는 P3와 SAC를 잴 수 없다. `windows-11-arm` 같은 다른 라벨에서 되는지는 미확인이다.
- **Tamper Protection**: PowerShell로 켤 수 없다[1차]. TP가 켜진 사내 PC 상태는 재현하지 않는다. TP는 설정을 고정할 뿐 검사 강도를 올리지 않으므로 측정에는 영향이 없다고 본다(추정).
- **클라우드 기능**(L7, L8): 인터넷과 MAPS 동의가 필요하다. 동의를 켜면 샘플이 전송될 수 있다(§6.1). 사용자의 정책 판단이 필요하다.
- **Defender for Endpoint 기능**(EDR in block mode, 문제해결 모드 등): 온보딩이 필요해서 러너에서는 쓸 수 없다[1차]. 따라서 P2의 EDR 몫은 러너에서 보정할 수 없다.
- **서드파티 제품**(V3, 국내 DRM): 러너에 없다. P2는 사내 측정(§5.9)으로만 보정할 수 있다.
- **성능 분석기의 비대화형 동작, 이미지에 상주 ETW 세션이 있는지**: 미확인. E1 전에 시험 단계를 하나 둔다.
- **잡음**: 공유 인프라라 잡음이 크다. 서명과 엔진 버전이 실행마다 다를 수 있으므로 기록한다.
- **러너 vCPU**: 공개 저장소 4개, 비공개 2개. `workers`와 CPU 경쟁 해석에 영향을 준다.

---

## 7. 미확인 항목

1. MsMpEng(및 V3 등)의 실시간 검사 작업자 수, 대기열 길이, 직렬화 여부.
2. 실시간 검사 처리량(MB/s)과 파일 열기 1회의 공식 µs 수치. 이 문서의 값은 일화와 도출값이다.
3. Defender의 캐시 키와 무효화 규칙(공개 안 됨). 재부팅 뒤 유지 여부.
4. 쓰기 뒤 검사가 닫을 때인지 다음 열기 때인지(근거 충돌). rename 시점 검사가 있는지.
5. 서명된 파일을 우대한다는 공식 문서. "서명 없으면 실행마다 검사"가 캐시와 어떻게 맞물리는지.
6. 성능 분석기 `Reason` 값의 공식 목록(TrustCheck의 정의 포함)과 출력 필드 이름 전체. Actions에서 비대화형 기록이 되는지.
7. MOTW 없는 로컬 파일에도 클라우드 메타데이터 조회가 일어나는지.
8. 국내 DRM(Fasoo, SoftCamp, MarkAny)이 git.exe·node.exe 같은 비대상 프로세스에 실제로 주입하는 DLL 수와 초기화 시간. 비대상 파일 열기의 판정 비용. "개발자 예외" 공식 절차.
9. 소만사 Privacy-i, 매체제어 제품의 프로세스·파일 개입 방식. Genians 등 NAC가 생성 경로에 동기 비용을 넣는지(PAISetup #74의 원인 미특정).
10. AhnLab V3의 실시간 검사 시점 옵션, 캐시 규칙, 평판 조회 지연, 프로세스 생성 비용.
11. EDR 사용자 모드 후킹의 프로세스당·호출당 비용, ETW 이벤트당 비용(통제된 공개 측정 없음).
12. 한국 개발자 커뮤니티의 "보안 프로그램 때문에 git·npm·빌드가 느리다"는 사례 중 전후 수치가 있는 것.
13. `IRP_MJ_QUERY_OPEN`을 만드는 사용자 모드 호출과 도입 버전(문서 404). stat 계열 호출이 AV·DRM 필터에서 얼마를 내는지.
14. git `.pack`이 압축 파일 검사 대상인지.
15. `LD_AUDIT`의 `la_objopen`이 주 프로그램에도 불리는지(man 페이지에 명시 없음, T14로 확인). 감사 라이브러리 자체의 부하(T8로 확인).
16. 러너 Defender 켬 상태의 rev-parse·log +18–26 ms의 원인(§2.3, E1로 확인).

## 부록: 작업 자료

갈래별 조사 메모는 `.scratch/r11/{av,drm-dlp,edr,devtool-cases,defender-measure}.md`에 있다. 저장소에는 들어가지 않는다. 이 문서에 옮기지 않은 세부 URL은 그 메모에 있다.
