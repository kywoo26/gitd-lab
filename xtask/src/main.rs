//! 이 저장소의 검사 명령이다. git hook, CI, agent가 모두 이 subcommand를 부른다.
//! 사용법: `cargo xtask <subcommand>`. 인자 없이 실행하면 단계별 검사와 subcommand 목록이 나온다.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "검사 결과를 터미널에 보이는 것이 xtask의 일이다"
)]

mod checks;
mod git;
mod hooks;
mod setup;

use std::env;
use std::path::Path;
use std::process::ExitCode;

use checks::Outcome;

/// Rust 빌드 입력과 관계없이 commit에 들어가는 파일을 검사한다.
const PRE_COMMIT_INDEX: &[&str] = &["typos"];
/// Rust 빌드 입력을 바꾼 commit에서만 돈다. 파일과 stage 상태를 바꾸지 않는다.
const PRE_COMMIT: &[&str] = &["fmt-check", "lint"];
/// commit에 의존성 설정(`hooks::MANIFEST_PATHS`)이 있을 때만 commit hook이 더 돌리는 검사.
const PRE_COMMIT_IF_MANIFEST: &[&str] = &["advisories"];
/// push hook이 돌리는 검사. 전체 시험은 `check`에서 돈다.
const PRE_PUSH: &[&str] = &["unit", "doc", "deny"];
/// 작업을 마칠 때와 CI가 돌리는 검사. 커밋하지 않은 작업도 이것으로 검사한다. advisories는
/// 코드가 그대로여도 새 공지로 실패하므로 CI의 따로 둔 workflow가 돌린다.
const CHECK: &[&str] = &["typos", "fmt-check", "lint", "hack", "test", "doc", "deny"];
/// Windows CI. gitc와 gitd의 시험은 따로 둔 job이 돌린다.
const CHECK_WINDOWS: &[&str] = &["typos", "fmt-check", "lint", "hack", "test-windows"];
/// 편집 중에 돌리는 빠른 검사.
const QUICK: &[&str] = &["fmt-check", "lint", "unit"];

const USAGE: &str = "\
usage: cargo xtask <subcommand>
  setup        once per clone: turn on the git hooks and check tool versions
  quick        while editing: format check, clippy and unit tests
  check        before reporting work and in CI. Also checks uncommitted work
  check --windows-workspace
               Windows CI: gitc and gitd tests run in their own jobs
  pre-commit   commit hook: run checks without editing or staging files
  pre-push     push hook, or check HEAD by hand when no build input is uncommitted
  fmt          rewrite formatting across the workspace without staging
  typos        check spelling across the repository (commit hook: staged files only)
  hack         check each crate's feature combinations in isolation
  test         workspace tests with nextest, then doctests with cargo
  test-windows same as test, excluding gitc and gitd
  one check:   fmt-check, lint, unit, doc, deny, advisories
Manual only:
  mutants <crate>  test mutations in one workspace member (exit 2 for missed mutants)
  fuzz             test request and frame readers for 60 seconds on Linux (nonzero exit on failure)
  llvm-cov         report workspace test coverage
cargo xtask runs with --locked. If Cargo.lock does not match Cargo.toml, every subcommand fails first.";

