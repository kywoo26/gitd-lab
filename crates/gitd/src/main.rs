//! The `gitd` daemon and `--stdio` helper binary.

use std::io::{self, Write as _};
use std::process::ExitCode;

fn run() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => gitd::run(),
        [arg] if arg == "--stdio" => gitd::run_stdio(),
        _ => Err(io::Error::other("usage: gitd [--stdio]")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "gitd: {error}");
            ExitCode::FAILURE
        }
    }
}
