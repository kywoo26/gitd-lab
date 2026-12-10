use std::io::{self, Write as _};
use std::process::ExitCode;

use clap::Parser;
use gitd_bench::{Args, run};

fn main() -> ExitCode {
    if let Err(error) = run(Args::parse()) {
        let _ = writeln!(io::stderr().lock(), "gitd-bench: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
