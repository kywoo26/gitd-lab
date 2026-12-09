//! The `gitd` daemon and `--stdio` helper binary, and `gitd repeat`.

use std::io::{self, Write as _};
use std::process::ExitCode;

const USAGE: &str = "usage: gitd [--stdio | repeat <count> <git arguments>...]";

/// `Ok(false)` is `repeat` with calls that were not answered in-process.
fn run() -> io::Result<bool> {
    let given: Vec<_> = std::env::args_os().skip(1).collect();
    match given.as_slice() {
        [] => gitd::run().map(|()| true),
        [arg] if arg == "--stdio" => gitd::run_stdio().map(|()| true),
        [arg, count, argv @ ..] if arg == "repeat" => {
            let count = count.to_str().and_then(|count| count.parse().ok());
            let count = count.ok_or_else(|| io::Error::other(USAGE))?;
            let argv = argv.iter().map(|arg| arg.to_str().map(str::to_owned));
            let argv = argv.collect::<Option<Vec<_>>>();
            let argv = argv.ok_or_else(|| io::Error::other("arguments must be Unicode"))?;
            gitd::repeat(
                count,
                argv,
                &mut io::stdout().lock(),
                &mut io::stderr().lock(),
            )
        }
        _ => Err(io::Error::other(USAGE)),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "gitd: {error}");
            ExitCode::FAILURE
        }
    }
}
