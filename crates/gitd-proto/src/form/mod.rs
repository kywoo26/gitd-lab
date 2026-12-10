//! The calls the daemon answers in-process, recognized from their arguments.
//!
//! This is the one table of them. A client that is a process of its own
//! consults it before it connects (`policy::is_native`), and the daemon
//! parses every request with it before it looks at the repository. Each
//! command has a module here for its arguments and one in `gitd`'s `native`
//! for its answer; adding a command adds an arm to `parse` and to `gitd`'s
//! `native::answer`.

mod cat_file;
mod config_get;
mod log;
mod ls_files;
mod rev_parse;
mod show;
mod submodule_status;
mod tree_path;

pub use config_get::ConfigGet;
pub use log::{Ending, Log};
pub use ls_files::LsFiles;
pub use tree_path::{Rev, TreePath};

/// A call the daemon may answer in-process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// `git rev-parse HEAD`
    RevParseHead,
    /// `git log -n <N> --format=%H` and its spellings.
    Log(Log),
    /// `git cat-file -s <rev>:<path>`
    CatFileSize(TreePath),
    /// `git ls-files --stage -- <path>...`
    LsFilesStage(LsFiles),
    /// `git show --textconv <rev>:<path>`, with `-c i18n.logOutputEncoding=UTF-8`
    /// before `show` if the caller sets it.
    Show(TreePath),
    /// `git config --get <key>`
    ConfigGet(ConfigGet),
    /// `git submodule status`
    SubmoduleStatus,
}

/// Recognizes `argv`, the arguments after `git`. `None` means the call is
/// not one the daemon answers; the real git has to run.
///
/// A leading `--no-pager` is accepted: requests never go to a terminal, so
/// it changes nothing. So is `-c i18n.logOutputEncoding=UTF-8` before `show`,
/// which has no effect on what `show` prints of a blob; before any other
/// command it is not accepted.
pub fn parse(argv: &[String]) -> Option<Form> {
    let mut rest = argv;
    let mut encoding = false;
    loop {
        match rest {
            [flag, tail @ ..] if flag == "--no-pager" => rest = tail,
            [flag, setting, tail @ ..]
                if flag == "-c" && setting == "i18n.logOutputEncoding=UTF-8" && !encoding =>
            {
                encoding = true;
                rest = tail;
            }
            _ => break,
        }
    }
    let (command, rest) = rest.split_first()?;
    match command.as_str() {
        "show" => show::parse(rest),
        _ if encoding => None,
        "rev-parse" => rev_parse::parse(rest),
        "log" => log::parse(rest).map(Form::Log),
        "cat-file" => cat_file::parse(rest),
        "ls-files" => ls_files::parse(rest),
        "config" => config_get::parse(rest).map(Form::ConfigGet),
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
    let size = TreePath {
        rev: Rev::Head,
        path: "tracked.txt".to_owned(),
    };
    let files = LsFiles {
        paths: vec!["tracked.txt".to_owned()],
    };
    let config_get = ConfigGet {
        section: "core".to_owned(),
        subsection: None,
        name: "bare".to_owned(),
    };
    [
        Form::RevParseHead,
        Form::Log(log),
        Form::CatFileSize(size.clone()),
        Form::LsFilesStage(files),
        Form::Show(size),
        Form::ConfigGet(config_get),
        Form::SubmoduleStatus,
    ]
    .into_iter()
    .map(|form| {
        let argv: &'static [&'static str] = match form {
            Form::RevParseHead => &["rev-parse", "HEAD"],
            Form::Log(_) => &["log", "-n", "1", "--format=%H"],
            Form::CatFileSize(_) => &["cat-file", "-s", "HEAD:tracked.txt"],
            Form::LsFilesStage(_) => &["ls-files", "--stage", "--", "tracked.txt"],
            Form::Show(_) => &["show", "--textconv", "HEAD:tracked.txt"],
            Form::ConfigGet(_) => &["config", "--get", "core.bare"],
            Form::SubmoduleStatus => &["submodule", "status"],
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
        let show = Form::Show(TreePath {
            rev: Rev::Head,
            path: "a".to_owned(),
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
            (&["show", "--textconv", "HEAD:a"], Some(show.clone())),
            (
                &[
                    "-c",
                    "i18n.logOutputEncoding=UTF-8",
                    "show",
                    "--textconv",
                    "HEAD:a",
                ],
                Some(show.clone()),
            ),
            (
                &[
                    "--no-pager",
                    "-c",
                    "i18n.logOutputEncoding=UTF-8",
                    "--no-pager",
                    "show",
                    "--textconv",
                    "HEAD:a",
                ],
                Some(show),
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
            (&[], None),
            (&["--no-pager"], None),
            (&["-c", "x.y=z", "rev-parse", "HEAD"], None),
            (&["-c", "x.y=z", "show", "--textconv", "HEAD:a"], None),
            (
                &[
                    "-c",
                    "i18n.logOutputEncoding=utf-8",
                    "show",
                    "--textconv",
                    "HEAD:a",
                ],
                None,
            ),
            (
                &["-c", "i18n.logOutputEncoding=UTF-8", "rev-parse", "HEAD"],
                None,
            ),
            (
                &[
                    "-c",
                    "i18n.logOutputEncoding=UTF-8",
                    "log",
                    "-1",
                    "--format=%H",
                ],
                None,
            ),
            (
                &[
                    "-c",
                    "i18n.logOutputEncoding=UTF-8",
                    "-c",
                    "i18n.logOutputEncoding=UTF-8",
                    "show",
                    "--textconv",
                    "HEAD:a",
                ],
                None,
            ),
            (&["-c", "i18n.logOutputEncoding=UTF-8"], None),
            (&["--git-dir=.git", "rev-parse", "HEAD"], None),
            (&["status"], None),
            (&["HEAD", "rev-parse"], None),
        ];
        for (argv, expected) in cases {
            assert_eq!(&form(argv), expected, "{argv:?}");
        }
    }
}
