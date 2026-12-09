//! The calls the daemon answers in-process, recognized from their arguments.
//!
//! This is the one table of them. A client that is a process of its own
//! consults it before it connects (`policy::is_native`), and the daemon
//! parses every request with it before it looks at the repository. Each
//! command has a module here for its arguments and one in `gitd`'s `native`
//! for its answer; adding a command adds an arm to `parse` and to `gitd`'s
//! `native::answer`.

mod log;
mod rev_parse;

pub use log::{Ending, Log};

/// A call the daemon may answer in-process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// `git rev-parse HEAD`
    RevParseHead,
    /// `git log -n <N> --format=%H` and its spellings.
    Log(Log),
}

/// Recognizes `argv`, the arguments after `git`. `None` means the call is
/// not one the daemon answers; the real git has to run.
///
/// A leading `--no-pager` is accepted: requests never go to a terminal, so
/// it changes nothing.
pub fn parse(argv: &[String]) -> Option<Form> {
    let start = argv.iter().take_while(|arg| *arg == "--no-pager").count();
    let (command, rest) = argv[start..].split_first()?;
    match command.as_str() {
        "rev-parse" => rev_parse::parse(rest),
        "log" => log::parse(rest).map(Form::Log),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(argv: &[&str]) -> Option<Form> {
        let argv: Vec<String> = argv.iter().map(|&arg| arg.to_owned()).collect();
        parse(&argv)
    }

    #[test]
    fn commands_are_told_apart() {
        let log = Form::Log(Log {
            max_count: 1,
            ending: Ending::Terminator,
        });
        let cases: &[(&[&str], Option<Form>)] = &[
            (&["rev-parse", "HEAD"], Some(Form::RevParseHead)),
            (
                &["--no-pager", "rev-parse", "HEAD"],
                Some(Form::RevParseHead),
            ),
            (&["log", "-1", "--format=%H"], Some(log.clone())),
            (
                &["--no-pager", "--no-pager", "log", "-1", "--format=%H"],
                Some(log),
            ),
            (&[], None),
            (&["--no-pager"], None),
            (&["-c", "x.y=z", "rev-parse", "HEAD"], None),
            (&["--git-dir=.git", "rev-parse", "HEAD"], None),
            (&["status"], None),
            (&["HEAD", "rev-parse"], None),
        ];
        for (argv, expected) in cases {
            assert_eq!(&form(argv), expected, "{argv:?}");
        }
    }
}
