//! One client connection: read requests, answer each.

use std::io::{self, BufRead as _, BufReader, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;

use gitd_proto::frame::{self, Route, Stream};
use gitd_proto::request::{Request, RequestError};

use crate::idle::Activity;

type Client = interprocess::local_socket::Stream;

const MAX_REQUEST_BYTES: u64 = 1 << 20;

/// Answers requests on one connection until the client closes it.
pub(crate) fn connection(client: &Client, activity: &Activity) -> io::Result<()> {
    let mut reader = BufReader::new(client);
    let mut line = Vec::new();
    loop {
        line.clear();
        let mut limited = (&mut reader).take(MAX_REQUEST_BYTES);
        if limited.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let _in_flight = activity.begin();
        let mut out = client;
        // After an error the input may be out of step, so the connection ends.
        match Request::parse(&line) {
            Ok(request) => run_git(&request, client)?,
            Err(RequestError::UnsupportedVersion) => {
                let message = format!("this gitd speaks protocol version {}", gitd_proto::VERSION);
                return frame::write_error(&mut out, frame::ERROR_UNSUPPORTED_VERSION, &message);
            }
            Err(RequestError::Malformed(why)) => {
                return frame::write_error(&mut out, frame::ERROR_BAD_REQUEST, &why);
            }
        }
    }
}

/// Runs the real git and streams its output back as frames. git's stdin is
/// closed: requests carry no input.
fn run_git(request: &Request, mut client: &Client) -> io::Result<()> {
    let spawned = Command::new("git")
        .args(&request.argv)
        .current_dir(&request.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        // Nothing ran and nothing was sent, so the caller can still run git.
        // The error return ends the connection, as after every error frame.
        Err(error) => {
            let message = format!("cannot run git: {error}");
            frame::write_error(&mut client, frame::ERROR_FAILED, &message)?;
            return Err(error);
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
    frame::write_exit(&mut client, exit_code(status), Route::Git)
}

fn pump(source: Option<impl Read>, stream: Stream, out: &Mutex<&Client>) -> io::Result<()> {
    let Some(mut source) = source else {
        return Ok(());
    };
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match source.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => {
                let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
                frame::write_data(&mut *out, stream, &buffer[..read])?;
            }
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
    status.code().unwrap_or(255)
}
