//! Where the daemon listens and how a client connects.
//!
//! The client side uses only the standard library, as a check that any
//! language can speak to the daemon without dependencies.

use std::io;
use std::path::{Path, PathBuf};

/// Overrides the socket path: a file path on Unix, `\\.\pipe\<name>` on Windows.
pub const SOCKET_ENV: &str = "GITD_SOCKET";

/// A connected client. `&Conn` implements `Read` and `Write`.
#[cfg(unix)]
pub type Conn = std::os::unix::net::UnixStream;
/// A connected client. `&Conn` implements `Read` and `Write`.
#[cfg(windows)]
pub type Conn = std::fs::File;

/// The socket of the current user's daemon.
pub fn path() -> io::Result<PathBuf> {
    match std::env::var_os(SOCKET_ENV) {
        Some(path) if !path.is_empty() => Ok(path.into()),
        _ => default_path(),
    }
}

/// Both directories belong to the user, so nobody else can replace the socket.
#[cfg(unix)]
fn default_path() -> io::Result<PathBuf> {
    let dir = |name| std::env::var_os(name).filter(|dir| !dir.is_empty());
    if let Some(runtime) = dir("XDG_RUNTIME_DIR") {
        return Ok(PathBuf::from(runtime).join("gitd.sock"));
    }
    let home = dir("HOME").ok_or_else(|| io::Error::other("set GITD_SOCKET or HOME"))?;
    Ok(PathBuf::from(home).join(".cache/gitd/gitd.sock"))
}

/// Pipe names are global to the machine, so the user name is part of it.
#[cfg(windows)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as the Unix version"
)]
fn default_path() -> io::Result<PathBuf> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    Ok(PathBuf::from(format!(r"\\.\pipe\gitd-{user}")))
}

#[cfg(unix)]
pub fn connect(path: &Path) -> io::Result<Conn> {
    Conn::connect(path)
}

/// Opens the pipe like a file, which is what Node and pwsh do as well.
#[cfg(windows)]
pub fn connect(path: &Path) -> io::Result<Conn> {
    use std::os::windows::fs::OpenOptionsExt as _;

    /// The server may identify this client but not act as it.
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    /// Every pipe instance is taken; the server is about to add one.
    const ERROR_PIPE_BUSY: i32 = 231;

    let mut tries = 0;
    loop {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path);
        match opened {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY) && tries < 1000 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            opened => return opened,
        }
    }
}
