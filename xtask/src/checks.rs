//! 검사 하나하나의 명령. hook, `check`, `quick`이 이 이름으로 부른다.

mod format;

use std::env;
use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use crate::setup;

pub(crate) type Outcome = Result<(), ()>;
type Commands = &'static [&'static [&'static str]];

/// 검사 이름과 명령 목록. 각 명령의 첫 칸이 `cargo`이면 이 xtask를 부른 cargo로 실행한다.
const CHECKS: &[(&str, Commands)] = &[
    ("typos", &[&["typos"]]),
    ("fmt", &[&["cargo", "fmt", "--all"]]),
    ("fmt-check", &[&["cargo", "fmt", "--all", "--check"]]),
    (
        "lint",
        &[&[
            "cargo",
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--keep-going",
        ]],
    ),
    // workspace를 한꺼번에 빌드하면 다른 member가 켠 의존성 feature가 선언 누락을 가린다.
    (
        "hack",
        &[&[
            "cargo",
            "hack",
            "check",
            "--workspace",
            "--all-targets",
            "--feature-powerset",
            "--locked",
        ]],
    ),
    // library의 단위 시험만 돈다. `tests/`의 통합 시험은 빠진다. `--bins`를 더하면 Cargo가
    // bin만 있는 crate(gitc)의 `tests/` 전용 dev-dependency를 쓰지 않는 의존성으로 보고
    // `build.warnings = "deny"` 때문에 실패한다. bin의 단위 시험은 xtask 것뿐이라 `test`에서 돈다.
    // `-q`는 통과한 시험마다 찍는 줄을 줄이고, `--no-fail-fast`는 처음 실패한 시험 실행 파일에서
    // 멈추지 않고 실패를 모두 보인다.
    (
        "unit",
        &[&[
            "cargo",
            "test",
            "--workspace",
            "--lib",
            "--no-fail-fast",
            "-q",
        ]],
    ),
    (
        "test",
        &[
            &[
                "cargo",
                "nextest",
                "run",
                "--workspace",
                "--status-level",
                "fail",
                "--final-status-level",
                "fail",
                "--show-progress",
                "none",
                "--no-fail-fast",
                "--retries",
                "0",
                "--no-tests",
                "fail",
            ],
            &["cargo", "test", "--doc", "--workspace"],
        ],
    ),
    (
        "test-windows",
        &[
            &[
                "cargo",
                "nextest",
                "run",
                "--workspace",
                "--status-level",
                "fail",
                "--final-status-level",
                "fail",
                "--show-progress",
                "none",
                "--no-fail-fast",
                "--retries",
                "0",
                "--no-tests",
                "fail",
                "--exclude",
                "gitc",
                "--exclude",
                "gitd",
            ],
            &[
                "cargo",
                "test",
                "--doc",
                "--workspace",
                "--exclude",
                "gitc",
                "--exclude",
                "gitd",
            ],
        ],
    ),
    ("doc", &[&["cargo", "doc", "--workspace", "--no-deps"]]),
    // 의존성의 license, 금지 목록, 출처. 설정은 `deny.toml`.
    (
        "deny",
        &[&["cargo", "deny", "check", "licenses", "bans", "sources"]],
    ),
    // RustSec 보안 공지. 공지 DB를 내려받으므로 network가 필요하다.
    ("advisories", &[&["cargo", "deny", "check", "advisories"]]),
];

/// 검사 이름의 명령 목록. 없는 이름이면 None.
pub(crate) fn commands_of(name: &str) -> Option<Commands> {
    CHECKS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, cmd)| *cmd)
}

/// 검사 하나. 성공하면 한 줄, 실패하면 그 명령의 출력을 그대로 보인다.
pub(crate) fn check(name: &str, dir: &Path) -> Outcome {
    let Some(commands) = commands_of(name) else {
        eprintln!("unknown subcommand: {name}\n{}", crate::USAGE);
        return Err(());
    };
    let started = Instant::now();
    commands.iter().try_for_each(|cmd| run(name, cmd, dir)).inspect_err(|()| {
        if name == "fmt-check" {
            eprintln!(
                "To fix formatting differences, run cargo xtask fmt from the workspace root.\n\
                 Check for other people's changes first. This can rewrite unstaged edits but does not stage files.\n\
                 Review the diff, stage only what belongs in this commit and commit unrelated formatting separately."
            );
        }
    })?;
    println!("ok {name} ({:.1}s)", started.elapsed().as_secs_f64());
    Ok(())
}

/// 차례로 돌리고 처음 실패한 검사에서 멈춘다.
pub(crate) fn run_all(names: &[&str]) -> Outcome {
    names.iter().try_for_each(|id| check(id, Path::new(".")))
}

/// git이 hook을 실행할 때 넘기는, 저장소 위치를 정하는 변수.
const HOOK_GIT_VARS: &[&str] = &["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"];

fn prepare(name: &str, cmd: &[&str]) -> Result<Command, ()> {
    let Some((program, args)) = cmd.split_first() else {
        return Err(());
    };
    // 고정한 도구가 없으면 "no such command" 대신 고정한 version의 설치 명령을 보인다.
    if let Some(hint) = setup::missing_tool(cmd) {
        eprintln!("failed {name}: {hint}");
        return Err(());
    }
    // xtask의 CARGO는 stable 실행 파일이다. fuzz만 rustup을 통해 고정한 nightly로 돌린다.
    let mut check = if cmd == ["cargo", "fuzz"] {
        let mut nightly = command("rustup");
        nightly.args(["run", setup::FUZZ_TOOLCHAIN, program]);
        nightly
    } else {
        command(program)
    };
    check.args(args);
    // git이 hook에 넘긴 저장소 위치 변수는 검사에 물려주지 않는다. 시험이 띄운 git이 이 저장소의 index와 worktree를 쓰게 된다.
    for var in HOOK_GIT_VARS {
        check.env_remove(var);
    }
    Ok(check)
}

