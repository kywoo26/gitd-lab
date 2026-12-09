//! Where the daemon listens and how a client connects.
//!
//! Connecting uses only the standard library, as a check that any language
//! can reach the daemon without dependencies.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// Overrides the socket path: a file path on Unix, `\\.\pipe\<name>` on Windows.
pub const SOCKET_ENV: &str = "GITD_SOCKET";

/// A connection to the daemon. `&Conn` implements `Read` and `Write`.
#[cfg(unix)]
pub type Conn = std::os::unix::net::UnixStream;
/// A connection to the daemon. `&Conn` implements `Read` and `Write`.
#[cfg(windows)]
pub type Conn = std::fs::File;

/// The socket of the current user's daemon.
pub fn path() -> io::Result<PathBuf> {
    resolve(|name| std::env::var_os(name))
}

fn resolve(env: impl Fn(&str) -> Option<OsString>) -> io::Result<PathBuf> {
    let set = |name| env(name).filter(|value| !value.is_empty());
    if let Some(path) = set(SOCKET_ENV) {
        return Ok(path.into());
    }
    if cfg!(windows) {
        // Pipe names are global to the machine, so the account is part of it.
        let part = |name| set(name).unwrap_or_default();
        let mut name = OsString::from(r"\\.\pipe\gitd-");
        name.push(part("USERDOMAIN"));
        name.push("-");
        name.push(part("USERNAME"));
        return Ok(name.into());
    }
    // Both directories belong to the user, so nobody else can swap the socket.
    if let Some(runtime) = set("XDG_RUNTIME_DIR") {
        return Ok(PathBuf::from(runtime).join("gitd.sock"));
    }
    let home = set("HOME").ok_or_else(|| io::Error::other("set GITD_SOCKET or HOME"))?;
    Ok(PathBuf::from(home).join(".cache/gitd/gitd.sock"))
}

#[cfg(unix)]
pub fn connect(path: &Path) -> io::Result<Conn> {
    Conn::connect(path)
}

/// Opens the pipe like a file, which is what Node and pwsh do as well.
#[cfg(windows)]
pub fn connect(path: &Path) -> io::Result<Conn> {
    use std::os::windows::fs::OpenOptionsExt as _;

    /// `FILE_READ_DATA | FILE_WRITE_DATA | SYNCHRONIZE`: what an exchange
    /// needs. Generic write access would add the right to create instances
    /// of the pipe, which is the server's business.
    const READ_AND_WRITE_DATA: u32 = 0x0010_0003;
    /// The server may identify this client but not act as it.
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    /// Every pipe instance is taken; the server is about to add one.
    const ERROR_PIPE_BUSY: i32 = 231;

    let mut tries = 0;
    loop {
        let opened = std::fs::OpenOptions::new()
            .access_mode(READ_AND_WRITE_DATA)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve_with(env: &[(&str, &str)]) -> io::Result<PathBuf> {
        resolve(|name| {
            let found = env.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| OsString::from(value))
        })
    }

    #[test]
    fn the_override_wins() {
        let env = [
            ("GITD_SOCKET", "/x/y.sock"),
            ("XDG_RUNTIME_DIR", "/run/user/7"),
        ];
        assert_eq!(resolve_with(&env).unwrap(), Path::new("/x/y.sock"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_default_is_in_a_directory_of_the_user() {
        let env = [("XDG_RUNTIME_DIR", "/run/user/7"), ("HOME", "/home/u")];
        assert_eq!(
            resolve_with(&env).unwrap(),
            Path::new("/run/user/7/gitd.sock")
        );
        let env = [
            ("GITD_SOCKET", ""),
            ("XDG_RUNTIME_DIR", ""),
            ("HOME", "/home/u"),
        ];
        let fallback = Path::new("/home/u/.cache/gitd/gitd.sock");
        assert_eq!(resolve_with(&env).unwrap(), fallback);
        assert!(resolve_with(&[]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_default_names_the_account() {
        let env = [("USERDOMAIN", "CORP"), ("USERNAME", "kim")];
        assert_eq!(
            resolve_with(&env).unwrap(),
            Path::new(r"\\.\pipe\gitd-CORP-kim")
        );
    }
}
