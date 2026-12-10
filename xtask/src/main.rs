//! Repository checks. `cargo xtask check` runs the full suite; `cargo xtask quick`
//! skips integration tests for feedback while editing. Windows CI runs the
//! client and daemon tests in parallel with the rest of the workspace.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::process::{Command, ExitCode};

const USAGE: &str = "usage: cargo xtask <check [--windows-workspace]|quick>";

type Step = (&'static str, &'static [&'static str]);

const FMT: Step = ("fmt", &["fmt", "--all", "--check"]);
const CLIPPY: Step = (
    "clippy",
    &[
        "clippy",
        "--workspace",
        "--all-targets",
        "--locked",
        "--",
        "-D",
        "warnings",
    ],
);

/// Everything, including integration tests that run real git.
const CHECK_STEPS: &[Step] = &[FMT, CLIPPY, ("test", &["test", "--workspace", "--locked"])];

/// CI runs the excluded packages in their own Windows jobs.
const WINDOWS_WORKSPACE_STEPS: &[Step] = &[
    FMT,
    CLIPPY,
    (
        "test",
        &[
            "test",
            "--workspace",
            "--locked",
            "--exclude",
            "gitc",
            "--exclude",
            "gitd",
        ],
    ),
];

/// Unit tests only: no temp repositories, no child processes.
const QUICK_STEPS: &[Step] = &[
    FMT,
    CLIPPY,
    (
        "unit-test",
        &["test", "--workspace", "--locked", "--lib", "--bins"],
    ),
];

fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"))
}

fn run_steps(label: &str, steps: &[Step]) -> io::Result<ExitCode> {
    let mut err = io::stderr().lock();
    for (name, args) in steps {
        writeln!(err, "xtask: {name}")?;
        let status = Command::new(cargo()).args(*args).status()?;
        if !status.success() {
            writeln!(err, "xtask: {name} failed ({status})")?;
            return Ok(ExitCode::FAILURE);
        }
    }
    writeln!(err, "xtask: {label} ok")?;
    Ok(ExitCode::SUCCESS)
}

fn run() -> io::Result<ExitCode> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command] if command == "check" => run_steps("check", CHECK_STEPS),
        [command, group] if command == "check" && group == "--windows-workspace" => {
            run_steps("check --windows-workspace", WINDOWS_WORKSPACE_STEPS)
        }
        [command] if command == "quick" => run_steps("quick", QUICK_STEPS),
        _ => Err(io::Error::other(USAGE)),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CHECK_STEPS, QUICK_STEPS};

    fn names(steps: &[super::Step]) -> Vec<&'static str> {
        steps.iter().map(|(name, _)| *name).collect()
    }

    #[test]
    fn check_runs_fmt_then_clippy_then_all_tests() {
        assert_eq!(names(CHECK_STEPS), ["fmt", "clippy", "test"]);
    }

    #[test]
    fn quick_skips_integration_tests() {
        assert_eq!(names(QUICK_STEPS), ["fmt", "clippy", "unit-test"]);
        let (_, args) = QUICK_STEPS[2];
        assert!(args.contains(&"--lib") && args.contains(&"--bins"));
    }
}
