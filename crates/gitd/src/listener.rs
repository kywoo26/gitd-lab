//! The listening socket, open to the user who started the daemon and to
//! nobody else.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use gitd_proto::socket;
use interprocess::local_socket::{GenericFilePath, Listener, ListenerOptions, Name, ToFsName as _};

/// How long to wait for a daemon that holds the socket but does not answer
/// yet, because it is just starting or just leaving.
const HANDOVER_TIMEOUT: Duration = Duration::from_secs(2);

/// A listening socket and what keeps it this daemon's alone.
pub(crate) struct Bound {
    pub(crate) listener: Listener,
    /// On Unix, the locked lifetime file. The lock ends with the process.
    _lifetime: Option<std::fs::File>,
}

/// Starts listening at `path`. `None` means another daemon serves there.
pub(crate) fn open(path: &Path) -> io::Result<Option<Bound>> {
    let deadline = Instant::now() + HANDOVER_TIMEOUT;
    loop {
        if let Some(bound) = claim(path)? {
            return Ok(Some(bound));
        }
        if socket::connect(path).is_ok() {
            return Ok(None);
        }
        if Instant::now() >= deadline {
            let message = format!(
                "{} is held by a daemon that does not answer",
                path.display()
            );
            return Err(io::Error::other(message));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Takes the socket if no other daemon has it. `None` means one has.
///
/// Daemons take turns through an exclusive lock on `<socket>.lock`, held for
/// life. Only its holder may bind, clear away a socket a dead daemon left
/// behind, or remove the socket on the way out, so none of these can hit a
/// socket that a live daemon is using or about to use.
#[cfg(unix)]
fn claim(path: &Path) -> io::Result<Option<Bound>> {
    use std::fs::{self, TryLockError};
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::os::unix::fs::{DirBuilderExt as _, FileTypeExt as _, MetadataExt as _};

    let refuse = |why: &str| io::Error::other(format!("{}: {why}", path.display()));
    let dir = path.parent().filter(|_| path.is_absolute());
    let dir = dir.ok_or_else(|| refuse("the socket path must be absolute"))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    // In a directory others can write to, they could swap the socket or the
    // lock for their own.
    let user = rustix::process::geteuid().as_raw();
    let dir = fs::metadata(dir)?;
    if dir.uid() != user || dir.mode() & 0o022 != 0 {
        return Err(refuse(
            "the directory must be the user's own and writable by nobody else",
        ));
    }

    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let mut options = fs::OpenOptions::new();
    let lock = options.write(true).create(true).mode(0o600).open(lock)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(error)) => return Err(error),
    }
    match fs::symlink_metadata(path) {
        // With the lock held, no live daemon owns this socket.
        Ok(left) if left.file_type().is_socket() && left.uid() == user => fs::remove_file(path)?,
        Ok(_) => return Err(refuse("exists and is not a socket of this user")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let name = path.to_fs_name::<GenericFilePath>()?;
    let listener = options_for(name)?.create_sync()?;
    Ok(Some(Bound {
        listener,
        _lifetime: Some(lock),
    }))
}

/// Takes the pipe name if no other daemon has it. `None` means one has: the
/// first instance of a name is created exclusively, and the name is gone
/// when its last handle closes, so there is nothing to clean up.
#[cfg(windows)]
fn claim(path: &Path) -> io::Result<Option<Bound>> {
    let name = path.to_fs_name::<GenericFilePath>()?;
    match options_for(name)?.create_sync() {
        Ok(listener) => Ok(Some(Bound {
            listener,
            _lifetime: None,
        })),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(None),
        Err(error) => Err(error),
    }
}

/// The socket file is created with mode 0600.
#[cfg(unix)]
#[expect(clippy::unnecessary_wraps, reason = "same signature as on Windows")]
fn options_for(name: Name<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::unix::local_socket::ListenerOptionsExt as _;
    Ok(ListenerOptions::new().name(name).mode(0o600))
}

/// Without a security descriptor a pipe lets everyone read. This one admits
/// the logon session that started the daemon and nothing else.
///
/// interprocess itself rejects remote clients and creates the first instance
/// with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so an existing pipe of the same name
/// makes this fail instead of being joined.
#[cfg(windows)]
fn options_for(name: Name<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::windows::local_socket::ListenerOptionsExt as _;
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;

    let sddl = widestring::U16CString::from_str(pipe_sddl(&logon_sid()?));
    let descriptor = SecurityDescriptor::deserialize(&sddl.map_err(io::Error::other)?)?;
    Ok(ListenerOptions::new()
        .name(name)
        .security_descriptor(descriptor))
}

/// The pipe's access list, with no inheritance (`P`):
///
/// - The logon session may read and write (`FR`, `FW`). `FW` includes the
///   right to create further instances, which the daemon itself needs for
///   every connection after the first.
/// - The owner (`OW`) gets `READ_CONTROL` only. Without this entry an owner
///   may rewrite the list, and the owner is the user in any session, or the
///   Administrators group when the daemon was started elevated.
#[cfg(any(windows, test))]
fn pipe_sddl(logon_sid: &str) -> String {
    format!("D:P(A;;FRFW;;;{logon_sid})(A;;RC;;;OW)")
}

/// The SID of the logon session this process runs in, `S-1-5-5-x-y`.
#[cfg(windows)]
fn logon_sid() -> io::Result<String> {
    use winsafe::co::{TOKEN, TOKEN_INFORMATION_CLASS};
    use winsafe::{ConvertSidToStringSid, HPROCESS, TokenInfo};

    let token = HPROCESS::GetCurrentProcess().OpenProcessToken(TOKEN::QUERY);
    let token = token.map_err(io::Error::other)?;
    let info = token.GetTokenInformation(TOKEN_INFORMATION_CLASS::LogonSid);
    let sid = match info.map_err(io::Error::other)? {
        TokenInfo::LogonSid(groups) => {
            let sid = groups
                .Groups()
                .first()
                .and_then(winsafe::SID_AND_ATTRIBUTES::Sid);
            sid.map(|sid| ConvertSidToStringSid(sid))
        }
        _ => None,
    };
    let sid = sid.ok_or_else(|| io::Error::other("this process has no logon SID"))?;
    sid.map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pipe_admits_the_logon_session_only() {
        let sddl = super::pipe_sddl("S-1-5-5-0-1234");
        assert_eq!(sddl, "D:P(A;;FRFW;;;S-1-5-5-0-1234)(A;;RC;;;OW)");
    }
}
