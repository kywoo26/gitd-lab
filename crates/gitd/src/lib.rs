//! `gitd`: answers git invocations over a local socket (daemon mode) or
//! over standard input and output (`--stdio` helper mode). The protocol lives
//! in `gitd-proto`; this crate owns the listener, the transport streams, and
//! the daemon's lifetime.
//!
//! Requests in the forms of `gitd_proto::form` are answered in-process
//! (`native`); every other request is handed back to the caller, who runs
//! the real git. See `docs/DESIGN.md`.

mod connection;
mod git;
mod idle;
mod listener;
mod native;
mod serve;

/// The configuration rules, for the test that checks them against git.
#[doc(hidden)]
pub mod config_rules {
    pub use crate::native::config::{Key, Value, keys};
}

use std::io::{self, Write};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use gitd_proto::request::Request;

#[cfg(unix)]
use interprocess::local_socket::traits::Listener as _;

/// Serves until idle. Returns at once if another daemon already owns the socket.
pub fn run() -> io::Result<()> {
    let path = gitd_proto::socket::path()?;
    #[cfg(windows)]
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_io()
        .enable_time()
        .build()?;
    // `bound` lives as long as the process: it holds the daemon's turn.
    let Some(bound) = listener::open(&path)? else {
        return Ok(());
    };
    let supports_native = Arc::new(OnceLock::new());
    let activity = Arc::new(idle::Activity::new());
    {
        let activity = Arc::clone(&activity);
        thread::spawn(move || idle::exit_when_idle(&activity, idle::limit(), &path));
    }
    loop {
        match bound.listener.accept() {
            Ok(client) => {
                let activity = Arc::clone(&activity);
                let supports_native = Arc::clone(&supports_native);
                // A failed connection only ends that client.
                #[cfg(unix)]
                thread::spawn(move || connection::serve(&client, &activity, &supports_native));
                #[cfg(windows)]
                {
                    let runtime = runtime.handle().clone();
                    thread::spawn(move || {
                        connection::serve(client, &activity, &supports_native, &runtime)
                    });
                }
            }
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// Serves requests from stdin and writes response frames to stdout until
/// stdin ends. Does not open a socket or run an idle timer.
pub fn run_stdio() -> io::Result<()> {
    serve::stream(io::stdin().lock(), io::stdout(), &OnceLock::new())
}

/// Answers `argv` in the current directory once in this process, as the
/// daemon answers its first request, and writes one JSON line: whether the
/// answer is native and, if not, the `native::Reason`.
pub fn explain(argv: Vec<String>, stdout: &mut impl Write) -> io::Result<()> {
    match native::answer(&request_here(argv)?, &git::Check::new()) {
        Ok(_) => writeln!(stdout, "{{\"route\":\"native\"}}"),
        Err(reason) => writeln!(stdout, "{reason}"),
    }
}

/// The request a client in this process's directory and environment sends.
fn request_here(argv: Vec<String>) -> io::Result<Request> {
    let cwd = std::env::current_dir()?.into_os_string().into_string();
    let cwd = cwd.map_err(|_| io::Error::other("the current directory is not Unicode"))?;
    let env = gitd_proto::env::for_request(std::env::vars_os(), &cwd);
    Ok(Request { cwd, argv, env })
}

/// Answers `argv` in the current directory `count` times in this process,
/// as the daemon answers a request, without any transport. For measuring
/// the in-process ceiling (`docs/DESIGN.md`, "IPC를 뺀 상한").
///
/// Writes the last answer's stdout to `stdout`, so that it can be compared
/// with git's, and one JSON line with the timing to `stderr`:
/// `{"calls":N,"native":M,"elapsed_ns":T}`. Returns whether every call was
/// answered in-process.
pub fn repeat(
    count: u32,
    argv: Vec<String>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<bool> {
    let request = request_here(argv)?;
    // Only the answer is measured, not which git is installed.
    let supported = git::Check::from(Ok(()));
    let (mut native, mut last) = (0, None);
    let started = Instant::now();
    for _ in 0..count {
        let answer = native::answer(&request, &supported);
        native += u32::from(answer.is_ok());
        last = Some(answer);
    }
    let elapsed = started.elapsed().as_nanos();
    if let Some(Ok(reply)) = last {
        stdout.write_all(&reply.stdout)?;
    }
    writeln!(
        stderr,
        "{{\"calls\":{count},\"native\":{native},\"elapsed_ns\":{elapsed}}}"
    )?;
    Ok(native == count)
}
