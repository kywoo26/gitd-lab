use std::io::{self, Write as _};
use std::process::ExitCode;

use clap::Parser;
use gitd_bench::{Args, run};

fn main() -> ExitCode {
    let result = if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--list-forms")
    {
        gitd_bench::list_forms()
    } else {
        run(Args::parse())
    };
    if let Err(error) = result {
        let _ = writeln!(io::stderr().lock(), "gitd-bench: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
