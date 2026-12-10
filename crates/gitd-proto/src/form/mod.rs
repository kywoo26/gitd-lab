//! The calls the daemon answers in-process, recognized from their arguments.
//!
//! This is the one table of them. A client that is a process of its own
//! consults it before it connects (`policy::is_native`), and the daemon
//! parses every request with it before it looks at the repository. Each
//! command has a module here for its arguments and one in `gitd`'s `native`
//! for its answer; adding a command adds an arm to `parse` and to `gitd`'s
//! `native::answer`.

mod config_get;
mod diff;
mod for_each_ref;
mod log;
mod rev_parse;
mod status;
mod submodule_status;

pub use config_get::ConfigGet;
pub use for_each_ref::{Atom, ForEachRef};
pub use log::{Ending, Log, Part};
pub use status::{Format, Status, Untracked};

/// A call the daemon may answer in-process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// `git rev-parse HEAD`
    RevParseHead,
    /// `git log -n <N> --format=<template> [-z]` and its spellings, maybe
    /// after `-c i18n.logOutputEncoding=UTF-8`.
    Log(Log),
    /// `git status --porcelain=v2` and its switches, and `git status -z`.
    Status(Status),
    /// `git diff --name-status -z --diff-filter=ADMR --`
    DiffNameStatus,
    ForEachRef(ForEachRef),
    /// `git config --get <key>`
    ConfigGet(ConfigGet),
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
    let argv = &argv[start..];
    if let [c, setting, command, rest @ ..] = argv
        && c == "-c"
        && setting == "i18n.logOutputEncoding=UTF-8"
        && command == "log"
    {
        return log::parse(rest, true).map(Form::Log);
    }
    let (command, rest) = argv.split_first()?;
    match command.as_str() {
        "rev-parse" => rev_parse::parse(rest),
        "for-each-ref" => for_each_ref::parse(rest).map(Form::ForEachRef),
        "log" => log::parse(rest, false).map(Form::Log),
        "status" => status::parse(rest).map(Form::Status),
        "diff" => diff::parse(rest),
        "config" => config_get::parse(rest).map(Form::ConfigGet),
        "submodule" => submodule_status::parse(rest),
        _ => None,
    }
}

/// One call for every form, with the form it must parse to. Tests use it to
/// check that each form is registered in `parse` and reaches its answer in
/// the daemon.
pub fn examples() -> Vec<(Form, &'static [&'static str])> {
    let log = Log {
        max_count: 1,
        ending: Ending::Terminator,
        nul: false,
        template: vec![Part::Hash],
        utf8_output: false,
    };
    let status = Status {
        format: Format::V2,
        branch: true,
        nul: false,
        untracked: None,
    };
    let status_v1 = Status {
        format: Format::V1,
        branch: false,
        nul: true,
        untracked: Some(Untracked::All),
    };
    let log_template = Log {
        max_count: 1,
        ending: Ending::Terminator,
        nul: true,
        template: vec![
            Part::Hash,
            Part::Literal("\n".into()),
            Part::AuthorName,
            Part::Literal("\n".into()),
            Part::AuthorEmail,
            Part::Literal("\n".into()),
            Part::AuthorTime,
            Part::Literal("\n".into()),
            Part::CommitterTime,
            Part::Literal("\n".into()),
            Part::Parents,
            Part::Literal("\n".into()),
            Part::Decorations,
            Part::Literal("\n".into()),
            Part::Body,
        ],
        utf8_output: true,
    };
    let config_get = ConfigGet {
        section: "core".to_owned(),
        subsection: None,
        name: "bare".to_owned(),
    };
    let (refs, tracking) = for_each_ref::example();
    let (objects, object_query) = for_each_ref::objects_example();
    [
        Form::RevParseHead,
        Form::Log(log),
        Form::Log(log_template),
        Form::Status(status),
        Form::Status(status_v1),
        Form::DiffNameStatus,
        Form::ConfigGet(config_get),
        Form::ForEachRef(refs),
        Form::ForEachRef(objects),
        Form::SubmoduleStatus,
    ]
    .into_iter()
    .map(|form| {
        let argv: &'static [&'static str] = match &form {
            Form::RevParseHead => &["rev-parse", "HEAD"],
            Form::Log(log) if log.utf8_output => &[
                "-c",
                "i18n.logOutputEncoding=UTF-8",
                "log",
                "-n",
                "1",
                "--format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B",
                "-z",
            ],
            Form::Log(_) => &["log", "-n", "1", "--format=%H"],
            Form::Status(status) if status.format == Format::V1 => &["status", "-z", "-uall"],
            Form::Status(_) => &["status", "--porcelain=v2", "-b"],
            Form::DiffNameStatus => &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"],
            Form::ConfigGet(_) => &["config", "--get", "core.bare"],
            Form::ForEachRef(refs) if refs.atoms.contains(&Atom::PeeledObjectName) => object_query,
            Form::SubmoduleStatus => &["submodule", "status"],
            Form::ForEachRef(_) => tracking,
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
        let log = |utf8_output| {
            Form::Log(Log {
                max_count: 1,
                ending: Ending::Terminator,
                nul: false,
                template: vec![Part::Hash],
                utf8_output,
            })
        };
        let cases: &[(&[&str], Option<Form>)] = &[
            (&["rev-parse", "HEAD"], Some(Form::RevParseHead)),
            (
                &["--no-pager", "rev-parse", "HEAD"],
                Some(Form::RevParseHead),
            ),
            (&["log", "-1", "--format=%H"], Some(log(false))),
            (
                &["--no-pager", "--no-pager", "log", "-1", "--format=%H"],
                Some(log(false)),
            ),
            (
                &["config", "--get", "commit.template"],
                Some(Form::ConfigGet(ConfigGet {
                    section: "commit".to_owned(),
                    subsection: None,
                    name: "template".to_owned(),
                })),
            ),
            (&["config", "commit.template"], None),
            (
                &[
                    "-c",
                    "i18n.logOutputEncoding=UTF-8",
                    "log",
                    "-1",
                    "--format=%H",
                ],
                Some(log(true)),
            ),
            (
                &[
                    "-c",
                    "i18n.logOutputEncoding=utf-8",
                    "log",
                    "-1",
                    "--format=%H",
                ],
                None,
            ),
            (
                &[
                    "-c",
                    "i18n.commitEncoding=UTF-8",
                    "log",
                    "-1",
                    "--format=%H",
                ],
                None,
            ),
            (
                &["-c", "i18n.logOutputEncoding=UTF-8", "rev-parse", "HEAD"],
                None,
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
