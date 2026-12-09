//! Handing the call to the real git.

use std::ffi::OsString;
use std::io;
use std::process::Command;

/// Becomes the real git.
#[cfg(unix)]
pub(crate) fn run(args: &[OsString]) -> io::Result<i32> {
    use std::os::unix::process::CommandExt as _;
    Err(Command::new("git").args(args).exec())
}

/// Windows has no exec: run the real git, wait, and pass its exit code on.
#[cfg(windows)]
pub(crate) fn run(args: &[OsString]) -> io::Result<i32> {
    let status = Command::new("git").args(args).status()?;
    Ok(status.code().unwrap_or(crate::EXIT_FAILURE))
}
