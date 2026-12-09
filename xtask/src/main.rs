//! Repository checks. `cargo xtask check` is what CI runs.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::process::{Command, ExitCode};

const USAGE: &str = "usage: cargo xtask check";

/// The steps of `cargo xtask check`, in the order they run.
const CHECK_STEPS: &[(&str, &[&str])] = &[
    ("fmt", &["fmt", "--all", "--check"]),
    (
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
    ),
    ("test", &["test", "--workspace", "--locked"]),
];

fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"))
}

fn check() -> io::Result<ExitCode> {
    let mut err = io::stderr().lock();
    for (name, args) in CHECK_STEPS {
        writeln!(err, "xtask: {name}")?;
        let status = Command::new(cargo()).args(*args).status()?;
        if !status.success() {
            writeln!(err, "xtask: {name} failed ({status})")?;
            return Ok(ExitCode::FAILURE);
        }
    }
    writeln!(err, "xtask: check ok")?;
    Ok(ExitCode::SUCCESS)
}

fn run() -> io::Result<ExitCode> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command] if command == "check" => check(),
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
    use super::CHECK_STEPS;

    #[test]
    fn check_runs_fmt_then_clippy_then_test() {
        let names: Vec<_> = CHECK_STEPS.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["fmt", "clippy", "test"]);
    }
}
