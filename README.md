# gitd-lab

보안 프로그램이 프로세스 생성과 파일 열기에 끼어드는 Windows 환경에서는 `git` 한 번 부르는 비용이 크다. 이 저장소는 그 비용을 줄이는 구조(상주 데몬, 프로세스를 띄우지 않는 클라이언트, git 내장 데몬 활용, 설정 튜닝)를 Rust 시제품으로 만들고, native git과 A/B로 비교한다.

- 조사: [`docs/research/`](docs/research/)
- 작업 규칙: [`AGENTS.md`](AGENTS.md)
- 검사: `cargo xtask check`

실험 저장소다. 수치와 결론은 `docs/REPORT.md`에 모은다.

## License

MIT OR Apache-2.0
