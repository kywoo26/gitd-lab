//! The calls the daemon answers in-process, recognized from their arguments.
//!
//! This is the one table of them. A client that is a process of its own
//! consults it before it connects (`policy::is_native`), and the daemon
//! parses every request with it before it looks at the repository. Each
//! command has a module here for its arguments and one in `gitd`'s `native`
//! for its answer; adding a command adds an arm to `parse` and to `gitd`'s
//! `native::answer`.

mod diff;
mod log;
mod rev_parse;
mod status;
mod submodule_status;

pub use log::{Ending, Log};
pub use status::{Format, Status, Untracked};

/// A call the daemon may answer in-process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// `git rev-parse HEAD`
    RevParseHead,
    /// `git log -n <N> --format=%H` and its spellings.
    Log(Log),
    /// `git status --porcelain=v2` and its switches, and `git status -z`.
    Status(Status),
    /// `git diff --name-status -z --diff-filter=ADMR --`
    DiffNameStatus,
    /// `git submodule status`
    SubmoduleStatus,
}

/// Recognizes `argv`, the arguments after `git`. `None` means the call is
/// not one the daemon answers; the real git has to run.
///
/// A leading `--no-pager` is accepted: requests never go to a terminal, so
/// it changes nothing. So is `--no-optional-locks`: it keeps git from
/// writing the index it refreshed, which the daemon never does.
pub fn parse(argv: &[String]) -> Option<Form> {
    let global = |arg: &&String| *arg == "--no-pager" || *arg == "--no-optional-locks";
    let start = argv.iter().take_while(global).count();
    let (command, rest) = argv[start..].split_first()?;
    match command.as_str() {
        "rev-parse" => rev_parse::parse(rest),
        "log" => log::parse(rest).map(Form::Log),
        "status" => status::parse(rest).map(Form::Status),
        "diff" => diff::parse(rest),
        "submodule" => submodule_status::parse(rest),
        _ => None,
    }
}

/// One call for every form, with the form it must parse to. Tests use it to
/// check that each form is registered in `parse` and reaches its answer in
/// the daemon. The match makes a new variant a build error here until it
/// has an example.
pub fn examples() -> Vec<(Form, &'static [&'static str])> {
    let log = Log {
        max_count: 1,
        ending: Ending::Terminator,
    };
    let status = Status {
        format: Format::V2,
        branch: true,
        nul: false,
        untracked: None,
    };
    let forms = [
        Form::RevParseHead,
        Form::Log(log),
        Form::Status(status),
        Form::DiffNameStatus,
        Form::SubmoduleStatus,
    ];
    forms
        .into_iter()
        .map(|form| {
            let argv: &'static [&'static str] = match form {
                Form::RevParseHead => &["rev-parse", "HEAD"],
                Form::SubmoduleStatus => &["submodule", "status"],
                Form::Log(_) => &["log", "-n", "1", "--format=%H"],
                Form::Status(_) => &["status", "--porcelain=v2", "-b"],
                Form::DiffNameStatus => {
                    &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"]
                }
            };
            (form, argv)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(argv: &[&str]) -> Option<Form> {
        let argv: Vec<String> = argv.iter().map(|&arg| arg.to_owned()).collect();
        parse(&argv)
    }

    #[test]
    fn every_example_parses_to_its_form() {
        for (expected, argv) in examples() {
            assert_eq!(form(argv), Some(expected), "{argv:?}");
        }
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
            (
                &["--no-optional-locks", "rev-parse", "HEAD"],
                Some(Form::RevParseHead),
            ),
            (
                &["--no-optional-locks", "status", "--porcelain=2", "-z"],
                Some(Form::Status(Status {
                    format: Format::V2,
                    branch: false,
                    nul: true,
                    untracked: None,
                })),
            ),
            (
                &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"],
                Some(Form::DiffNameStatus),
            ),
            (&["diff"], None),
            (&[], None),
            (&["--no-pager"], None),
            (&["--no-optional-locks"], None),
            (&["status", "--no-optional-locks", "--porcelain=v2"], None),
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
