@AGENTS.md

## Claude Code에서 검토

- Review 절의 분리된 검토자는 작성 대화를 보지 않은 검토자다. 새 subagent, `/code-review`, 다른 세션이 해당하고, 작성 대화를 물려받는 fork는 해당하지 않는다. 무엇으로 검토할지는 변경을 보고 고른다.
- `/code-review`의 max와 ultra는 사용자가 요청한 검토에만 쓴다. level을 적지 않으면 지난번에 적은 level을 다시 쓴다.
- subagent나 `/code-review`의 판정은 작성 세션이 고치지 않고 PR 댓글로 옮기고, 검토 수단과 실제로 돈 level을 한 줄 적는다.
- 지침 파일(`AGENTS.md`, `CLAUDE.md`, skill, `.claude/rules/`)을 바꾸는 PR은 검토와 별개로 `/claude-api prompt-audit`으로 바꾼 파일을 점검하고, 찾은 것과 처리를 PR에 남긴다.

## Claude Code에서 편집

- rust-analyzer LSP plugin이 켜져 있으면 편집할 때마다 diagnostics가 붙는다. 참고로만 쓰고, 통과 여부는 AGENTS.md의 Verifying your work 기준으로 판단한다. diagnostics는 `cargo check`까지라 clippy lint와 시험 결과가 없다.

## Claude Code에서 지침 키우기

- 하위 폴더에 `AGENTS.md`를 두면 같은 폴더에 `@AGENTS.md` 한 줄의 `CLAUDE.md`도 둔다. 루트에 `CLAUDE.md`가 있으면 Claude Code는 기본으로 `CLAUDE.md`만 읽는다.
- 무엇을 지침, skill, subagent, hook 가운데 어디에 둘지 정하거나 skill, subagent, hook을 새로 만들 때는 먼저 해당하는 공식 문서 page를 읽는다: `memory`(지침 파일에 넣을 것과 뺄 것), `features-overview`(무엇을 어디에 둘지), `skills`, `sub-agents`, `hooks-guide`, `permissions`, `model-config`(모델과 effort가 정해지는 순서). 원문은 page 이름에 `.md`를 붙여 받는다(예: `https://code.claude.com/docs/en/memory.md`). page 목록은 `https://code.claude.com/docs/llms.txt`에 있다.
