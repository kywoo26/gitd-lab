//! One request and its response, from the client's side.

use std::io::{self, BufRead, Write};

use crate::frame::{self, Frame, Route, Stream};
use crate::request::{MAX_REQUEST_BYTES, Request};

/// How a request ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The command ran; its output has been copied out.
    Exit { code: i32, route: Route },
    /// The daemon ran nothing and sent nothing. The caller runs git itself.
    Fallback,
    /// The transport failed before accepting any request bytes.
    Unsent,
    /// As `Fallback`, but because the daemon rejected the request, or would
    /// have: a request over the size limit is not sent. Holds the error code.
    Refused(String),
}

/// Sends `request` over a connection (`to_daemon`, `from_daemon`) and copies
/// the response to `stdout` and `stderr`.
///
/// Returns `Unsent` if the first write fails without accepting any bytes.
/// Fails if the connection ends after any bytes were sent. The caller must not
/// send the request again or run git in that case: the command may have run.
pub fn exchange(
    to_daemon: &mut impl Write,
    from_daemon: &mut impl BufRead,
    request: &Request,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<Outcome> {
    let line = request.to_line();
    // The daemon would refuse it, so nothing is sent.
    if line.len() > MAX_REQUEST_BYTES {
        return Ok(Outcome::Refused(frame::ERROR_BAD_REQUEST.to_owned()));
    }
    // Write guarantees that an error from this first call accepted no bytes.
    // After any progress, even a write error must leave the outcome unknown.
    let sent = loop {
        match to_daemon.write(line.as_bytes()) {
            Ok(0) => return Ok(Outcome::Unsent),
            Ok(sent) => break sent,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Ok(Outcome::Unsent),
        }
    };
    to_daemon.write_all(&line.as_bytes()[sent..])?;
    to_daemon.flush()?;
    let mut had_output = false;
    loop {
        let outcome = match frame::read_frame(from_daemon)? {
            Frame::Data(stream, bytes) => {
                had_output = true;
                match stream {
                    Stream::Stdout => write_flush(stdout, &bytes)?,
                    Stream::Stderr => write_flush(stderr, &bytes)?,
                }
                continue;
            }
            Frame::Exit { code, route } => return Ok(Outcome::Exit { code, route }),
            Frame::Fallback => Outcome::Fallback,
            Frame::Error { code } => Outcome::Refused(code),
        };
        // Running git after output would repeat that output.
        if had_output {
            return Err(frame::invalid("the daemon gave up after sending output"));
        }
        return Ok(outcome);
    }
}

fn write_flush(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    out.write_all(bytes)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        Request {
            cwd: "/repo".to_owned(),
            argv: vec!["status".to_owned()],
            env: None,
        }
    }

    /// Plays `response` as the daemon's answer to `git status`.
    fn play(response: &[u8]) -> (io::Result<Outcome>, Vec<u8>, String, String) {
        let request = request();
        let (mut sent, mut stdout, mut stderr) = (Vec::new(), Vec::new(), Vec::new());
        let mut from_daemon = response;
        let outcome = exchange(
            &mut sent,
            &mut from_daemon,
            &request,
            &mut stdout,
            &mut stderr,
        );
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (outcome, sent, text(stdout), text(stderr))
    }

    #[test]
    fn output_is_copied_until_the_exit_frame() {
        let response = b"{\"stream\":\"stdout\",\"len\":3}\none\
            {\"stream\":\"stderr\",\"len\":4}\nwarn\
            {\"stream\":\"stdout\",\"len\":3}\ntwo\
            {\"exit\":1,\"route\":\"native\"}\n";
        let (outcome, sent, stdout, stderr) = play(response);
        let (code, route) = (1, Route::Native);
        assert_eq!(outcome.unwrap(), Outcome::Exit { code, route });
        assert_eq!((stdout.as_str(), stderr.as_str()), ("onetwo", "warn"));
        assert_eq!(sent, request().to_line().into_bytes());
    }

    #[test]
    fn fallback_and_error_hand_the_command_back() {
        let (outcome, ..) = play(b"{\"fallback\":true}\n");
        assert_eq!(outcome.unwrap(), Outcome::Fallback);
        let (outcome, ..) = play(b"{\"error\":\"unsupported-version\",\"message\":\"v1\"}\n");
        assert_eq!(
            outcome.unwrap(),
            Outcome::Refused("unsupported-version".to_owned())
        );
    }

    #[test]
    fn an_incomplete_response_is_an_error() {
        let (outcome, _, stdout, _) = play(b"{\"stream\":\"stdout\",\"len\":3}\none");
        assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(stdout, "one", "what arrived is still passed on");
        // An exit frame counts only with its LF.
        for cut in [&b""[..], b"{\"exit\":0,\"route\":\"git\"}"] {
            let (outcome, ..) = play(cut);
            assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        }
        let (outcome, ..) = play(b"{\"stream\":\"stdout\",\"len\":1}\nx{\"fallback\":true}\n");
        assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn only_a_failure_before_the_first_byte_is_unsent() {
        struct CutAfter(usize);

        impl Write for CutAfter {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                match std::mem::take(&mut self.0) {
                    0 => Err(io::ErrorKind::BrokenPipe.into()),
                    sent => Ok(sent),
                }
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let run = |sent| {
            exchange(
                &mut CutAfter(sent),
                &mut &b""[..],
                &request(),
                &mut io::sink(),
                &mut io::sink(),
            )
        };
        assert_eq!(run(0).unwrap(), Outcome::Unsent);
        assert_eq!(run(1).unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn a_request_over_the_limit_is_not_sent() {
        let request = Request {
            cwd: "/repo".to_owned(),
            argv: vec!["x".repeat(MAX_REQUEST_BYTES)],
            env: None,
        };
        let (mut sent, mut out, mut err) = (Vec::new(), Vec::new(), Vec::new());
        let mut from_daemon = &b"{\"exit\":0,\"route\":\"git\"}\n"[..];
        let outcome = exchange(&mut sent, &mut from_daemon, &request, &mut out, &mut err);
        assert_eq!(outcome.unwrap(), Outcome::Refused("bad-request".to_owned()));
        assert_eq!(sent, Vec::<u8>::new());
    }
}
