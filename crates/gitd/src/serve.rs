//! One client stream: read requests, answer each.

use std::io::{self, BufRead, Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;

use gitd_proto::frame::{self, Route, Stream};
use gitd_proto::request::{self, Request, RequestError};

use crate::idle::Activity;

/// Answers requests from `input` and writes response frames to `out` until
/// `input` ends between requests. A request that ends without its newline is
/// not run: the caller was cut off.
pub(crate) fn stream(
    mut input: impl BufRead,
    mut out: impl Write + Send,
    activity: Option<&Activity>,
) -> io::Result<()> {
    while let Some(request) = request::read(&mut input)? {
        let _in_flight = activity.map(Activity::begin);
        // After an error the input may be out of step, so the stream ends.
        match request {
            Ok(request) => run_git(&request, &mut out)?,
            Err(RequestError::UnsupportedVersion) => {
                let message = format!("this gitd speaks protocol version {}", gitd_proto::VERSION);
                return frame::write_error(&mut out, frame::ERROR_UNSUPPORTED_VERSION, &message);
            }
            Err(RequestError::Malformed(why)) => {
                return frame::write_error(&mut out, frame::ERROR_BAD_REQUEST, &why);
            }
        }
    }
    Ok(())
}

/// Runs the real git and streams its output back as frames. git's stdin is
/// closed: requests carry no input.
fn run_git(request: &Request, out: &mut (impl Write + Send)) -> io::Result<()> {
    let mut command = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        match std::env::var("GITD_CONSOLE_PROBE").as_deref() {
            Ok("no-window") => {
                command.creation_flags(0x0800_0000);
            }
            Ok("detached-child") => {
                command.creation_flags(0x0000_0008);
            }
            _ => {}
        }
    }
    let spawned = command
        .args(&request.argv)
        .current_dir(&request.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        // Nothing ran and nothing was sent, so the caller can still run git.
        // The error return ends the stream, as after every error frame.
        Err(error) => {
            let message = format!("cannot run git: {error}");
            frame::write_error(out, frame::ERROR_FAILED, &message)?;
            return Err(error);
        }
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    // Both pipes are drained at once, so git never blocks on a full one.
    let pumped = {
        let out = Mutex::new(&mut *out);
        thread::scope(|scope| {
            let stderr = scope.spawn(|| pump(stderr, Stream::Stderr, &out));
            let stdout = pump(stdout, Stream::Stdout, &out);
            let stderr = stderr.join();
            stdout.and(stderr.unwrap_or_else(|_| Err(io::Error::other("stderr thread panicked"))))
        })
    };
    let status = child.wait()?;
    pumped?;
    frame::write_exit(out, exit_code(status), Route::Git)
}

fn pump<W: Write>(
    source: Option<impl Read>,
    stream: Stream,
    out: &Mutex<&mut W>,
) -> io::Result<()> {
    let Some(mut source) = source else {
        return Ok(());
    };
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match source.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => {
                let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
                frame::write_data(&mut **out, stream, &buffer[..read])?;
                out.flush()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use gitd_proto::frame::Frame;

    #[test]
    fn eof_between_requests_exits_cleanly() {
        let mut out = Vec::new();
        stream(&b""[..], &mut out, None).unwrap();
        assert_eq!(out, b"");
    }

    #[test]
    fn error_frames_end_the_stream() {
        let cases: [(&[u8], &str, &[u8]); 2] = [
            (
                b"{\"v\":2,\"cwd\":\"/\",\"argv\":[\"--version\"]}\nnot json\n",
                frame::ERROR_UNSUPPORTED_VERSION,
                b"not json\n",
            ),
            (
                b"not json\n{\"v\":2,\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
                frame::ERROR_BAD_REQUEST,
                b"{\"v\":2,\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
            ),
        ];
        for (input, expected_code, remaining) in cases {
            let mut cursor = input;
            let mut out = Vec::new();
            stream(&mut cursor, &mut out, None).unwrap();
            assert_eq!(
                cursor, remaining,
                "second line must remain unread after error"
            );
            let mut frames = out.as_slice();
            assert_eq!(
                frame::read_frame(&mut frames).unwrap(),
                Frame::Error {
                    code: expected_code.to_owned(),
                }
            );
            assert_eq!(frames, b"");
        }
    }

    #[test]
    fn cut_off_request_returns_unexpected_eof_without_output() {
        let mut out = Vec::new();
        let err = stream(
            &b"{\"v\":1,\"cwd\":\"/\",\"argv\":[\"--version\"]}"[..],
            &mut out,
            None,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(out, b"");
    }
}
