# gitd-lab

보안 프로그램이 프로세스 생성과 파일 열기에 끼어드는 Windows 환경에서는 `git` 한 번 부르는 비용이 크다. 이 저장소는 그 비용을 줄이는 구조(상주 데몬, 프로세스를 띄우지 않는 클라이언트, git 내장 데몬 활용, 설정 튜닝)를 Rust 시제품으로 만들고, native git과 A/B로 비교한다.

- 최종 보고서: <https://kywoo26.github.io/gitd-lab/> (원본은 [`docs/report/`](docs/report/))
- 설계와 전송 규약: [`docs/DESIGN.md`](docs/DESIGN.md), [`docs/PROTOCOL.md`](docs/PROTOCOL.md)
- 사내 PC에서 재는 법: [`docs/FIELD-GUIDE.md`](docs/FIELD-GUIDE.md)
- 조사: [`docs/research/`](docs/research/)
- 작업 규칙: [`AGENTS.md`](AGENTS.md)
- 검사: `cargo xtask check`

실험 저장소다. 수치와 결론은 위의 최종 보고서에 모았다.

## 받아서 실행하는 법

1. [Actions의 release 실행](../../actions/workflows/release.yml)(또는 태그 Release)에서 `gitd-lab-windows-x64.zip`이나 `gitd-lab-linux-x64.tar.gz`를 받아 풀고, 안의 `SHA256SUMS`로 파일을 확인한다(`sha256sum -c SHA256SUMS`, Windows는 `certutil -hashfile <파일> SHA256`로 대조).
2. Windows는 CRT를 정적으로 링크해서 재배포 패키지 없이 뜬다. Linux는 musl 정적 빌드라 glibc 버전과 무관하다. `gitd`(데몬), `gitc`(클라이언트), `gitd-probe`(환경 측정)가 들어 있고, `gitc --version`이나 `gitd-probe --quick`으로 뜨는지 본다.
3. 사용법과 측정 결과 제출은 묶음 안의 `FIELD-GUIDE.md`(있을 때)를 따른다. Node 클라이언트는 `clients/node/`, 의존성 목록은 `DEPENDENCIES.txt`다. 출처는 `gh attestation verify <묶음> -R kywoo26/gitd-lab`로 확인한다.

## License

MIT OR Apache-2.0
