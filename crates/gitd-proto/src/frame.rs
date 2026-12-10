//! Response frames: one line of JSON and, when that line has `len`, that many
//! raw bytes after it. git output is not always UTF-8, so it never goes into
//! the JSON.

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

use crate::line::{self, Line};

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

/// The longest header line, LF included.
pub const MAX_HEADER_BYTES: usize = 4096;
/// The most bytes one data frame carries.
pub const MAX_DATA_BYTES: usize = 1 << 20;
/// An error frame's message is cut to this many characters, which keeps the
/// header inside its limit however the message is escaped.
const MAX_MESSAGE_CHARS: usize = 256;

/// Writes `bytes` as data frames. Nothing is written for no bytes.
pub fn write_data(out: &mut impl Write, stream: Stream, bytes: &[u8]) -> io::Result<()> {
    write_frames(out, stream, bytes, b"")
}

/// Native output is ready in full. Send its last data frame and exit frame
/// together so the reader can receive the complete reply in one pipe write.
pub fn write_native_reply(out: &mut impl Write, stdout: &[u8], code: i32) -> io::Result<()> {
    let exit = exit_line(code, Route::Native);
    write_frames(out, Stream::Stdout, stdout, exit.as_bytes())?;
    out.flush()
}

fn write_frames(
    out: &mut impl Write,
    stream: Stream,
    bytes: &[u8],
    last_header: &[u8],
) -> io::Result<()> {
    if bytes.is_empty() {
        return out.write_all(last_header);
    }
    let name = match stream {
        Stream::Stdout => "stdout",
        Stream::Stderr => "stderr",
    };
    let mut chunks = bytes.chunks(MAX_DATA_BYTES).peekable();
    while let Some(chunk) = chunks.next() {
        let header = format!("{{\"stream\":\"{name}\",\"len\":{}}}\n", chunk.len());
        let trailer = if chunks.peek().is_none() {
            last_header
        } else {
            b""
        };
        let mut frame = Vec::with_capacity(header.len() + chunk.len() + trailer.len());
        frame.extend_from_slice(header.as_bytes());
        frame.extend_from_slice(chunk);
        frame.extend_from_slice(trailer);
        out.write_all(&frame)?;
    }
    Ok(())
}

fn exit_line(code: i32, route: Route) -> String {
    let route = match route {
        Route::Native => "native",
        Route::Git => "git",
    };
    format!("{{\"exit\":{code},\"route\":\"{route}\"}}\n")
}

pub fn write_exit(out: &mut impl Write, code: i32, route: Route) -> io::Result<()> {
    out.write_all(exit_line(code, route).as_bytes())?;
    out.flush()
}

pub fn write_fallback(out: &mut impl Write) -> io::Result<()> {
    out.write_all(b"{\"fallback\":true}\n")?;
    out.flush()
}

pub fn write_error(out: &mut impl Write, code: &str, message: &str) -> io::Result<()> {
    let message: String = message.chars().take(MAX_MESSAGE_CHARS).collect();
    let line = json!({"error": code, "message": message}).to_string();
    out.write_all(format!("{line}\n").as_bytes())?;
    out.flush()
}

/// The fields that say what kind of frame a header is. A header has exactly
/// one of them.
const KINDS: [&str; 4] = ["stream", "exit", "fallback", "error"];

