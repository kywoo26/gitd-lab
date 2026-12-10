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
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use gitd_proto::request::Request;

#[cfg(unix)]
use interprocess::local_socket::traits::Listener as _;

/// Resolve the process-wide gix path caches before serving either transport.
/// Unknown Git layouts may run Git (and MSYS path conversion) on first use.
fn prepare_native() -> bool {
    if !git::supports_native() {
        return false;
    }
    let _ = gix::path::env::installation_config();
    let _ = gix::path::env::system_prefix();
    true
}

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
    let supports_native = prepare_native();
    let activity = Arc::new(idle::Activity::new());
    {
        let activity = Arc::clone(&activity);
        thread::spawn(move || idle::exit_when_idle(&activity, idle::limit(), &path));
    }
    loop {
        match bound.listener.accept() {
            Ok(client) => {
                let activity = Arc::clone(&activity);
                // A failed connection only ends that client.
                #[cfg(unix)]
                thread::spawn(move || connection::serve(&client, &activity, supports_native));
                #[cfg(windows)]
                {
                    let runtime = runtime.handle().clone();
                    thread::spawn(move || {
                        connection::serve(client, &activity, supports_native, &runtime)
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
    let supports_native = prepare_native();
    serve::stream(io::stdin().lock(), io::stdout(), supports_native)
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
    let cwd = std::env::current_dir()?.into_os_string().into_string();
    let cwd = cwd.map_err(|_| io::Error::other("the current directory is not Unicode"))?;
    let env = gitd_proto::env::compared(std::env::vars_os());
    let request = Request { cwd, argv, env };
    let (mut native, mut last) = (0, None);
    let started = Instant::now();
    for _ in 0..count {
        let answer = native::answer(&request);
        native += u32::from(matches!(answer, native::Answer::Native(_)));
        last = Some(answer);
    }
    let elapsed = started.elapsed().as_nanos();
    if let Some(native::Answer::Native(reply)) = last {
        stdout.write_all(&reply.stdout)?;
    }
    writeln!(
        stderr,
        "{{\"calls\":{count},\"native\":{native},\"elapsed_ns\":{elapsed}}}"
    )?;
    Ok(native == count)
}
