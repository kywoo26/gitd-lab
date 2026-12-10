//! The request line a client sends.

use std::io::{self, BufRead};
use std::path::Path;

use serde_json::{Value, json};

use crate::VERSION;
use crate::env::Env;
use crate::line::{self, Line};

/// The longest request line, LF included.
pub const MAX_REQUEST_BYTES: usize = 1 << 20;

/// One git invocation: the directory to run in, the arguments after `git`,
/// and the part of the caller's environment that can change the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub cwd: String,
    pub argv: Vec<String>,
    /// `None` when the caller did not send it. The daemon then answers
    /// nothing in-process.
    pub env: Option<Env>,
}

/// Why a request line was not accepted.
#[derive(Debug, PartialEq, Eq)]
pub enum RequestError {
    /// The line is JSON but names a protocol version other than ours.
    UnsupportedVersion,
    /// The line is not a request of our version.
    Malformed(String),
}

impl Request {
    /// The request as its wire line, newline included.
    pub fn to_line(&self) -> String {
        let mut line = json!({"v": VERSION, "cwd": self.cwd, "argv": self.argv});
        if let Some(env) = &self.env {
            line["env"] = json!(env);
        }
        let mut line = line.to_string();
        line.push('\n');
        line
    }

    /// Parses a request line. The version is checked before anything else,
    /// because other versions may shape the rest differently.
    pub fn parse(line: &[u8]) -> Result<Self, RequestError> {
        let malformed = |why: &str| RequestError::Malformed(why.to_owned());
        let value: Value =
            serde_json::from_slice(line).map_err(|error| malformed(&error.to_string()))?;
        if !value.is_object() {
            return Err(malformed("not a JSON object"));
        }
        if value.get("v").and_then(Value::as_u64) != Some(VERSION) {
            return Err(RequestError::UnsupportedVersion);
        }
        let cwd = value.get("cwd").and_then(Value::as_str);
        let argv = value
            .get("argv")
            .and_then(Value::as_array)
            .and_then(|items| {
                let strings = items.iter().map(|item| item.as_str().map(str::to_owned));
                strings.collect::<Option<Vec<_>>>()
            });
        let env = match value.get("env") {
            None => None,
            Some(env) => {
                let env = env.as_object().and_then(|vars| {
                    let vars = vars.iter().map(|(name, value)| {
                        value.as_str().map(|value| (name.clone(), value.to_owned()))
                    });
                    vars.collect::<Option<Env>>()
                });
                Some(env.ok_or_else(|| malformed("env must be an object of strings"))?)
            }
        };
        match (cwd, argv) {
            // A relative path would be resolved against the daemon's directory.
            (Some(cwd), Some(_)) if !Path::new(cwd).is_absolute() => {
                Err(malformed("cwd must be an absolute path"))
            }
            (Some(cwd), Some(argv)) => Ok(Self {
                cwd: cwd.to_owned(),
                argv,
                env,
            }),
            _ => Err(malformed(
                "cwd must be a string and argv an array of strings",
            )),
        }
    }
}

/// Reads the next request from a connection. `None` is the client closing
/// the connection between requests.
///
/// A line that ends without its LF is an error and is never parsed: the
/// client may have been cut off in the middle of it.
pub fn read(input: &mut impl BufRead) -> io::Result<Option<Result<Request, RequestError>>> {
    Ok(match line::read(input, MAX_REQUEST_BYTES)? {
        Line::End => None,
        Line::Whole(line) => Some(Request::parse(&line)),
        Line::TooLong => {
            let why = format!("request line is longer than {MAX_REQUEST_BYTES} bytes");
            Some(Err(RequestError::Malformed(why)))
        }
        Line::Cut => {
            let why = "the request line ended without a newline";
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, why));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absolute path on the platform the tests run on.
    const CWD: &str = if cfg!(windows) {
        "C:\\repo \"x\""
    } else {
        "/repo \"x\""
    };

    fn request(argv: &[&str]) -> Request {
        Request {
            cwd: CWD.to_owned(),
            argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
            env: None,
        }
    }

    #[test]
    fn request_survives_the_wire() {
        let mut request = request(&["log", "--format=%s\n"]);
        let line = request.to_line();
        assert_eq!(line.matches('\n').count(), 1, "a request is one line");
        assert!(line.contains("\"v\":2"), "{line}");
        assert!(!line.contains("env"), "{line}");
        assert_eq!(Request::parse(line.as_bytes()), Ok(request.clone()));

        let env = [("TZ", "UTC\n"), ("LANG", "")];
        let env = env.map(|(name, value)| (name.to_owned(), value.to_owned()));
        request.env = Some(Env::from(env));
        let line = request.to_line();
        assert_eq!(line.matches('\n').count(), 1, "a request is one line");
        assert_eq!(Request::parse(line.as_bytes()), Ok(request));
    }

    #[test]
    fn other_versions_are_told_apart_from_garbage() {
        let unsupported = Err(RequestError::UnsupportedVersion);
        // Fields of a later version must not matter.
        assert_eq!(Request::parse(br#"{"v":3,"dir":"/"}"#), unsupported);
        // Version 1 had no `env`; its clients get the refusal and run git.
        let one = br#"{"v":1,"cwd":"/","argv":["rev-parse","HEAD"]}"#;
        assert_eq!(Request::parse(one), unsupported);
        assert_eq!(Request::parse(br#"{"cwd":"/","argv":[]}"#), unsupported);
        let malformed: [&[u8]; 6] = [
            b"not json",
            b"[1]",
            br#"{"v":2,"cwd":"/","argv":[1]}"#,
            br#"{"v":2,"cwd":"relative/dir","argv":[]}"#,
            br#"{"v":2,"cwd":"/","argv":[],"env":["TZ"]}"#,
            br#"{"v":2,"cwd":"/","argv":[],"env":{"TZ":null}}"#,
        ];
        for line in malformed {
            let parsed = Request::parse(line);
            assert!(
                matches!(parsed, Err(RequestError::Malformed(_))),
                "{parsed:?}"
            );
        }
    }

    #[test]
    fn reading_requires_the_newline_and_respects_the_limit() {
        let line = request(&["status"]).to_line();
        let mut two = [line.as_bytes(), line.as_bytes()].concat();
        let mut input = two.as_slice();
        assert_eq!(read(&mut input).unwrap(), Some(Ok(request(&["status"]))));
        assert_eq!(read(&mut input).unwrap(), Some(Ok(request(&["status"]))));
        assert_eq!(read(&mut input).unwrap(), None);

        // The same bytes without the final LF are a cut-off request.
        two.pop();
        let mut input = two.as_slice();
        assert!(read(&mut input).unwrap().is_some());
        assert_eq!(
            read(&mut input).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );

        // A line of exactly the limit is accepted; one byte more is not.
        let padding = MAX_REQUEST_BYTES - request(&[""]).to_line().len();
        let longest = request(&["x".repeat(padding).as_str()]);
        assert_eq!(longest.to_line().len(), MAX_REQUEST_BYTES);
        let mut input = longest.to_line().into_bytes();
        assert_eq!(read(&mut input.as_slice()).unwrap(), Some(Ok(longest)));
        input.insert(0, b' ');
        let refused = read(&mut input.as_slice()).unwrap();
        assert!(
            matches!(refused, Some(Err(RequestError::Malformed(_)))),
            "{refused:?}"
        );
    }
}
