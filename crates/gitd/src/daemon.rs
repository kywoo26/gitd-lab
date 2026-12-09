//! The daemon: listen on the local socket, run every request with the real
//! git, and leave once nothing has happened for a while.

use std::io::{self, BufRead as _, BufReader, Read};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use interprocess::local_socket::traits::ListenerExt as _;
use interprocess::local_socket::{GenericFilePath, Listener, ListenerOptions, Name, ToFsName as _};

use crate::protocol::{self, EXIT_DAEMON_ERROR, Request, Route, Stream};
use crate::socket;

/// Overrides how long the daemon stays up without requests, in milliseconds.
pub const IDLE_ENV: &str = "GITD_IDLE_MS";
const DEFAULT_IDLE: Duration = Duration::from_secs(600);
const MAX_REQUEST_BYTES: u64 = 1 << 20;

type Client = interprocess::local_socket::Stream;

/// Serves until idle. Returns at once if another daemon already owns the socket.
pub fn run() -> io::Result<()> {
    let path = socket::path()?;
    let Some(listener) = listen(&path)? else {
        return Ok(());
    };
    let idle = std::env::var(IDLE_ENV).ok().and_then(|ms| ms.parse().ok());
    let idle = idle.map_or(DEFAULT_IDLE, Duration::from_millis);
    let activity = Arc::new(Mutex::new(Activity {
        in_flight: 0,
        last: Instant::now(),
    }));
    {
        let activity = Arc::clone(&activity);
        thread::spawn(move || exit_when_idle(&activity, idle, &path));
    }
    for client in listener.incoming() {
        match client {
            Ok(client) => {
                let activity = Arc::clone(&activity);
                // A failed connection only ends that client.
                thread::spawn(move || serve(&client, &activity));
            }
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
    Ok(())
}

fn listen(path: &Path) -> io::Result<Option<Listener>> {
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

/// Only the current user may connect.
#[cfg(unix)]
#[expect(clippy::unnecessary_wraps, reason = "same signature as on Windows")]
fn options(name: Name<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::unix::local_socket::ListenerOptionsExt as _;
    Ok(ListenerOptions::new().name(name).mode(0o600))
}

/// Only the current user may connect. Without a descriptor, a pipe would let
/// everyone read. `OW` is the owner of the pipe: the user who runs the daemon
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

struct Activity {
    in_flight: usize,
    last: Instant,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Exits the process once no request is running and none has finished for
/// `idle`. The lock is held across the exit, so a request cannot start in
/// between.
fn exit_when_idle(activity: &Mutex<Activity>, idle: Duration, path: &Path) {
    loop {
        let wait = {
            let activity = lock(activity);
            let quiet = activity.last.elapsed();
            if activity.in_flight == 0 && quiet >= idle {
                if cfg!(unix) {
                    let _ = std::fs::remove_file(path);
                }
                std::process::exit(0);
            }
            idle.saturating_sub(quiet)
        };
        thread::sleep(wait.max(Duration::from_millis(10)));
    }
}

/// Counts a request as in flight for as long as it lives.
struct InFlight<'a>(&'a Mutex<Activity>);

impl<'a> InFlight<'a> {
    fn begin(activity: &'a Mutex<Activity>) -> Self {
        lock(activity).in_flight += 1;
        Self(activity)
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let mut activity = lock(self.0);
        activity.in_flight -= 1;
        activity.last = Instant::now();
    }
}

/// Answers requests on one connection until the client closes it.
fn serve(client: &Client, activity: &Mutex<Activity>) -> io::Result<()> {
    let mut reader = BufReader::new(client);
    let mut line = Vec::new();
    loop {
        line.clear();
        let mut limited = (&mut reader).take(MAX_REQUEST_BYTES);
        if limited.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let _in_flight = InFlight::begin(activity);
        let mut out = client;
        match Request::parse(&line) {
            Ok(request) => forward(&request, client)?,
            Err(error) => {
                let message = format!("gitd: bad request: {error}\n");
                protocol::write_data(&mut out, Stream::Stderr, message.as_bytes())?;
                // The input may be out of step now, so end the connection.
                return protocol::write_exit(&mut out, EXIT_DAEMON_ERROR, Route::Git);
            }
        }
    }
}

/// Runs the real git and streams its output back as frames.
fn forward(request: &Request, mut client: &Client) -> io::Result<()> {
    let spawned = Command::new("git")
        .args(&request.argv)
        .current_dir(&request.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let message = format!("gitd: cannot run git: {error}\n");
            protocol::write_data(&mut client, Stream::Stderr, message.as_bytes())?;
            return protocol::write_exit(&mut client, EXIT_DAEMON_ERROR, Route::Git);
        }
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    // Both pipes are drained at once, so git never blocks on a full one.
    let out = Mutex::new(client);
    let pumped = thread::scope(|scope| {
        let stderr = scope.spawn(|| pump(stderr, Stream::Stderr, &out));
        let stdout = pump(stdout, Stream::Stdout, &out);
        let stderr = stderr.join();
        stdout.and(stderr.unwrap_or_else(|_| Err(io::Error::other("stderr thread panicked"))))
    });
    let status = child.wait()?;
    pumped?;
    protocol::write_exit(&mut client, exit_code(status), Route::Git)
}

fn pump(source: Option<impl Read>, stream: Stream, out: &Mutex<&Client>) -> io::Result<()> {
    let Some(mut source) = source else {
        return Ok(());
    };
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match source.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => protocol::write_data(&mut *lock(out), stream, &buffer[..read])?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// A git killed by a signal is reported the way a shell would report it.
fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(EXIT_DAEMON_ERROR)
}