fn main() -> ExitCode {
    // 어느 폴더에서 부르든 workspace 루트에서 돈다. git pathspec과 출력하는 경로가 그 기준이다.
    // 실행할 때 cargo run이 주는 값을 읽는다. compile할 때의 값(env!)은 target dir을 함께 쓰는
    // 다른 clone에서 그 binary를 다시 쓰면 처음 build한 clone을 가리킨다.
    if let Some(dir) = env::var_os("CARGO_MANIFEST_DIR") {
        let root = Path::new(&dir).parent().unwrap_or(Path::new("."));
        if let Err(err) = env::set_current_dir(root) {
            eprintln!("failed: could not change to the workspace root: {err}");
            return ExitCode::FAILURE;
        }
    }
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if args.is_empty() {
        print_stages();
        return ExitCode::SUCCESS;
    }
    if args != ["setup"] {
        setup::warn_if_hooks_off();
    }
    let outcome = match args.as_slice() {
        ["setup"] => setup::setup(),
        ["pre-commit"] => finish("pre-commit", hooks::pre_commit()),
        // git은 원격 이름과 URL을 주고, 손으로 부를 때는 인자가 없다.
        ["pre-push", hook_args @ ..] if matches!(hook_args.len(), 0 | 2) => {
            finish("pre-push", hooks::pre_push(hook_args))
        }
        ["check"] => finish("check", checks::run_all(CHECK)),
        ["check", "--windows-workspace"] => {
            finish("check --windows-workspace", checks::run_all(CHECK_WINDOWS))
        }
        ["quick"] => finish("quick", checks::run_all(QUICK)),
        ["mutants"] => {
            eprintln!("usage: cargo xtask mutants <crate>");
            Err(())
        }
        ["mutants", package] => return checks::mutants(package),
        ["fuzz"] if !cfg!(target_os = "linux") => {
            eprintln!("failed fuzz: this project configures nightly and libFuzzer only on Linux");
            Err(())
        }
        ["fuzz"] => {
            // mise의 cargo-fuzz가 빌드된 musl 대신 현재 Rust의 host를 쓴다.
            return checks::manual(
                "fuzz",
                &[
                    "run",
                    "protocol",
                    "--dev",
                    "--target=host-tuple",
                    "--",
                    "-max_total_time=60",
                ],
            );
        }
        ["llvm-cov"] => return checks::manual("llvm-cov", &["--workspace", "--locked", "--quiet"]),
        [name] => checks::run_all(&[name]),
        _ => {
            eprintln!("unexpected arguments\n{USAGE}");
            Err(())
        }
    };
    if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// 여러 검사를 묶은 명령은 마지막 줄로 결과를 알린다. 지침이 이 줄을 정상 출력으로 적어 둔다.
fn finish(label: &str, outcome: Outcome) -> Outcome {
    if outcome.is_ok() {
        eprintln!("xtask: {label} ok");
    }
    outcome
}

fn print_stages() {
    println!("{USAGE}");
    for (stage, list) in [
        ("commit hook (staged files)", PRE_COMMIT_INDEX),
        ("commit hook (Rust build inputs only)", PRE_COMMIT),
        (
            "commit hook (manifest changes only)",
            PRE_COMMIT_IF_MANIFEST,
        ),
        ("push hook", PRE_PUSH),
        ("check (CI, before reporting)", CHECK),
        ("check --windows-workspace", CHECK_WINDOWS),
        ("quick", QUICK),
    ] {
        let list = if list.is_empty() {
            "(none)".to_owned()
        } else {
            list.join(" ")
        };
        println!("{stage}: {list}");
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CHECK, CHECK_WINDOWS, PRE_COMMIT, PRE_COMMIT_IF_MANIFEST, PRE_COMMIT_INDEX, PRE_PUSH, QUICK,
    };
    use crate::checks;

    #[test]
    fn every_stage_names_a_known_check() {
        for stage in [
            PRE_COMMIT_INDEX,
            PRE_COMMIT,
            PRE_COMMIT_IF_MANIFEST,
            PRE_PUSH,
            CHECK,
            CHECK_WINDOWS,
            QUICK,
        ] {
            for name in stage {
                assert!(checks::commands_of(name).is_some(), "unknown check {name}");
            }
        }
    }

    #[test]
    fn hooks_only_check_and_leave_full_tests_to_check() {
        assert_eq!(PRE_COMMIT_INDEX, ["typos"]);
        assert_eq!(checks::commands_of("typos"), Some(&[&["typos"][..]][..]));
        assert!(CHECK.contains(&"typos") && CHECK_WINDOWS.contains(&"typos"));
        assert!(
            !PRE_COMMIT.contains(&"fmt"),
            "commit hook must not rewrite files"
        );
        assert!(!PRE_PUSH.contains(&"test"));
        assert!(CHECK.contains(&"test"));
        assert!(CHECK_WINDOWS.contains(&"test-windows"));
        assert!(CHECK.contains(&"hack") && CHECK_WINDOWS.contains(&"hack"));
        for stage in [PRE_COMMIT, PRE_COMMIT_IF_MANIFEST, PRE_PUSH, QUICK] {
            assert!(!stage.contains(&"hack"));
            assert!(!stage.contains(&"typos"));
        }

        for (name, excluded) in [
            ("test", &[][..]),
            (
                "test-windows",
                &["--exclude", "gitc", "--exclude", "gitd"][..],
            ),
        ] {
            let Some([nextest, doctests]) = checks::commands_of(name) else {
                unreachable!("{name} must run two commands");
            };
            assert!(nextest.starts_with(&["cargo", "nextest", "run", "--workspace"]));
            for required in [["--retries", "0"], ["--no-tests", "fail"]] {
                assert!(nextest.windows(2).any(|args| args == required));
            }
            assert_eq!(
                nextest
                    .iter()
                    .skip_while(|arg| **arg != "--exclude")
                    .copied()
                    .collect::<Vec<_>>(),
                excluded
            );
            assert_eq!(
                doctests.strip_prefix(&["cargo", "test", "--doc", "--workspace"]),
                Some(excluded)
            );
        }
    }

    #[test]
    fn unit_skips_integration_tests() {
        let args = checks::commands_of("unit")
            .and_then(|commands| commands.first())
            .copied()
            .unwrap_or_default();
        assert!(args.contains(&"--lib") && !args.contains(&"--bins"));
    }
}
