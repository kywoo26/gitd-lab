//! Reaching the daemon, starting it first if it is not running.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::socket::{self, Conn};

/// How long a freshly started daemon gets to open its socket.
const START_TIMEOUT: Duration = Duration::from_secs(10);

/// Connects to the daemon at `path` and checks its identity. If nothing
/// answers, starts the daemon once and waits for it. No request has been sent
/// when this fails, so the caller is free to run git itself.
pub fn connect_or_start(path: &Path) -> io::Result<Conn> {
    match socket::connect(path) {
        Ok(conn) => return socket::verify_server(conn),
        Err(error) if cannot_retry(&error) => return Err(error),
        Err(_) => {}
    }
    spawn_daemon()?;
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        match socket::connect(path) {
            Ok(conn) => return socket::verify_server(conn),
            Err(error) if cannot_retry(&error) || Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn cannot_retry(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::InvalidInput | io::ErrorKind::PermissionDenied
    )
}

/// `gitd` is installed next to the client.
fn daemon_exe() -> io::Result<PathBuf> {
    let name = format!("gitd{}", std::env::consts::EXE_SUFFIX);
    Ok(std::env::current_exe()?.with_file_name(name))
}

/// Starts the daemon so that it outlives this process and holds on to
/// nothing of the caller: not its stdio (the caller's reader would never see
/// the end of output), not its terminal's Ctrl-C, not its directory.
#[cfg(unix)]
fn spawn_daemon() -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};

    let mut command = Command::new(daemon_exe()?);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command.stderr(Stdio::null()).current_dir("/");
    command.process_group(0).spawn().map(drop)
}

/// As on Unix. `std::process::Command` hands every inheritable handle to the
/// child, and the stdio handles of a process whose output is being captured
/// are inheritable, so this calls `CreateProcess` with inheritance off. The
/// daemon gets a hidden console of its own, which the git processes it starts
/// share instead of each opening a window.
#[cfg(windows)]
fn spawn_daemon() -> io::Result<()> {
    use winsafe::{CreateProcess, STARTUPINFO, co::CREATE};

    let exe = daemon_exe()?;
    let dir = exe.parent().and_then(Path::to_str);
    let exe = exe.to_str();
    let exe = exe.ok_or_else(|| io::Error::other("the path of gitd is not Unicode"))?;
    let command_line = format!("\"{exe}\"");
    let mut startup = STARTUPINFO::default();
    let started = CreateProcess(
        Some(exe),
        Some(&command_line),
        None,
        None,
        false,
        CREATE::NO_WINDOW,
        &[],
        dir,
        &mut startup,
    );
    started.map(drop).map_err(io::Error::other)
}
