//! The request line a client sends.

use serde_json::{Value, json};

use crate::VERSION;

/// One git invocation: the directory to run in and the arguments after `git`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub cwd: String,
    pub argv: Vec<String>,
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
        let mut line = json!({"v": VERSION, "cwd": self.cwd, "argv": self.argv}).to_string();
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
        match (cwd, argv) {
            (Some(cwd), Some(argv)) => Ok(Self {
                cwd: cwd.to_owned(),
                argv,
            }),
            _ => Err(malformed(
                "cwd must be a string and argv an array of strings",
            )),
        }
    }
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
        assert!(line.contains("\"v\":1"), "{line}");
        assert_eq!(Request::parse(line.as_bytes()), Ok(request));
    }

    #[test]
    fn other_versions_are_told_apart_from_garbage() {
        let unsupported = Err(RequestError::UnsupportedVersion);
        // Fields of a later version must not matter.
        assert_eq!(Request::parse(br#"{"v":2,"dir":"/"}"#), unsupported);
        assert_eq!(Request::parse(br#"{"cwd":"/","argv":[]}"#), unsupported);
        for line in [&b"not json"[..], b"[1]", br#"{"v":1,"cwd":"/","argv":[1]}"#] {
            let parsed = Request::parse(line);
            assert!(
                matches!(parsed, Err(RequestError::Malformed(_))),
                "{parsed:?}"
            );
        }
    }
}