// --no-deps로 packages를 workspace member로 한정한다. 이름을 모르는 cargo-mutants는
// 경고만 하고 변이 0개로 성공하므로 도구를 부르기 전에 확인한다.
fn is_workspace_member(package: &str) -> io::Result<bool> {
    let out = command("cargo")
        .args(["metadata", "--locked", "--no-deps", "--format-version=1"])
        .stderr(Stdio::inherit())
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(out.status.to_string()));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let members = metadata["packages"]
        .as_array()
        .ok_or_else(|| io::Error::other("missing packages"))?;
    Ok(members.iter().any(|member| member["name"] == package))
}

pub(crate) fn mutants(package: &str) -> ExitCode {
    match is_workspace_member(package) {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("failed mutants: {package:?} is not a workspace member");
            return ExitCode::FAILURE;
        }
        Err(err) => {
            eprintln!("failed mutants: cargo metadata failed for {package:?}: {err}");
            return ExitCode::FAILURE;
        }
    }
    let mut args = vec![
        "-p",
        package,
        "--output",
        ".scratch",
        // TMPDIR이 .scratch 아래여도 시험할 복사본이 자기 안에 다시 복사되지 않게 한다.
        "--gitignore=true",
        "--cargo-arg=--locked",
    ];
    if package == "gitc" {
        // gitc 시험은 옆에 있는 gitd를 띄운다. 기준 시험부터 새 복사본에 두 binary를
        // 함께 빌드하되, 변이마다 돌리는 시험은 gitc 것만으로 한정한다.
        args.extend([
            "--cargo-arg=--package=gitd",
            "--test-tool=nextest",
            "--cargo-test-arg=--filterset=package(gitc)",
            "--cargo-test-arg=--retries=0",
            "--cargo-test-arg=--no-tests=fail",
        ]);
    }
    manual("mutants", &args)
}

/// 수동 도구의 진행 상황과 측정 결과는 성공해도 보인다. missed(2) 등 종료 코드도 그대로 돌려준다.
pub(crate) fn manual(tool: &str, args: &[&str]) -> ExitCode {
    let Ok(mut cargo) = prepare(tool, &["cargo", tool]) else {
        return ExitCode::FAILURE;
    };
    if tool == "llvm-cov" {
        // spawn-tax 시험이 crate 폴더에서 다시 부르는 cargo build도 계측한 파일을
        // 평소 target에 남기지 않도록 두 명령에 같은 절대 경로를 준다.
        let root = match env::current_dir() {
            Ok(root) => root,
            Err(err) => {
                eprintln!("failed {tool}: could not locate the workspace: {err}");
                return ExitCode::FAILURE;
            }
        };
        let target = root.join(".scratch/llvm-cov-target");
        cargo
            .env("CARGO_LLVM_COV_TARGET_DIR", &target)
            .env("CARGO_TARGET_DIR", &target);
    }
    match cargo.args(args).status() {
        Ok(status) => status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from),
        Err(err) => {
            eprintln!("failed {tool}: could not run cargo: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(name: &str, cmd: &[&str], dir: &Path) -> Outcome {
    let mut check = prepare(name, cmd)?;
    let label = if cmd.starts_with(&["cargo", "fmt"]) {
        format::add_modules(&mut check, dir).map_err(|err| {
            eprintln!("failed {name}: could not locate command modules: {err}");
        })?;
        // cargo fmt만 다시 실행하면 추가 경로가 빠진다.
        format!("cargo xtask {name}")
    } else {
        cmd.join(" ")
    };
    match check.current_dir(dir).output() {
        // 금지 목록의 이름이 틀리면 clippy는 `clippy.toml`에 경고만 하고 0으로 끝난다.
        Ok(out)
            if out.status.success()
                && !(name == "lint"
                    && String::from_utf8_lossy(&out.stderr).contains("clippy.toml:")) =>
        {
            Ok(())
        }
        Ok(out) => {
            // 출력 실패는 무시한다. 검사 결과는 아래 줄과 exit code가 말한다.
            let _ = io::stdout().write_all(&out.stdout);
            let _ = io::stderr().write_all(&out.stderr);
            eprintln!("failed {name}: {label}");
            Err(())
        }
        Err(err) => {
            eprintln!("failed {name}: could not run {label}: {err}");
            Err(())
        }
    }
}

/// `cargo`는 이 xtask를 부른 cargo로 실행한다. 그래야 `rust-toolchain.toml`의 toolchain을 쓴다.
pub(crate) fn command(program: &str) -> Command {
    if program == "cargo" {
        Command::new(env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")))
    } else {
        Command::new(program)
    }
}

#[test]
fn mutants_requires_an_exact_workspace_member_name() -> io::Result<()> {
    assert!(is_workspace_member("gitd-proto")?);
    for name in ["", "gitd-prot", "serde_json"] {
        assert!(!is_workspace_member(name)?, "{name:?}");
    }
    Ok(())
}
