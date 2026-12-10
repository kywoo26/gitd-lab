//! One client stream: read requests, answer each. The socket and the stdio
//! transport both serve through `stream`.

use std::io::{self, BufRead, Read, Write};
use std::process::ExitStatus;
use std::sync::OnceLock;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread;

use gitd_proto::frame::{self, Route, Stream};
use gitd_proto::request::{self, Request, RequestError};

use crate::native::{self, Answer};
use crate::{git, idle::Activity};

/// `GITD_RUN_GIT=1`: run the real git for requests the daemon does not
/// answer in-process, instead of handing them back. Only for tests of the
/// transport, which need large and interleaved output: the git runs with
/// the daemon's environment and no stdin, which a caller cannot rely on.
const RUN_GIT_ENV: &str = "GITD_RUN_GIT";

/// Answers requests from `input` and writes response frames to `out` until
/// `input` ends between requests. A request that ends without its newline is
/// not run: the caller was cut off.
pub(crate) fn stream(
    input: impl BufRead,
    mut out: impl Write,
    supports_native: &OnceLock<bool>,
) -> io::Result<()> {
    requests(input, None, |request| {
        respond(request, &mut out, supports_native)
    })
}

pub(crate) fn requests(
    mut input: impl BufRead,
    activity: Option<&Activity>,
    mut respond: impl FnMut(Result<Request, RequestError>) -> io::Result<()>,
) -> io::Result<()> {
    while let Some(request) = request::read(&mut input)? {
        let _in_flight = activity.map(Activity::begin);
        let close = request.is_err();
        respond(request)?;
        if close {
            // The input may be out of step after a malformed request.
            break;
        }
    }
    Ok(())
}

pub(crate) fn respond(
    request: Result<Request, RequestError>,
    out: &mut impl Write,
    supports_native: &OnceLock<bool>,
) -> io::Result<()> {
    let request = match request {
        Ok(request) => request,
        Err(RequestError::UnsupportedVersion) => {
            let message = format!("this gitd speaks protocol version {}", gitd_proto::VERSION);
            return frame::write_error(out, frame::ERROR_UNSUPPORTED_VERSION, &message);
        }
        Err(RequestError::Malformed(why)) => {
            return frame::write_error(out, frame::ERROR_BAD_REQUEST, &why);
        }
    };
    let form = native::request_form(&request);
    let run_git_for_test = std::env::var_os(RUN_GIT_ENV).is_some_and(|on| on == "1");
    if (form.is_none() && !run_git_for_test) || !supports_native.get_or_init(git::prepare_native) {
        return frame::write_fallback(out);
    }
    match form.map_or(Answer::Fallback, |form| {
        native::answer_form(&request, &form)
    }) {
        Answer::Native(reply) => {
            frame::write_data(out, Stream::Stdout, &reply.stdout)?;
            frame::write_exit(out, reply.code, Route::Native)
        }
        Answer::Fallback if run_git_for_test => run_git(&request, out),
        Answer::Fallback => frame::write_fallback(out),
    }
}

/// Runs the real git and streams its output back as frames. git's stdin is
/// closed: requests carry no input.
fn run_git(request: &Request, out: &mut impl Write) -> io::Result<()> {
    let mut child = match git::spawn_test_git(request) {
        Ok(child) => child,
        // Nothing ran and nothing was sent, so the caller can still run git.
        // The error return ends the stream, as after every error frame.
        Err(error) => {
            let message = format!("cannot run git: {error}");
            frame::write_error(out, frame::ERROR_FAILED, &message)?;
            return Err(error);
        }
    };
    // Bound queued output and stop waiting for readers on write failure.
    let (send, receive) = sync_channel(2);
    let stdout = child.stdout().take();
    let stderr = child.stderr().take();
    let stdout_send = send.clone();
    thread::spawn(move || pump(stdout, Stream::Stdout, &stdout_send));
    thread::spawn(move || pump(stderr, Stream::Stderr, &send));

    let pumped = receive.into_iter().try_for_each(|chunk| {
        let (stream, bytes) = chunk?;
        frame::write_data(out, stream, &bytes)?;
        out.flush()
    });
    if pumped.is_err() {
        // On Unix, signal the group before reaping its leader so the ID
        // cannot be reused. On Windows, terminate the owned job by handle.
        if child.start_kill().is_err() {
            let _ = child.inner_mut().start_kill();
        }
    }
    // Preserve Git's own status and only wait for the child we can reap.
    let status = child.inner_mut().wait();
    pumped?;
    frame::write_exit(out, exit_code(status?), Route::Git)
}

fn pump(
    source: Option<impl Read>,
    stream: Stream,
    send: &SyncSender<io::Result<(Stream, Vec<u8>)>>,
) {
    let Some(mut source) = source else {
        return;
    };
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match source.read(&mut buffer) {
            Ok(0) => return,
            Ok(read) => {
                if send.send(Ok((stream, buffer[..read].to_vec()))).is_err() {
                    return;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                let _ = send.send(Err(error));
                return;
            }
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
    use std::sync::OnceLock;

    use super::*;
    use gitd_proto::frame::Frame;

    #[test]
    fn a_call_not_answered_in_process_is_handed_back() {
        let request = Request {
            cwd: std::env::temp_dir().to_str().unwrap().to_owned(),
            argv: vec!["--version".to_owned()],
            env: Some(gitd_proto::env::Env::new()),
        };
        let mut out = Vec::new();
        stream(
            request.to_line().as_bytes(),
            &mut out,
            &OnceLock::from(true),
        )
        .unwrap();
        assert_eq!(out, b"{\"fallback\":true}\n");
    }

    #[test]
    fn eof_between_requests_exits_cleanly() {
        let mut out = Vec::new();
        stream(&b""[..], &mut out, &OnceLock::from(true)).unwrap();
        assert_eq!(out, b"");
    }

    #[test]
    fn error_frames_end_the_stream() {
        let cases: [(&[u8], &str, &[u8]); 2] = [
            (
                b"{\"v\":1,\"cwd\":\"/\",\"argv\":[\"--version\"]}\nnot json\n",
                frame::ERROR_UNSUPPORTED_VERSION,
                b"not json\n",
            ),
            (
                b"not json\n{\"v\":1,\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
                frame::ERROR_BAD_REQUEST,
                b"{\"v\":1,\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
            ),
        ];
        for (input, expected_code, remaining) in cases {
            let mut cursor = input;
            let mut out = Vec::new();
            stream(&mut cursor, &mut out, &OnceLock::from(false)).unwrap();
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
            &b"{\"v\":2,\"cwd\":\"/\",\"argv\":[\"--version\"]}"[..],
            &mut out,
            &OnceLock::from(true),
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(out, b"");
    }
}
