//! Wire format between a client and `gitd`.
//!
//! A request is one line of JSON: `{"cwd":"...","argv":["status"]}`. The
//! response is a list of frames. A frame is one line of JSON and, when that
//! line has `len`, that many raw bytes after it:
//!
//! ```text
//! {"stream":"stdout","len":123}\n<123 bytes>
//! {"stream":"stderr","len":45}\n<45 bytes>
//! {"exit":0,"route":"git"}\n
//! ```
//!
//! The exit frame ends the response. A connection can carry several requests,
//! one after another.

use std::io::{self, BufRead, BufReader, Read, Write};

use serde_json::{Value, json};

/// Exit code the daemon reports when it could not run the request at all.
pub const EXIT_DAEMON_ERROR: i32 = 255;

/// One git invocation: the directory to run in and the arguments after `git`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub cwd: String,
    pub argv: Vec<String>,
}

impl Request {
    /// The request as its wire line, newline included.
    pub fn to_line(&self) -> String {
        let mut line = json!({"cwd": self.cwd, "argv": self.argv}).to_string();
        line.push('\n');
        line
    }

    pub fn parse(line: &[u8]) -> io::Result<Self> {
        let value: Value = serde_json::from_slice(line)?;
        let cwd = value.get("cwd").and_then(Value::as_str);
        let argv = value
            .get("argv")
            .and_then(Value::as_array)
            .and_then(|items| {
                let strings = items.iter().map(|item| item.as_str().map(str::to_owned));
                strings.collect::<Option<Vec<_>>>()
            });
        match (cwd, argv) {
            (Some(cwd), Some(argv)) => Ok(Self {
                cwd: cwd.to_owned(),
                argv,
            }),
            _ => Err(invalid(
                "request needs a string cwd and a string array argv",
            )),
        }
    }
}

/// Which output of git a data frame carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// How the daemon handled a request. Benchmarks count these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Ran the real git.
    Git,
    /// Answered in-process without starting git.
    Native,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Data(Stream, Vec<u8>),
    Exit { code: i32, route: Route },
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
        Route::Git => "git",
        Route::Native => "native",
    };
    out.write_all(format!("{{\"exit\":{code},\"route\":\"{route}\"}}\n").as_bytes())?;
    out.flush()
}

/// Reads one frame. The end of input is an error: a response is only complete
/// once its exit frame has arrived.
pub fn read_frame(input: &mut impl BufRead) -> io::Result<Frame> {
    let mut line = Vec::new();
    if input.read_until(b'\n', &mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "connection closed before the exit frame",
        ));
    }
    let header: Value = serde_json::from_slice(&line)?;
    if let Some(code) = header.get("exit").and_then(Value::as_i64) {
        let code = i32::try_from(code).map_err(|_| invalid("exit code out of range"))?;
        let route = match header.get("route").and_then(Value::as_str) {
            Some("git") => Route::Git,
            Some("native") => Route::Native,
            _ => return Err(invalid("exit frame without a known route")),
        };
        return Ok(Frame::Exit { code, route });
    }
    let stream = match header.get("stream").and_then(Value::as_str) {
        Some("stdout") => Stream::Stdout,
        Some("stderr") => Stream::Stderr,
        _ => return Err(invalid("frame is neither data nor exit")),
    };
    let len = header.get("len").and_then(Value::as_u64);
    let len = len.and_then(|len| usize::try_from(len).ok());
    let mut bytes = vec![0; len.ok_or_else(|| invalid("data frame without len"))?];
    input.read_exact(&mut bytes)?;
    Ok(Frame::Data(stream, bytes))
}

/// Sends `request` and copies the response to `stdout` and `stderr`. Returns
/// the exit frame's code and route. Fails if the connection ends early; the
/// request is never sent twice, because git may already have run.
pub fn roundtrip<C>(
    conn: &C,
    request: &Request,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<(i32, Route)>
where
    for<'a> &'a C: Read + Write,
{
    let mut writer = conn;
    writer.write_all(request.to_line().as_bytes())?;
    writer.flush()?;
    let mut reader = BufReader::new(conn);
    loop {
        match read_frame(&mut reader)? {
            Frame::Data(Stream::Stdout, bytes) => write_flush(stdout, &bytes)?,
            Frame::Data(Stream::Stderr, bytes) => write_flush(stderr, &bytes)?,
            Frame::Exit { code, route } => return Ok((code, route)),
        }
    }
}

fn write_flush(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    out.write_all(bytes)?;
    out.flush()
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_survives_the_wire() {
        let request = Request {
            cwd: "C:\\repo \"x\"".to_owned(),
            argv: vec!["log".to_owned(), "--format=%s\n".to_owned()],
        };
        let line = request.to_line();
        assert_eq!(line.matches('\n').count(), 1, "a request is one line");
        assert_eq!(Request::parse(line.as_bytes()).unwrap(), request);
        assert!(Request::parse(br#"{"cwd":"/","argv":[1]}"#).is_err());
    }

    #[test]
    fn frames_have_the_documented_bytes() {
        let mut wire = Vec::new();
        write_data(&mut wire, Stream::Stdout, b"a\n{\xff").unwrap();
        write_data(&mut wire, Stream::Stderr, b"").unwrap();
        write_exit(&mut wire, 128, Route::Git).unwrap();
        let expected: &[u8] = b"{\"stream\":\"stdout\",\"len\":4}\na\n{\xff\
            {\"stream\":\"stderr\",\"len\":0}\n{\"exit\":128,\"route\":\"git\"}\n";
        assert_eq!(wire, expected);

        let mut input = wire.as_slice();
        let data = Frame::Data(Stream::Stdout, b"a\n{\xff".to_vec());
        assert_eq!(read_frame(&mut input).unwrap(), data);
        let empty = Frame::Data(Stream::Stderr, Vec::new());
        assert_eq!(read_frame(&mut input).unwrap(), empty);
        let exit = Frame::Exit {
            code: 128,
            route: Route::Git,
        };
        assert_eq!(read_frame(&mut input).unwrap(), exit);
        let end = read_frame(&mut input).unwrap_err();
        assert_eq!(end.kind(), io::ErrorKind::UnexpectedEof);
    }
}
