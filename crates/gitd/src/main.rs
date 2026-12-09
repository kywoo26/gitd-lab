//! The `gitd` daemon binary.

use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    match gitd::daemon::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(std::io::stderr().lock(), "gitd: {error}");
            ExitCode::FAILURE
        }
    }
}
