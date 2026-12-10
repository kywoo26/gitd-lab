//! `git log -n <N> --format=%H`: the ids of the first N commits from HEAD.

/// How the ids are put together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// `tformat:` (and a bare `%H`): every id ends with a newline.
    Terminator,
    /// `format:`: a newline between ids, none after the last.
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log {
    /// At most this many commits. git keeps the count in an `int`.
    pub max_count: u32,
    pub ending: Ending,
}

/// Exactly one count and one format, in either order. The spellings are the
/// ones the parity tests run against git:
///
/// - count: `-n N`, `-nN`, `-N`, `--max-count=N`, `--max-count N`
/// - format: `--format=%H`, `--format=tformat:%H`, `--pretty=%H`,
///   `--pretty=tformat:%H`, `--format=format:%H`, `--pretty=format:%H`
///
/// A count is plain decimal digits. git also takes a sign and leading
/// blanks, and a negative count means no limit; those stay with git.
pub(super) fn parse(args: &[String]) -> Option<Log> {
    let (mut max_count, mut ending) = (None, None);
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if let Some(found) = format(arg) {
            ending.replace(found).is_none().then_some(())?;
            continue;
        }
        let digits = match arg {
            "-n" | "--max-count" => args.next()?,
            _ => arg
                .strip_prefix("--max-count=")
                .or_else(|| arg.strip_prefix("-n"))
                .or_else(|| arg.strip_prefix('-').filter(|rest| rest.starts_with(digit)))?,
        };
        max_count.replace(count(digits)?).is_none().then_some(())?;
    }
    Some(Log {
        max_count: max_count?,
        ending: ending?,
    })
}

fn digit(c: char) -> bool {
    c.is_ascii_digit()
}

/// A count that git parses to the same number: digits only, within `int`.
fn count(digits: &str) -> Option<u32> {
    if digits.is_empty() || !digits.chars().all(digit) {
        return None;
    }
    let count: u32 = digits.parse().ok()?;
    (i32::try_from(count).is_ok()).then_some(count)
}

fn format(arg: &str) -> Option<Ending> {
    match arg {
        "--format=%H" | "--format=tformat:%H" | "--pretty=%H" | "--pretty=tformat:%H" => {
            Some(Ending::Terminator)
        }
        "--format=format:%H" | "--pretty=format:%H" => Some(Ending::Separator),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Log> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        parse(&args)
    }

    fn log(max_count: u32, ending: Ending) -> Log {
        Log { max_count, ending }
    }

    #[test]
    fn every_spelling_of_count_and_format() {
        use Ending::{Separator, Terminator};
        let cases: &[(&[&str], Log)] = &[
            (&["-n", "20", "--format=%H"], log(20, Terminator)),
            (&["--format=%H", "-n", "20"], log(20, Terminator)),
            (&["-n20", "--format=%H"], log(20, Terminator)),
            (&["-20", "--format=%H"], log(20, Terminator)),
            (&["--max-count=20", "--format=%H"], log(20, Terminator)),
            (&["--max-count", "20", "--format=%H"], log(20, Terminator)),
            (&["-n", "020", "--format=%H"], log(20, Terminator)),
            (&["-n", "0", "--format=%H"], log(0, Terminator)),
            (
                &["-n", "2147483647", "--format=%H"],
                log(i32::MAX as u32, Terminator),
            ),
            (&["-1", "--format=tformat:%H"], log(1, Terminator)),
            (&["-1", "--pretty=%H"], log(1, Terminator)),
            (&["-1", "--pretty=tformat:%H"], log(1, Terminator)),
            (&["-1", "--format=format:%H"], log(1, Separator)),
            (&["-1", "--pretty=format:%H"], log(1, Separator)),
        ];
        for (args, expected) in cases {
            assert_eq!(parsed(args).as_ref(), Some(expected), "{args:?}");
        }
    }

    #[test]
    fn anything_else_stays_with_git() {
        let cases: &[&[&str]] = &[
            &["--format=%H"],
            &["-n", "3"],
            &["-n", "3", "--format=%h"],
            &["-n", "3", "--format=%H%n"],
            &["-n", "3", "--format", "%H"],
            &["-n", "3", "--oneline"],
            &["-n", "-1", "--format=%H"],
            &["-n", "+1", "--format=%H"],
            &["-n", " 1", "--format=%H"],
            &["-n", "x", "--format=%H"],
            &["-n", "", "--format=%H"],
            &["-n"],
            &["-n", "2147483648", "--format=%H"],
            &["-n", "99999999999", "--format=%H"],
            &["-n", "1", "-n", "2", "--format=%H"],
            &["-n", "1", "--format=%H", "--format=%H"],
            &["-n", "1", "--format=%H", "HEAD"],
            &["-n", "1", "--format=%H", "--"],
            &["-n", "1", "--format=%H", "--", "file"],
            &["-n", "1", "--format=%H", "--all"],
            &["-n", "1", "--format=%H", "--first-parent"],
            &["-", "--format=%H"],
            &["-x1", "--format=%H"],
        ];
        for args in cases {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
