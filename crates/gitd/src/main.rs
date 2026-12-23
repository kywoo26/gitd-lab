//! The `gitd` daemon and `--stdio` helper binary, `gitd repeat` and
//! `gitd explain`.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::process::ExitCode;

const USAGE: &str =
    "usage: gitd [--stdio | repeat <count> <git arguments>... | explain <git arguments>...]";

/// `Ok(false)` is `repeat` with calls that were not answered in-process.
fn run() -> io::Result<bool> {
    let given: Vec<_> = std::env::args_os().skip(1).collect();
    match given.as_slice() {
        [] => gitd::run().map(|()| true),
        [arg] if arg == "--stdio" => gitd::run_stdio().map(|()| true),
        [arg, count, argv @ ..] if arg == "repeat" => {
            let count = count.to_str().and_then(|count| count.parse().ok());
            let count = count.ok_or_else(|| io::Error::other(USAGE))?;
            gitd::repeat(
                count,
                unicode(argv)?,
                &mut io::stdout().lock(),
                &mut io::stderr().lock(),
            )
        }
        [arg, argv @ ..] if arg == "explain" && !argv.is_empty() => {
            gitd::explain(unicode(argv)?, &mut io::stdout().lock()).map(|()| true)
        }
        _ => Err(io::Error::other(USAGE)),
    }
}

fn unicode(argv: &[OsString]) -> io::Result<Vec<String>> {
    let argv = argv.iter().map(|arg| arg.to_str().map(str::to_owned));
    argv.collect::<Option<_>>()
        .ok_or_else(|| io::Error::other("arguments must be Unicode"))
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
