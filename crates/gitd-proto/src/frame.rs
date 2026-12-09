//! Response frames: one line of JSON and, when that line has `len`, that many
//! raw bytes after it. git output is not always UTF-8, so it never goes into
//! the JSON.

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

/// Which output of git a data frame carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// How the daemon produced a response. Benchmarks count these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Answered in-process without starting git.
    Native,
    /// Ran the real git on the caller's behalf.
    Git,
}

/// The error frame's code for a request of another protocol version.
pub const ERROR_UNSUPPORTED_VERSION: &str = "unsupported-version";
/// The error frame's code for a line that is not a request.
pub const ERROR_BAD_REQUEST: &str = "bad-request";
/// The error frame's code for a request the daemon could not begin to serve.
pub const ERROR_FAILED: &str = "failed";

#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    /// `{"stream":"stdout","len":N}` and N bytes.
    Data(Stream, Vec<u8>),
    /// `{"exit":0,"route":"native"}`: the command ran and this is its result.
    Exit { code: i32, route: Route },
    /// `{"fallback":true}`: the daemon ran nothing; the caller runs git itself.
    Fallback,
    /// `{"error":"<code>","message":"..."}`: the daemon ran nothing.
    Error { code: String },
}

pub fn write_data(out: &mut impl Write, stream: Stream, bytes: &[u8]) -> io::Result<()> {
    let name = match stream {
        Stream::Stdout => "stdout",
        Stream::Stderr => "stderr",
    };
    // One write per frame, so frames from two threads cannot interleave.
    let mut frame = format!("{{\"stream\":\"{name}\",\"len\":{}}}\n", bytes.len()).into_bytes();
    frame.extend_from_slice(bytes);
    out.write_all(&frame)
}

pub fn write_exit(out: &mut impl Write, code: i32, route: Route) -> io::Result<()> {
    let route = match route {
        Route::Native => "native",
        Route::Git => "git",
    };
    out.write_all(format!("{{\"exit\":{code},\"route\":\"{route}\"}}\n").as_bytes())?;
    out.flush()
}

pub fn write_fallback(out: &mut impl Write) -> io::Result<()> {
    out.write_all(b"{\"fallback\":true}\n")?;
    out.flush()
}

pub fn write_error(out: &mut impl Write, code: &str, message: &str) -> io::Result<()> {
    let line = json!({"error": code, "message": message}).to_string();
    out.write_all(format!("{line}\n").as_bytes())?;
    out.flush()
}

/// Reads one frame. The end of input is an error: a response is only complete
/// once its last frame has arrived.
pub fn read_frame(input: &mut impl BufRead) -> io::Result<Frame> {
    let mut line = Vec::new();
    if input.read_until(b'\n', &mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the daemon closed the connection before the response was complete",
        ));
    }
    let header: Value = serde_json::from_slice(&line)?;
    if let Some(code) = header.get("exit").and_then(Value::as_i64) {
        let code = i32::try_from(code).map_err(|_| invalid("exit code out of range"))?;
        let route = match header.get("route").and_then(Value::as_str) {
            Some("native") => Route::Native,
            Some("git") => Route::Git,
            _ => return Err(invalid("exit frame without a known route")),
        };
        return Ok(Frame::Exit { code, route });
    }
    if header.get("fallback").and_then(Value::as_bool) == Some(true) {
        return Ok(Frame::Fallback);
    }
    if let Some(code) = header.get("error").and_then(Value::as_str) {
        let code = code.to_owned();
        return Ok(Frame::Error { code });
    }
    let stream = match header.get("stream").and_then(Value::as_str) {
        Some("stdout") => Stream::Stdout,
        Some("stderr") => Stream::Stderr,
        _ => return Err(invalid("unknown frame")),
    };
    let len = header.get("len").and_then(Value::as_u64);
    let len = len.and_then(|len| usize::try_from(len).ok());
    let mut bytes = vec![0; len.ok_or_else(|| invalid("data frame without len"))?];
    input.read_exact(&mut bytes)?;
    Ok(Frame::Data(stream, bytes))
}

pub(crate) fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes with `write`, checks the bytes, and reads them back.
    fn check(write: impl Fn(&mut Vec<u8>) -> io::Result<()>, wire: &[u8], frame: &Frame) {
        let mut written = Vec::new();
        write(&mut written).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&written),
            String::from_utf8_lossy(wire)
        );
        let mut input = written.as_slice();
        assert_eq!(&read_frame(&mut input).unwrap(), frame);
        assert!(input.is_empty(), "the frame was not read to its end");
    }

    #[test]
    fn frames_have_the_documented_bytes() {
        let binary = b"a\n{\xff";
        check(
            |out| write_data(out, Stream::Stdout, binary),
            b"{\"stream\":\"stdout\",\"len\":4}\na\n{\xff",
            &Frame::Data(Stream::Stdout, binary.to_vec()),
        );
        check(
            |out| write_data(out, Stream::Stderr, b""),
            b"{\"stream\":\"stderr\",\"len\":0}\n",
            &Frame::Data(Stream::Stderr, Vec::new()),
        );
        let (code, route) = (128, Route::Git);
        check(
            |out| write_exit(out, code, route),
            b"{\"exit\":128,\"route\":\"git\"}\n",
            &Frame::Exit { code, route },
        );
        let (code, route) = (0, Route::Native);
        check(
            |out| write_exit(out, code, route),
            b"{\"exit\":0,\"route\":\"native\"}\n",
            &Frame::Exit { code, route },
        );
        check(write_fallback, b"{\"fallback\":true}\n", &Frame::Fallback);
        let code = ERROR_BAD_REQUEST.to_owned();
        check(
            |out| write_error(out, ERROR_BAD_REQUEST, "a \"quoted\"\nline"),
            b"{\"error\":\"bad-request\",\"message\":\"a \\\"quoted\\\"\\nline\"}\n",
            &Frame::Error { code },
        );
    }

    #[test]
    fn broken_input_is_an_error() {
        let end = read_frame(&mut &b""[..]).unwrap_err();
        assert_eq!(end.kind(), io::ErrorKind::UnexpectedEof);
        let cut = read_frame(&mut &b"{\"stream\":\"stdout\",\"len\":9}\nshort"[..]);
        assert_eq!(cut.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        for unknown in [
            &b"{\"exit\":0}\n"[..],
            b"{\"stream\":\"x\",\"len\":0}\n",
            b"{}\n",
        ] {
            let kind = read_frame(&mut &unknown[..]).unwrap_err().kind();
            assert_eq!(kind, io::ErrorKind::InvalidData);
        }
    }
}