/// Reads one frame and checks it against the protocol. Anything that is not
/// a complete, valid frame is an error, including the end of input: a
/// response is only complete once its last frame has arrived.
pub fn read_frame(input: &mut impl BufRead) -> io::Result<Frame> {
    let line = match line::read(input, MAX_HEADER_BYTES)? {
        Line::Whole(line) => line,
        Line::TooLong => return Err(invalid("frame header is too long")),
        Line::End | Line::Cut => {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the daemon closed the connection before the response was complete",
            ));
        }
    };
    let header: Value = serde_json::from_slice(&line)?;
    let fields = header.as_object();
    let fields = fields.ok_or_else(|| invalid("frame header is not an object"))?;
    let mut kinds = KINDS.iter().filter(|&&kind| fields.contains_key(kind));
    let (Some(&kind), None) = (kinds.next(), kinds.next()) else {
        return Err(invalid("frame header must have exactly one kind"));
    };
    // Bytes follow a data header only. Elsewhere `len` would desynchronize
    // a reader that trusted it.
    if kind != "stream" && fields.contains_key("len") {
        return Err(invalid("only a data frame has len"));
    }
    let text = |name| fields.get(name).and_then(Value::as_str);
    match kind {
        "exit" => {
            let code = fields.get("exit").and_then(Value::as_i64);
            let code = code.and_then(|code| i32::try_from(code).ok());
            let code = code.ok_or_else(|| invalid("exit is not a 32-bit integer"))?;
            let route = match text("route") {
                Some("native") => Route::Native,
                Some("git") => Route::Git,
                _ => return Err(invalid("exit frame without a known route")),
            };
            Ok(Frame::Exit { code, route })
        }
        "fallback" if fields.get("fallback") == Some(&Value::Bool(true)) => Ok(Frame::Fallback),
        "fallback" => Err(invalid("fallback is not true")),
        "error" => match (text("error"), text("message")) {
            (Some(code), Some(_)) => Ok(Frame::Error {
                code: code.to_owned(),
            }),
            _ => Err(invalid("error frame needs a string error and message")),
        },
        _ => {
            let stream = match text("stream") {
                Some("stdout") => Stream::Stdout,
                Some("stderr") => Stream::Stderr,
                _ => return Err(invalid("unknown stream")),
            };
            let len = fields.get("len").and_then(Value::as_u64);
            let len = len.and_then(|len| usize::try_from(len).ok());
            let len = len.filter(|&len| len <= MAX_DATA_BYTES);
            let len = len.ok_or_else(|| invalid("data frame without a len within the limit"))?;
            let mut bytes = vec![0; len];
            input.read_exact(&mut bytes).map_err(|error| {
                if error.kind() == io::ErrorKind::UnexpectedEof {
                    io::Error::new(
                        error.kind(),
                        "the daemon closed the connection before the response was complete",
                    )
                } else {
                    error
                }
            })?;
            Ok(Frame::Data(stream, bytes))
        }
    }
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

    fn read(wire: &[u8]) -> io::Result<Frame> {
        read_frame(&mut &wire[..])
    }

    #[test]
    fn frames_have_the_documented_bytes() {
        let binary = b"a\n{\xff";
        check(
            |out| write_data(out, Stream::Stdout, binary),
            b"{\"stream\":\"stdout\",\"len\":4}\na\n{\xff",
            &Frame::Data(Stream::Stdout, binary.to_vec()),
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
    fn tolerated_variations_are_read() {
        let empty = Frame::Data(Stream::Stderr, Vec::new());
        assert_eq!(read(b"{\"stream\":\"stderr\",\"len\":0}\n").unwrap(), empty);
        // Fields this version does not know are ignored, as are error codes.
        let exit = b"{\"exit\":-1,\"route\":\"git\",\"ms\":3,\"note\":{\"a\":[]}}\n";
        let (code, route) = (-1, Route::Git);
        assert_eq!(read(exit).unwrap(), Frame::Exit { code, route });
        let code = "from-the-future".to_owned();
        let error = b"{\"error\":\"from-the-future\",\"message\":\"\",\"retry\":1}\n";
        assert_eq!(read(error).unwrap(), Frame::Error { code });
    }

    #[test]
    fn writers_stay_inside_the_limits() {
        let mut wire = Vec::new();
        write_data(&mut wire, Stream::Stdout, &vec![b'x'; MAX_DATA_BYTES + 1]).unwrap();
        write_data(&mut wire, Stream::Stdout, b"").unwrap();
        let mut input = wire.as_slice();
        let sizes = [MAX_DATA_BYTES, 1].map(|size| {
            let frame = read_frame(&mut input).unwrap();
            assert_eq!(frame, Frame::Data(Stream::Stdout, vec![b'x'; size]));
        });
        assert_eq!((sizes.len(), input.len()), (2, 0));

        let mut wire = Vec::new();
        write_error(&mut wire, ERROR_FAILED, &"\u{1}".repeat(10_000)).unwrap();
        assert!(wire.len() <= MAX_HEADER_BYTES, "{}", wire.len());
        assert!(read(&wire).is_ok());
    }

    #[test]
    fn an_unfinished_frame_is_the_end_of_input() {
        let unfinished: [&[u8]; 4] = [
            b"",
            // Everything but the final LF.
            b"{\"exit\":0,\"route\":\"git\"}",
            b"{\"fallback\":true}",
            b"{\"stream\":\"stdout\",\"len\":9}\nshort",
        ];
        for wire in unfinished {
            let kind = read(wire).unwrap_err().kind();
            assert_eq!(kind, io::ErrorKind::UnexpectedEof, "{wire:?}");
        }
    }

    #[test]
    fn invalid_frames_are_rejected() {
        let long_header = format!("{{\"error\":\"x\",\"message\":\"{}\"}}\n", "m".repeat(5000));
        let big = format!("{{\"stream\":\"stdout\",\"len\":{}}}\n", MAX_DATA_BYTES + 1);
        let invalid: [&[u8]; 19] = [
            b"not json\n",
            b"[]\n",
            b"{}\n",
            b"{\"len\":3}\nabc",
            long_header.as_bytes(),
            // More than one kind.
            b"{\"exit\":0,\"route\":\"git\",\"fallback\":true}\n",
            b"{\"exit\":0,\"route\":\"git\",\"error\":\"x\",\"message\":\"\"}\n",
            b"{\"stream\":\"stdout\",\"len\":0,\"exit\":0,\"route\":\"git\"}\n",
            // `len` where no bytes follow.
            b"{\"exit\":0,\"route\":\"git\",\"len\":4}\nabcd",
            b"{\"fallback\":true,\"len\":0}\n",
            // Required fields missing or of the wrong type.
            b"{\"exit\":0}\n",
            b"{\"exit\":\"0\",\"route\":\"git\"}\n",
            b"{\"exit\":4294967296,\"route\":\"git\"}\n",
            b"{\"exit\":0,\"route\":\"other\"}\n",
            b"{\"fallback\":false}\n",
            b"{\"error\":\"x\"}\n",
            b"{\"error\":1,\"message\":\"\"}\n",
            b"{\"stream\":\"stdin\",\"len\":0}\n",
            big.as_bytes(),
        ];
        for wire in invalid {
            let kind = read(wire).unwrap_err().kind();
            let shown = String::from_utf8_lossy(&wire[..wire.len().min(60)]);
            assert_eq!(kind, io::ErrorKind::InvalidData, "{shown}");
        }
        let negative = read(b"{\"stream\":\"stdout\",\"len\":-1}\n").unwrap_err();
        assert_eq!(negative.kind(), io::ErrorKind::InvalidData);
    }
}
