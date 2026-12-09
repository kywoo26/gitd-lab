//! The listening socket, open to the current user only.

use std::io;
use std::path::Path;

use gitd_proto::socket;
use interprocess::local_socket::{GenericFilePath, Listener, ListenerOptions, Name, ToFsName as _};

/// Starts listening at `path`. `None` means a daemon is already serving there.
pub(crate) fn open(path: &Path) -> io::Result<Option<Listener>> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(dir)?;
    }
    let name = path.to_fs_name::<GenericFilePath>()?;
    match options(name.borrow())?.create_sync() {
        Ok(listener) => Ok(Some(listener)),
        Err(_) if socket::connect(path).is_ok() => Ok(None),
        // Nobody answers, so the socket file is left over from a dead daemon.
        #[cfg(unix)]
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
            std::fs::remove_file(path)?;
            options(name)?.create_sync().map(Some)
        }
        Err(error) => Err(error),
    }
}

/// The socket file is created with mode 0600.
#[cfg(unix)]
#[expect(clippy::unnecessary_wraps, reason = "same signature as on Windows")]
fn options(name: Name<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::unix::local_socket::ListenerOptionsExt as _;
    Ok(ListenerOptions::new().name(name).mode(0o600))
}

/// Without a security descriptor a pipe lets everyone read. This one grants
/// access to `OW` alone, the owner of the pipe: the user who runs the daemon
/// (for an elevated process, the Administrators group).
///
/// interprocess itself rejects remote clients and creates the first instance
/// with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so an existing pipe of the same name
/// makes this fail instead of being joined.
#[cfg(windows)]
fn options(name: Name<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::windows::local_socket::ListenerOptionsExt as _;
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;

    let sddl = widestring::U16CString::from_str("D:P(A;;GA;;;OW)").map_err(io::Error::other)?;
    let descriptor = SecurityDescriptor::deserialize(&sddl)?;
    Ok(ListenerOptions::new()
        .name(name)
        .security_descriptor(descriptor))
}
