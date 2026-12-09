# R9. 기업 Windows에서 gitd를 승인·배포·운영하는 조건

조사 기준일 2026-12-10. **판단**은 링크한 사실을 이 제품에 적용한 설계 제안이며, **미확인**은 증빙 없이 도입 전제로 삼을 수 없는 사항이다. 표의 ‘판단’은 해당 열 전체에 적용한다. 출발점은 상주 Node가 읽기 요청을 보내고, 직접 처리할 수 없으면 출력 전에 호출자에게 제어를 돌리는 설계다. R3의 Linux 결과는 일부 Git 구조·출력에 대한 관찰이고, R4의 지연 모사는 사내 제품의 정책이나 성능 측정값을 제공하지 않는다. [설계](../DESIGN.md) · [R3](R3-rust-git-libs.md) · [R4](R4-windows-interception.md) · [이슈 #1 검토와 조율 답변](https://github.com/kywoo26/gitd-lab/issues/1)

**판단 — 승인 요청의 단위는 ‘표준 사용자 권한으로, 이 PC의 같은 대화형 로그온 안에서, 검증한 로컬 저장소의 정해진 읽기만 처리하는 프로그램’으로 잡는다.** 설치 주체와 실행 주체를 구분한다. IT가 설치하더라도 gitd에 설치자의 권한을 줄 이유가 없다. 사내 GitHub Enterprise Server(GHES), 프록시, SSH, 자격 증명 도우미는 호출자가 실행한 기존 Git 경로에 둔다. [설계](../DESIGN.md) · [Microsoft 파이프 접근 제어](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights)

## 1. 보안 제품과 공존

| 보안팀이 볼 수 있는 동작 | 제품 설계와 제출할 설명(판단) |
|---|---|
| 사용자 쓰기 가능 위치의 미서명 exe | 경로 규칙만으로 허용하면 파일 교체까지 신뢰하게 된다. 관리자가 갱신하는 고정 설치 디렉터리, 안정된 제품명·원본 파일명·버전 리소스, 서명된 exe와 설치 패키지를 제시한다. 사용자 설치만 가능한 VDI라면 쓰기 가능한 경로 전체에 대한 허용 대신 파일 게시자 또는 릴리스 해시 규칙을 심의받는다. [AppLocker 규칙](https://learn.microsoft.com/en-us/windows/security/application-security/application-control/windows-defender-application-control/applocker/working-with-applocker-rules) |
| 상주, IPC 서버 생성, Electron·셸·에이전트의 접속 | Sysmon은 설정에 따라 프로세스 생성과 파이프 생성·접속을 기록한다. 보안팀에 시작 주체, 설치 경로, 파이프 명명 규칙, 접속자, 유휴 종료와 로그오프 동작을 제공한다. 해당 이벤트 자체가 특정 EDR 경보를 발생시키는지는 **미확인**이다. [Sysmon 이벤트 1·17·18](https://learn.microsoft.com/en-us/sysinternals/downloads/sysmon) |
| 자식 생성과 저장소의 대량 파일 열기 | 직접 처리 시 gitd의 예상 자식 수는 0으로 명시한다. 위임 시에는 호출자 → 승인된 Git → 기존 helper/hook 트리를 별도로 설명한다. 오탐 시 빌드 해시, 서명 체인, 탐지명, 시각, 기대 트리와 실제 이벤트를 IT에 제공하고 반출 승인 뒤 벤더에 판정 정정을 요청한다. [설계](../DESIGN.md) · [Defender 파일 제출](https://www.microsoft.com/en-us/wdsi/filesubmission) |

**서명과 실행 승인.** Authenticode는 서명자의 신원과 서명 대상의 무결성을 검증한다. 사내 CA를 쓰려면 코드 서명 용도의 인증서와 단말이 신뢰하는 루트·중간 체인이 필요하다. **판단** — 키 사용 권한을 릴리스 서명 서비스로 한정하고 exe·MSI에 타임스탬프를 붙인다. 반입 후 단말에서 Authenticode 정책으로 서명·게시자·체인을 검증하고 승인된 최종 해시와 대조한다. 폐쇄망에서 체인·폐기 목록·타임스탬프 체인의 가용성, 인증서 갱신과 키 폐기 시 정책 전환을 IT와 시험한다. 서명 시각의 증빙과 현재 단말의 실행 허용은 별개다. [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) · [App Control 서명 지침](https://learn.microsoft.com/en-us/windows/security/threat-protection/windows-defender-application-control/use-code-signing-to-simplify-application-control-for-classic-windows-applications)

SmartScreen은 내려받은 파일의 평판을 평가하며 새 서명 파일에도 경고가 가능하다. 사내 CA 체인 배포만으로 공개 평판이 생긴다는 근거는 **미확인**이다. AppLocker 게시자 규칙은 서명과 게시자·제품·파일·버전 조건을, 해시 규칙은 개별 바이너리를 식별한다. WDAC(App Control for Business)의 FilePublisher 등 적용 가능한 규칙 수준은 IT가 정한다. **판단** — 관리망과 연결이 없는 단말 모두에서 정책 감사 후 강제 모드를 검증한다. 해시 방식이면 매 릴리스의 사전 등록, 게시자 방식이면 인증서 교체와 취약 구버전 차단을 시험한다. [SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation) · [AppLocker](https://learn.microsoft.com/en-us/windows/security/application-security/application-control/windows-defender-application-control/applocker/working-with-applocker-rules) · [App Control 파일 규칙](https://learn.microsoft.com/windows/security/application-security/application-control/app-control-for-business/design/select-types-of-rules-to-create)

AV 제외는 실행 허용과 효력이 다르다. Defender의 프로세스 제외는 그 프로세스가 여는 파일의 실시간 검사에 영향을 주므로, 임의의 저장소를 여는 gitd에 적용하면 영향 범위가 크다. Sophos 역시 제외 범위 축소를 권고한다. **판단** — 기본 배포는 제외 없이 검증한다. 실제 오탐이 반복될 때만 보안 담당자가 원인·대안·적용 대상·만료와 철회 책임자를 심의한다. [Defender 제외 범위](https://learn.microsoft.com/en-us/defender-endpoint/configure-process-opened-file-exclusions-microsoft-defender-antivirus) · [Sophos 지침](https://docs.sophos.com/fusion/customer/help/en-us/ManageYourProducts/GlobalSettings/ProtectionRemediation/AllowBlock/GlobalExclusions/UsingExclusions/index.html)

**서명에 따른 시작 비용은 미확인.** Microsoft의 평판·서명 문서와 R4에서 같은 PE 빌드에 서명만 달리하고 동일 정책으로 재어 일반화할 수 있는 시작 지연 차이는 찾지 못했다. Git 래퍼 측정은 추가 프로세스까지 포함한다. **판단** — IT가 두 표본 실행을 승인한 시험 단말에서 동일 빌드의 서명 전·후 산출물을 같은 설치 조건에 번갈아 배치한다. 동일 상주 부모에서 시작 요청부터 준비 응답까지 측정하고 최초/반복, 프록시/폐쇄망, 이미지·정책·인증서 검증 상태를 분리한다. 차단된 표본은 ‘실행 차단’으로 기록한다. [R4](R4-windows-interception.md) · [SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation) · [Git for Windows 래퍼](https://gitforwindows.org/git-wrapper.html)

## 2. 실행 단위와 VDI

| 실행 형태 | 권한·수명 | 다중 사용자와 운영 판단 |
|---|---|---|
| 호출자가 필요할 때 시작하는 세션 프로세스 | 표준 대화형 토큰에서 시작한다. 로그오프는 해당 세션의 프로세스를 종료한다. RDP 연결 해제는 세션이 남을 수 있고 정책에 따라 나중에 로그오프된다. | **채택 판단.** 호스트·로그온 SID별 하나, 활성 요청 0일 때 유휴 종료. 같은 계정의 두 로그온은 따로 처리한다. 승격된 호출자는 직접 Git을 사용한다. 동시 최초 기동과 연결 해제 후 재접속을 시험한다. [로그오프](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/logoff) · [세션과 연결](https://learn.microsoft.com/troubleshoot/windows-server/remote/terminal-server-startup-connection-application) · [로그온 SID](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) |
| Windows 서비스 | SCM이 서비스 계정으로 관리하며 대화형 사용자와 다른 세션 0에서 실행된다. 부팅 기동과 로그오프 뒤 지속이 가능하다. 권한은 선택한 서비스 계정에 달렸다. | 설치·계정 관리, 사용자별 라우팅과 파일 권한 대행이 필요하다. **판단** — 현재 로컬 읽기에는 채택할 근거가 약하다. 특히 LocalSystem으로 사용자 제공 경로를 열지 않는다. [대화형 서비스](https://learn.microsoft.com/en-us/windows/win32/services/interactive-services) · [서비스 계정](https://learn.microsoft.com/en-us/windows/win32/services/service-user-accounts) |
| 로그온 예약 작업 | 트리거, 실행 계정, 로그온 방식과 권한 수준을 지정한다. InteractiveToken은 기존 대화형 로그온을 요구하며 S4U는 네트워크·암호화 파일 접근에 제약이 있다. | **판단** — IT가 로그인 시 예열을 요구할 때만 사용자 토큰·최소 권한으로 등록한다. 로그인 폭주 비용, 복수 인스턴스 정책이 두 번째 세션까지 막는지, 작업 등록·회수와 유휴 종료 후 재기동을 시험한다. [작업 로그온 방식](https://learn.microsoft.com/en-us/windows/win32/taskschd/principal-logontype) · [로그온 트리거](https://learn.microsoft.com/en-us/windows/win32/taskschd/logontrigger) |

**VDI 판단.** 비영구 풀은 골든 이미지 또는 IT 배포 계층에 서명 바이너리와 정책을 넣고 재할당 때 같은 순서로 복원한다. FSLogix 같은 프로필 컨테이너가 이동할 수 있으므로 파이프 위치 결정, PID·잠금·캐시, 활성 버전 선택을 로밍 프로필에 의존시키지 않는다. 프로필만 남고 호스트가 바뀐 첫 호출도 새 세션으로 시험한다. 사내 프로필 보존·동시 세션·풀 재설정 방식은 **미확인**이다. [FSLogix FAQ](https://learn.microsoft.com/en-us/fslogix/overview-faq) · [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1)

## 3. IPC와 저장소 신뢰 경계

1. **누가 연결할 수 있는가.** 기본 파이프 보안 서술자는 Everyone과 익명에도 읽기를 부여한다. **판단** — 로컬 이름에 로그온 식별자를 반영하고 생성 시 명시적 DACL로 해당 로그온 SID의 통신 권리만 준다. 클라이언트 권리에 FILE_CREATE_PIPE_INSTANCE가 섞이는 GENERIC_WRITE를 무심코 쓰지 않는다. PIPE_REJECT_REMOTE_CLIENTS를 설정하고 서버의 첫 인스턴스에 FILE_FLAG_FIRST_PIPE_INSTANCE를 요구한다. 이름 충돌 시 두 번째 서버로 합류하지 않는다. [파이프 권한](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) · [CreateNamedPipeW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createnamedpipew)
2. **어느 서버에 보내는가.** 첫 인스턴스 플래그는 생성자 쪽 충돌을 알린다. 기존 서버에 붙는 클라이언트에는 별도 검증이 필요하다. **판단** — cwd·argv를 보내기 전에 연결된 핸들의 소유자, 서버 PID에서 연 프로세스 핸들의 토큰 사용자·로그온·승격 수준과 관리 디렉터리의 승인 이미지 경로를 검증한다. PID 재사용·프로세스 종료·검사 실패는 거부한다. PID 숫자나 자체 보고 버전만으로 승인하지 않는다. Node·셸 표준 API로 이 검증 및 토큰 제한을 구현할 수 있는지는 **미확인**이다. 검증된 네이티브 연결 계층이 없는 클라이언트는 원래 Git으로 진행한다. [GetSecurityInfo와 파이프 소유자](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) · [서버 PID](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getnamedpipeserverprocessid) · [프로세스 식별자 수명](https://learn.microsoft.com/en-us/windows/win32/procthread/process-handles-and-identifiers)
3. **누구의 토큰을 쓰는가.** 서버는 파이프 클라이언트를 가장할 수 있고 클라이언트는 열 때 SECURITY_SQOS_PRESENT로 수준을 제한할 수 있다. **판단** — 서버는 가장하지 않고, 클라이언트는 식별 수준 이하로 제한한다. 같은 로그온의 일반 프로세스는 같은 접근권을 가질 수 있어 DACL로 앱별 인증을 약속할 수 없다. 상주 프로세스가 승격 토큰, 자격 증명, 다른 세션의 데이터 또는 호출자가 갖지 못한 저장소 권한을 제공하지 않도록 한다. Electron은 main에서 IPC 발신 프레임과 요청 형식을 검사하고 renderer에 임의 경로·argv 중계 API를 노출하지 않는다. [파이프 가장](https://learn.microsoft.com/en-us/windows/win32/ipc/impersonating-a-named-pipe-client) · [Electron 보안](https://www.electronjs.org/docs/latest/tutorial/security)
4. **어느 저장소를 여는가.** Git은 다른 소유자의 저장소를 기본적으로 신뢰하지 않으며 safe.directory 예외는 보호된 설정 범위에서만 인정한다. **판단** — 직접 처리는 지원하는 로컬 절대 경로에 한정한다. gitfile·linked worktree·공유 gitdir·submodule·junction을 해석한 실제 대상 모두의 소유권과 위치를 판정할 수 있어야 한다. UNC·장치 경로, 네트워크 대상으로 해석되는 경로, 소유권 미판정, 검사 후 경로 교체를 안전하게 다룰 수 없는 경우는 직접 열지 않는다. safe.directory=*를 추가하지 않는다. 위임은 호출자가 원래 의도한 명령을 자신의 Git 정책으로 실행하는 경로다. [Git safe.directory](https://git-scm.com/docs/git-config#Documentation/git-config.txt-safedirectory) · [gix open 옵션](https://docs.rs/gix/0.91.0/gix/open/struct.Options.html)
5. **무엇이 실행될 수 있는가.** hooks/core.hooksPath는 해당 작업의 hook을, core.fsmonitor는 설정 형태에 따라 hook 또는 내장 모니터를, attributes의 filter는 clean/smudge/process를 선택한다. core.sshCommand는 SSH 전송에, 느낌표 alias는 해당 별칭 호출에 영향을 준다. diff driver·textconv, include/includeIf로 읽은 설정도 검토 대상이다. 설정 키가 존재한다고 모든 조회에서 실행되는 것은 아니다. **판단** — 명령·옵션을 정확히 허용하고, 해당 경로의 유효 설정과 속성이 외부 프로그램을 요구하거나 의미를 판정할 수 없으면 출력 전 위임한다. 쓰기·네트워크·미지의 alias는 처음부터 호출자가 실행한다. [Git 설정](https://git-scm.com/docs/git-config) · [속성과 필터](https://git-scm.com/docs/gitattributes) · [hooks](https://git-scm.com/docs/githooks)
6. **gix 방어의 적용 범위.** R3 대상 gix의 open 옵션에는 신뢰 수준별 권한, bail_if_untrusted, filter_config_section, 관련 저장소 구성 옵션이 있다. **판단** — 소유권에 따른 판정을 유지하고 축소 신뢰 저장소를 거부한다. 강제 Full 신뢰를 주지 않는다. 설정·환경·Git 설치 탐색 권한과 실제 사용하는 status/diff API를 함께 점검한다. 설정을 생략하면 Git 의미가 달라지는 요청도 위임한다. 신뢰한 소유자의 저장소도 외부 실행·과도한 메모리 사용에 안전하다고 간주하지 않는다. 외부 helper 사용 설정 fixture에서 직접 처리 자식 0건과 저장소 쓰기 0건을 OS 이벤트로 검증한다. 요청 크기·동시 연결·출력·실행시간에 한도를 두고 클라이언트가 사라지면 작업을 해제한다. [gix Options](https://docs.rs/gix/0.91.0/gix/open/struct.Options.html) · [gix Permissions](https://docs.rs/gix/0.91.0/gix/open/struct.Permissions.html) · [R3](R3-rust-git-libs.md)

## 4. 배포·갱신·롤백

**판단 — 반입 단위를 고정한다.** 대상 아키텍처의 gitd.exe, 해당 고객이 쓰는 클라이언트, 서명된 목록·해시, 라이선스·SBOM, 호환 Git 범위와 제거 절차를 한 릴리스로 승인받는다. 단일 exe 제공은 데몬에 한정한다. 깨끗한 오프라인 이미지에서 런타임 DLL, 인증서 체인, 기존 Git과 helper까지 확인한다. 연결 구역에서 승인된 버전을 수집·검증한 뒤 사내 미러 또는 반입 매체로 옮기고 설치 전 재검증한다. 데몬은 패키지를 내려받지 않는다. [WinGet download](https://learn.microsoft.com/en-us/windows/package-manager/winget/download) · [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) · [Git for Windows 구성](https://gitforwindows.org/git-wrapper.html)

| 배포 선택 | 적합 조건과 비용(판단) |
|---|---|
| MSI + 사내 포털/이미지 | IT가 보호 경로, 설치 범위, 탐지·복구·제거와 배포 그룹을 통제할 때 적합하다. VDI는 이미지 교체 후 재검증한다. 설치 권한과 일반 사용자 실행 권한을 따로 시험한다. [Windows Installer](https://learn.microsoft.com/en-us/windows/win32/msi/windows-installer-portal) |
| WinGet + 사내 소스 | 관리 단말에서 클라이언트와 승인된 소스가 제공될 때 MSI 등을 전달하는 채널이다. 폐쇄망에서는 외부 소스 조회 없이 내부 설치 파일과 의존성이 모두 해결되는지 검증한다. 포털이 같은 MSI를 배포하면 별도 포맷이 필요 없다. [소스 관리](https://learn.microsoft.com/en-us/windows/package-manager/winget/source) · [오프라인 패키지 확보](https://learn.microsoft.com/en-us/windows/package-manager/winget/download) |
| Electron에 동봉 | 앱·데몬을 함께 검증하고 되돌리기 쉽다. 앱별 복사본, 업데이트 때 다른 클라이언트가 쓰는 데몬과 충돌할 가능성, 앱 종료 뒤 helper 수명을 관리해야 한다. 앱 전용이면 설치본별 종단점을 분리한다. [Electron 배포](https://www.electronjs.org/docs/latest/tutorial/application-distribution) · [설계](../DESIGN.md) |
| 공용 데몬 별도 설치 | 여러 앱·셸이 같은 관리 경로와 서명을 사용하고 패치를 독립 배포할 수 있다. 담당 팀, 지원 프로토콜 범위, 구형 앱 지원 기간과 호환 시험이 필요하다. 복수 소비자를 대상으로 하는 현재 설계의 우선 후보이다. [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1) |

**판단 — 갱신은 실행 중 파일을 덮어쓰지 않는 순서로 한다.** 새 버전을 별도 보호 디렉터리에 준비해 검증 → 신규 요청을 잠시 Git으로 전환 → 진행 중 읽기를 끝내고 기존 세션별 데몬 종료 → 관리자가 활성 버전을 전환 → 표준 사용자로 연결·읽기·위임 확인. Windows Installer는 사용 중인 파일 때문에 재시작이 필요한 상황에서 Restart Manager와 연동할 수 있다. 다른 VDI 사용자의 앱을 강제 종료하지 않고, 사용 중인 구버전 정리는 뒤로 미룬다. 기동·협상 실패 시 승인된 이전 버전을 재선택하고 취약점으로 철회된 버전밖에 없으면 Git 전용 모드를 유지한다. [Restart Manager](https://learn.microsoft.com/en-us/windows/win32/rstmgr/about-restart-manager) · [App Control 규칙](https://learn.microsoft.com/windows/security/application-security/application-control/app-control-for-business/design/select-types-of-rules-to-create)

**판단 — 신원 확인 뒤, 경로 전송 전에 프로토콜 호환성을 확인한다.** 주 버전별 종단점 또는 공통 인사 프레임에 지원 버전·기능을 명시한다. 양쪽이 이해하는 명령만 전송하고, 구 클라이언트↔신 데몬과 역조합, 업데이트 중 재접속, 롤백 후 재접속을 시험한다. 앱 버전 문자열 일치에 의존하면 독립 업데이트가 어렵다. [현행 프레임 계약](../DESIGN.md) · [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1)

## 5. 공급망과 라이선스

**판단 — 소스 반입에서 서명까지 추적한다.** 승인 커밋과 Cargo.lock으로 cargo vendor --locked를 실행해 registry·Git 의존 소스와 Cargo가 출력한 source replacement 설정을 반입한다. rustc/Cargo, target, MSVC·Windows SDK·링커, 빌드 스크립트가 쓰는 네이티브 입력과 기능 플래그도 별도 고정한다. 빈 캐시·네트워크 차단 빌더에서 cargo build --release --frozen으로 빌드한다. Cargo 오프라인 옵션만으로 별도 build.rs 프로세스의 통신까지 차단된다고 간주하지 않는다. [Cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html) · [Cargo build](https://doc.rust-lang.org/cargo/commands/cargo-build.html) · [빌드 스크립트](https://doc.rust-lang.org/cargo/reference/build-scripts.html)

**판단 — 릴리스 증빙을 분리한다.** cargo-audit로 Cargo.lock을 승인·반입한 RustSec DB 스냅샷에 대조하고, cargo-deny로 라이선스 허용 범위·출처·금지 의존성을 검사한다. DB 커밋·갱신일, 예외의 소유자·만료, 다음 재검사 일정을 기록한다. Windows 대상·기능 조합으로 CycloneDX 또는 SPDX SBOM을 만들고 실제 설치 파일의 DLL, 동봉 Git/Electron 등 Cargo 밖 구성요소와 대조한다. GHES 의존성 그래프 SBOM은 보조 증빙이며 사용 가능 여부는 설치 버전·설정 확인이 필요하다. [RustSec](https://github.com/rustsec/rustsec/tree/main/cargo-audit) · [cargo-deny](https://embarkstudios.github.io/cargo-deny/) · [CycloneDX Cargo](https://github.com/CycloneDX/cyclonedx-rust-cargo) · [GitHub Enterprise Server SBOM API](https://docs.github.com/en/enterprise-server@3.21/rest/dependency-graph/sboms)

**판단 — 재현성의 판정 대상은 서명 전 PE다.** 독립된 깨끗한 빌더 두 곳에서 같은 입력으로 빌드해 해시를 대조한다. 다르면 경로·시간·링커·네이티브 산출물 차이를 조사하고 일치 전까지 ‘재현 확인’으로 표시하지 않는다. 서명·타임스탬프 뒤에는 최종 배포물의 해시와 서명 전 해시를 같은 릴리스 기록에 묶는다. 이 프로젝트 Windows 빌드의 비트 단위 재현 여부는 **미확인**이다. [재현 가능한 빌드의 정의](https://reproducible-builds.org/docs/definition/) · [Authenticode 타임스탬프](https://learn.microsoft.com/en-us/windows/win32/seccrypto/time-stamping-authenticode-signatures)

| 구성 | 확인된 조건과 제품화 판단 |
|---|---|
| gix를 Rust exe에 링크 | gix 선언은 MIT OR Apache-2.0이다. **판단** — 선택한 조건에 맞게 저작권·허가문 또는 Apache 라이선스와 해당 고지·변경 표시를 포함한다. 전이 의존성과 번들 네이티브 코드는 각각 검사한다. [gix manifest](https://github.com/GitoxideLabs/gitoxide/blob/main/gix/Cargo.toml) · [MIT](https://opensource.org/license/mit) · [Apache §4](https://www.apache.org/licenses/LICENSE-2.0) |
| libgit2로 확장 | GPLv2에 컴파일된 라이브러리의 결합·배포를 허용하는 linking exception이 있다. 다른 측면의 GPL 조건, 수정한 libgit2와 별도 배포, 번들 제3자 라이선스는 남는다. **법무 판단** — 실제 배포 형태와 수정 범위를 COPYING에 대조한다. [libgit2 COPYING 및 예외 원문](https://github.com/libgit2/libgit2/blob/main/COPYING) |
| 설치된 Git을 자식 프로세스로 호출 | Git 자체는 GPLv2이다. FSF는 독립 프로그램 간 통상적인 명령행·파이프 통신과 밀접한 내부 자료구조 교환을 구별한다. **판단** — 현행대로 사용자가 이미 설치한 Git에 CLI로 위임하고 Git 코드를 링크하지 않는 구조를 기록한다. 프로세스 경계만으로 모든 법적 결론이 정해지지는 않는다. [Git COPYING](https://github.com/git/git/blob/master/COPYING) · [FSF 결합 기준](https://www.gnu.org/licenses/gpl-faq.html#MereAggregation) |
| Git for Windows까지 함께 반입·재배포 | **법무 판단** — 동일 법인 내부 사용과 계열사·외주사·고객에게 사본을 제공하는 경우를 구분한다. 외부에 바이너리를 배포하면 Git 자체의 라이선스 고지와 GPLv2 §3의 대응 소스 제공 방법, 함께 실린 구성요소별 의무를 확인한다. 프로세스로 호출하는 자체 앱의 판단과 Git 사본 배포 의무를 따로 기록한다. [Git COPYING](https://github.com/git/git/blob/master/COPYING) · [FSF 사내 사용 FAQ](https://www.gnu.org/licenses/gpl-faq.html#InternalDistribution) · [Git for Windows 설치본](https://gitforwindows.org/making-an-installer.html) |

## 6. 운영과 회귀 검출

- **판단 — 진단 기본값.** 로컬에 빌드·프로토콜 버전, 명령 분류, route, 실패 이유 코드, 소요 시간, 바이트 수, 활성 요청 수만 남긴다. cwd·argv·환경·사용자명·원격 URL·stdout/stderr·Git 객체 내용은 기본 수집에서 뺀다. 이벤트 열람 ACL, 크기·보존 기간, 삭제·지원 번들 반출 승인자를 정한다. OS 감사에는 별도로 명령행이 남을 수 있으므로 테스트 fixture와 승인된 수집 창을 사용한다. [Windows 4688](https://learn.microsoft.com/en-us/windows/security/threat-protection/auditing/event-4688) · [Sysmon](https://learn.microsoft.com/en-us/sysinternals/downloads/sysmon)
- **판단 — 장애 시 사용자 결과.** 연결 실패에는 한정된 기동·재접속만 허용한다. 시간 초과, 신원·버전 불일치, 과부하, 명시적 fallback은 원래 cwd·환경·stdio로 승인 Git을 한 번 호출한다. 읽기 결과를 크기 제한 내에서 종료 프레임까지 보류하면 중간 EOF에도 버리고 재실행할 수 있다. 이미 출력한 뒤에는 실패를 알리고 자동 재출력하지 않는다. 쓰기·인증·네트워크 요청은 처음부터 호출자에서 단 한 번 실행한다. 반복 장애 때는 재기동을 잠시 중단한다. IT 비활성 정책을 최우선으로 확인하고 사용자도 직접 Git을 선택할 수 있게 한다. 끈 상태에서 파이프 연결·자동 기동이 0건인지 시험한다. [설계](../DESIGN.md) · [이슈 #1 장애 검토](https://github.com/kywoo26/gitd-lab/issues/1)
- **판단 — 상시 대조 모드.** CI에서는 확정된 fixture 전체, 승인된 파일럿에서는 읽기만 표본 대조한다. 같은 유효 환경·Git 버전과 동등한 저장소 스냅샷에서 stdout·stderr 각각의 원시 바이트와 종료 코드를 비교한다. 두 실행 사이 저장소 변경이 감지되면 비교 불능으로 기록한다. 정상 대조에서 차이가 나면 사용자에게 기준 Git 결과를 주고 명령 형태·빌드별 직접 처리를 중단할 수 있게 한다. 쓰기나 외부 실행을 유발하는 명령을 이중 실행하지 않는다. 불일치 원문은 자동 반출하지 않고 실패 건수는 유지하며 그 시간은 성능 표에서 제외한다. [설계의 동등성 기준](../DESIGN.md) · [이슈 #1 대조 설계](https://github.com/kywoo26/gitd-lab/issues/1)
- **판단 — 성능 판정.** 같은 상주 Node에서 가장 빠른 동등 기능의 실제 Git(C0)과 파이프(C1)에 같은 호출열·동시성을 재생한다. 신규 세션 첫 호출, 준비 후 반복, 세션 전체 지연의 중앙값·꼬리와 표본 수를 기록한다. 전체 호출을 분모로 직접 성공·위임·불일치·비교 불능·장애 건수와 위임 포함 시간을 낸다. 별도 진단 반복에서 프로세스 트리, 파일 열기, CPU·메모리·핸들 증가, repack 뒤 핸들 해제를 본다. Defender 환경이라면 IT가 성능 분석기 결과를 함께 해석한다. 일반 PC·폐쇄망 VDI, 서명·정책 상태별로 결과를 보존한다. [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1) · [Defender 성능 분석기](https://learn.microsoft.com/en-us/defender-endpoint/performance-analyzer-reference) · [R4](R4-windows-interception.md)

## 7. 보안 심의 제출물

다음은 **판단**에 따른 제출 초안이다. 실제 사내 양식과 승인권자는 **미확인**이다. Microsoft SDL의 위협 모델링 절차에 따라 자산·경계·완화를 연결하고, 각 시험에 빌드 해시, 정책·OS, 기대/관측 결과와 담당자를 붙인다. [Microsoft SDL 위협 모델링](https://www.microsoft.com/en-us/securityengineering/sdl/threatmodeling)

| 제출물 | 검토자가 판정할 증빙 |
|---|---|
| 데이터 흐름과 위협 모델 | Electron renderer → main/셸 → 로컬 파이프 → gitd → 로컬 저장소 → 응답, 위임 시 호출자 → Git → 사내 GHES/프록시를 별도 화살표로 표시. 자산은 코드·경로·자격 증명·서명 키. 서버 사칭, 타 세션 접근, 권한 대행, 자원 고갈, 로그 유출, 변조된 업데이트에 각각 방어·잔여 위험·소유자를 매핑한다. [설계](../DESIGN.md) · [SDL](https://www.microsoft.com/en-us/securityengineering/sdl/threatmodeling) |
| 권한과 통신 목록 | 설치자·업데이터·데몬·호출자별 토큰, 설치·로그·저장소 ACL, 파이프 권리와 SQOS, 자식과 네트워크 목적지를 명시한다. 표준 사용자로 실행하고 직접 처리 중 외부 연결·자식·저장소 쓰기가 없다는 관측을 첨부한다. [파이프 보안](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) · [Sysmon](https://learn.microsoft.com/en-us/sysinternals/downloads/sysmon) |
| 경계와 장애 시험 | 다른 사용자, 같은 계정의 다른 로그온, 원격 클라이언트 거부, 소유자 불일치·선점·동시 기동, 승격 호출자, 지원하지 않는 저장소 설정, 과대·부분 프레임, 중간 EOF, 업데이트 중 요청을 시험한다. 거부 시 cwd 전송 전 중단 여부와 호출자가 받은 최종 결과까지 남긴다. [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1) · [파이프 가장](https://learn.microsoft.com/en-us/windows/win32/ipc/impersonating-a-named-pipe-client) |
| 반입·릴리스·사후 대응 | 서명 검증 기록, 정책 감사 로그, 공급망 명세·법무 검토, 취약점 처리 기한, 지원 팀, 비활성화·철회·롤백·제거 리허설, 폐쇄망 신규 이미지 결과를 첨부한다. 고객 데이터가 없는 오탐 신고 표본과 성능/정확성 결과를 함께 낸다. [App Control](https://learn.microsoft.com/windows/security/application-security/application-control/app-control-for-business/design/select-types-of-rules-to-create) · [RustSec](https://rustsec.org/) · [Restart Manager](https://learn.microsoft.com/en-us/windows/win32/rstmgr/about-restart-manager) |

## 종합 판단

| 지금 설계에 반영할 계약 | 제품화 때 확정할 구현·운영 | 현 설계의 걸림돌과 대안 |
|---|---|---|
| 같은 호스트·로그온·표준 권한당 하나 | VDI 풀별 이미지·트리거·유휴 시간 | ‘사용자당 하나’로는 같은 계정의 복수 세션을 설명할 수 없다. 로그온 단위로 이름·수명·DACL을 맞춘다. [설계](../DESIGN.md) · [Microsoft](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) |
| 서버·클라이언트 신뢰 확인 후에만 요청, 로컬 전용 | 서명 정책, IT 승인 경로, 네이티브 바인딩 패키징 | #1의 ‘지원 안 되면 한계 기록’과 의존성 없는 클라이언트 목표가 충돌한다. 핸들 검증이 가능한 클라이언트부터 켜고 나머지는 Git을 사용한다. [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1) · [서버 PID API](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getnamedpipeserverprocessid) |
| 직접 처리의 경로·소유권·설정·외부 실행 금지 기준 | 검증된 명령과 저장소 형식 확대 | 구조도의 ‘gitd → 진짜 git’ 및 R3의 과거 제안은 최신 라우터 설명과 다르다. 시험용 대행 경로가 제품 빌드에 들어가지 않게 하고 실제 실행은 호출자가 맡는다. [설계](../DESIGN.md) · [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1) |
| 프로토콜 협상, 동시성·프레임 한도, 종료 전 장애 계약 | MSI·포털·사내 WinGet 선택과 배포 그룹 | 연결마다 스레드와 무제한 스트리밍으로는 자원 한도·중간 장애 복구를 약속하기 어렵다. 한도 초과 시 출력 전 위임하고 버전 불일치 때도 정상 Git으로 진행한다. [설계](../DESIGN.md) · [Restart Manager](https://learn.microsoft.com/en-us/windows/win32/rstmgr/about-restart-manager) |
| 우선 적용되는 끄기 스위치, 최소 진단 필드, 바이트 대조·성능 분모 | 보존 기간·대조 표본율·운영 담당과 대응 기한 | ‘설정 파일·자동 업데이트 없음’은 유지할 수 있다. 모든 호출자에 공통인 비활성 계약과 관리 설치 경로만 먼저 정한다. [설계](../DESIGN.md) · [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1) |
| 빌드 입력·기능·제3자 구성과 서명 전후 해시를 식별 | 서명 서비스·반입 파이프라인, SBOM 자동화와 법무 승인 | 단일 exe도 빌드·라이선스 입력은 여럿이다. 릴리스에서 역추적할 식별자를 먼저 남긴다. [Cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html) · [gix manifest](https://github.com/GitoxideLabs/gitoxide/blob/main/gix/Cargo.toml) |

### 사내에서 먼저 확인할 질문

| 담당 | 답과 함께 요청할 자료(판단) |
|---|---|
| 보안 운영 | PC와 VDI별 EDR·AV 제품, 강제/감사 중인 AppLocker·App Control 정책은 무엇인가? 제외 없이 서명·미서명 비교가 가능한 승인 시험군과 경보 판정 담당자가 있는가? [App Control](https://learn.microsoft.com/windows/security/application-security/application-control/app-control-for-business/design/select-types-of-rules-to-create) |
| PKI·망 운영 | 허용 CA·코드 서명 서비스·타임스탬프 및 폐쇄망 폐기 상태 검증 방식은 무엇인가? 만료·키 회수·신구 인증서 중첩 때 정책 배포를 누가 맡는가? [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) |
| VDI·단말 관리 | 풀마다 OS·아키텍처·동시 로그온·세션 시간 제한·로밍 대상은 무엇인가? 보호 설치 경로와 골든 이미지·MSI·포털·WinGet 중 승인 채널은 무엇이며 복원·롤백은 누가 하는가? [FSLogix](https://learn.microsoft.com/en-us/fslogix/overview-faq) · [WinGet](https://learn.microsoft.com/en-us/windows/package-manager/winget/source) |
| 개발 플랫폼 | 조직 표준 Git for Windows 경로·버전·helper·LFS·fsmonitor와 네트워크 홈·공유 저장소 사용 범위는? 표준 Electron/Node·셸에서 검증된 파이프 연결 모듈 반입이 가능한가? [Git for Windows](https://gitforwindows.org/git-wrapper.html) · [R3](R3-rust-git-libs.md) |
| 공급망·법무 | GHES 버전, 내부 Cargo·도구 미러, RustSec DB 반입 주기, SBOM 포맷과 감사 예외 승인자는? 계열사·협력사 VDI도 배포 대상이며 Git까지 동봉하는가? [GHES SBOM](https://docs.github.com/en/enterprise-server@3.21/rest/dependency-graph/sboms) · [GPL FAQ](https://www.gnu.org/licenses/gpl-faq.html#InternalDistribution) |
| 개인정보·지원 | 이벤트·덤프·저장소 경로의 열람·보존·반출 범위는? 장애 시 강제 비활성 정책을 폐쇄망까지 누가 언제 전달하며, 어떤 정확성·성능 결과로 재활성화하는가? [프로세스 감사 데이터](https://learn.microsoft.com/en-us/windows/security/threat-protection/auditing/event-4688) · [이슈 #1](https://github.com/kywoo26/gitd-lab/issues/1) |
