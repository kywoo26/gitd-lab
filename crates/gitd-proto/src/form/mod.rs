//! The calls the daemon answers in-process, recognized from their arguments.
//!
//! This is the one table of them. A client that is a process of its own
//! consults it before it connects (`policy::is_native`), and the daemon
//! parses every request with it before it looks at the repository. Each
//! command has a module here for its arguments and one in `gitd`'s `native`
//! for its answer. Both dispatchers expand the rows in `commands.rs`.

mod commands;
mod revision;
mod tree_path;

macro_rules! declare_forms {
    (($args:ident, $repo:ident, $cwd:ident, $request:ident)
     $($module:ident $name:literal => $parse:expr;
       $variant:ident $(($value:ident: $ty:ty))? => $answer:expr;
       $(| $more:ident ($more_value:ident: $more_ty:ty) => $more_answer:expr;)*)*) => {
        $(mod $module;)*

        /// A call the daemon may answer in-process.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum Form {
            $($variant $(($ty))?, $($more($more_ty),)*)*
        }

        fn parse_command(command: &str, $args: &[String]) -> Result<Form, Rejected> {
            match command {
                $($name => $parse.ok_or(Rejected::Arguments($name)),)*
                _ => Err(Rejected::Command),
            }
        }
    };
}
crate::gitd_commands!(declare_forms);

pub use cat_file::CatFile;
pub use config_get::ConfigGet;
pub use diff::{DiffNames, DiffOutput, DiffTarget};
pub use for_each_ref::{Atom, ForEachRef};
pub use log::{Ending, Log, Part};
pub use ls_files::LsFiles;
pub use ls_tree::{Listing, LsTree};
pub use rev_list::RevList;
pub use rev_parse::RevParsePart;
pub use revision::Rev;
pub use show::Show;
pub use status::{Format, IgnoreSubmodules, Status, Untracked};
pub use tree_path::TreePath;

/// The command and the settings to open its repository with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub form: Form,
    /// The `<key>=<value>` of every leading `-c`, in order. Whether they are
    /// ones to answer under is for the daemon to say, as for those in files.
    pub settings: Vec<String>,
}

/// Why `argv` is not a call the daemon answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// An option before the command is not accepted, or not with it.
    GlobalOption,
    /// No command, or one that is not registered.
    Command,
    /// The registered command of this name, but not with these arguments.
    Arguments(&'static str),
}

/// Recognizes `argv`, the arguments after `git`. On an error the call is
/// not one the daemon answers; the real git has to run.
///
/// All commands accept leading `--no-pager`, `--no-optional-locks` and
/// `-c <key>=<value>`. The daemon never writes to a terminal or updates the
/// index. A `-c` gix would take otherwise than git is left to git: without
/// `=`, with space around the key or the value, which gix trims, or without a
/// section. The other keys git refuses gix refuses too.
pub fn parse(argv: &[String]) -> Result<Call, Rejected> {
    let mut rest = argv;
    let mut settings = Vec::new();
    let as_written = |setting: &str| {
        let parts = setting.split_once('=');
        parts.is_some_and(|(key, value)| {
            key.trim() == key && value.trim() == value && !key.starts_with('.')
        })
    };
    loop {
        match rest {
            [flag, tail @ ..] if flag == "--no-pager" || flag == "--no-optional-locks" => {
                rest = tail;
            }
            [flag, setting, tail @ ..] if flag == "-c" && as_written(setting) => {
                settings.push(setting.clone());
                rest = tail;
            }
            // As git does, take whatever starts with `-` for an option.
            [option, ..] if option.starts_with('-') => return Err(Rejected::GlobalOption),
            _ => break,
        }
    }
    let (command, rest) = rest.split_first().ok_or(Rejected::Command)?;
    let form = parse_command(command, rest)?;
    Ok(Call { form, settings })
}

/// One call for every form, with the form it must parse to. Tests use it to
/// check that each form is registered in `parse` and reaches its answer in
/// the daemon.
pub fn examples() -> Vec<(Form, &'static [&'static str])> {
    let log = Log {
        reference: None,
        range: None,
        reverse: false,
        max_count: Some(1),
        ending: Ending::Terminator,
        nul: false,
        template: vec![Part::Hash],
    };
    let size = TreePath {
        rev: Rev::Head,
        path: "tracked.txt".to_owned(),
    };
    let log_template = Log {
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
        ..log.clone()
    };
    let (refs, tracking) = for_each_ref::example();
    let (objects, object_query) = for_each_ref::objects_example();
    let rev_parse = vec![RevParsePart::ShowToplevel, RevParsePart::GitCommonDir];
    [
        Form::RevParseRev(Rev::Head),
        Form::RevParse(rev_parse),
        Form::SymbolicRef,
        Form::MergeBase([Rev::Head, Rev::Head]),
        Form::RevList(RevList::Count([Rev::Head, Rev::Head])),
        Form::Log(log),
        Form::CatFile(CatFile::Size(size.clone())),
        Form::CatFile(CatFile::Tree(Rev::Head)),
        Form::LsFilesOthers(true),
        Form::LsFilesStage(ls_files::example()),
        Form::Show(Show {
            target: size,
            relative: false,
            textconv: true,
            ambiguous: Some("HEAD:tracked.txt".to_owned()),
        }),
        Form::Log(log_template),
        Form::ConfigGet(config_get_example()),
        Form::ForEachRef(refs),
        Form::ForEachRef(objects),
        Form::SubmoduleStatus,
    ]
    .into_iter()
    .chain(ls_tree::examples())
    .chain(status_examples())
    .chain(diff::examples())
    .map(|form| {
        let argv: &'static [&'static str] = match &form {
            Form::RevParseRev(_) => &["rev-parse", "HEAD"],
            Form::RevParse(_) => &["rev-parse", "--show-toplevel", "--git-common-dir"],
            Form::SymbolicRef => &["symbolic-ref", "--quiet", "--short", "HEAD"],
            Form::MergeBase(_) => &["merge-base", "--is-ancestor", "HEAD", "HEAD"],
            Form::RevList(_) => &["rev-list", "--count", "HEAD..HEAD"],
            Form::Log(log) if log.nul => &[
                "-c",
                "i18n.logOutputEncoding=UTF-8",
                "log",
                "-n",
                "1",
                "--format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B",
                "-z",
            ],
            Form::Log(_) => &["log", "-n", "1", "--format=%H"],
            Form::CatFile(CatFile::Tree(_)) => &["cat-file", "-e", "HEAD^{tree}"],
            Form::CatFile(_) => &["cat-file", "-s", "HEAD:tracked.txt"],
            Form::LsTree(tree) if !tree.nul => &["ls-tree", "-l", "HEAD", "--", "tracked.txt"],
            Form::LsTree(_) => &["ls-tree", "-r", "--name-only", "-z", "HEAD", "--"],
            Form::LsFilesOthers(_) => &["ls-files", "--others", "--exclude-standard", "-z", "--"],
            Form::LsFilesStage(_) => &["ls-files", "--stage", "--", "tracked.txt"],
            Form::Show(_) => &["show", "--textconv", "HEAD:tracked.txt"],
            Form::Status(status) => status_example_args(status),
            Form::DiffNameStatus => &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"],
            Form::DiffNames(_) => &["diff", "--cached", "--name-only", "HEAD", "--"],
            Form::ConfigGet(_) => &["config", "--get", "core.bare"],
            Form::ForEachRef(refs) if refs.atoms.contains(&Atom::PeeledObjectName) => object_query,
            Form::SubmoduleStatus => &["submodule", "status"],
            Form::ForEachRef(_) => tracking,
        };
        (form, argv)
    })
    .collect()
}

fn config_get_example() -> ConfigGet {
    ConfigGet {
        section: "core".to_owned(),
        subsection: None,
        name: "bare".to_owned(),
    }
}

fn status_examples() -> [Form; 4] {
    let status = Status {
        format: Format::V2,
        ignore_submodules: None,
        branch: true,
        nul: false,
        untracked: None,
    };
    let status_v1 = Status {
        format: Format::V1,
        ignore_submodules: None,
        branch: false,
        nul: true,
        untracked: Some(Untracked::All),
    };
    [
        Form::Status(Status {
            nul: true,
            untracked: Some(Untracked::All),
            ..status.clone()
        }),
        Form::Status(status),
        Form::Status(Status {
            untracked: None,
            ..status_v1.clone()
        }),
        Form::Status(status_v1),
    ]
}

fn status_example_args(status: &Status) -> &'static [&'static str] {
    match status {
        _ if status.format == Format::V1 && status.untracked.is_none() => &["status", "-z"],
        _ if status.format == Format::V1 => &["status", "-z", "-uall"],
        _ if status.nul => &[
            "--no-optional-locks",
            "status",
            "--untracked-files=all",
            "--branch",
            "--porcelain=2",
            "-z",
        ],
        _ => &["status", "--porcelain=v2", "-b"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(argv: &[&str]) -> Option<Call> {
        outcome(argv).ok()
    }

    fn outcome(argv: &[&str]) -> Result<Call, Rejected> {
        let argv: Vec<String> = argv.iter().map(|&arg| arg.to_owned()).collect();
        parse(&argv)
    }

    fn form(argv: &[&str]) -> Option<Form> {
        Some(call(argv)?.form)
    }

    #[test]
    fn leading_settings_are_kept_as_written_for_every_form() {
        let settings = ["Core.QuotePath=off", "core.quotepath=x=y", "a.B c.d="];
        let [first, second, third] = settings;
        for (expected, argv) in examples() {
            let given = call(argv).unwrap().settings;
            let prefix = ["-c", first, "--no-pager", "-c", second, "-c", third];
            let parsed = call(&[&prefix, argv].concat()).unwrap();
            assert_eq!(parsed.form, expected, "{argv:?}");
            let given = given.iter().map(String::as_str);
            let all: Vec<&str> = settings.into_iter().chain(given).collect();
            assert_eq!(parsed.settings, all, "{argv:?}");
        }
    }

    #[test]
    fn every_example_parses_to_its_form() {
        for (expected, argv) in examples() {
            assert_eq!(form(argv), Some(expected), "{argv:?}");
        }
    }

    #[test]
    fn command_registration_respects_global_options_for_every_form() {
        for (expected, argv) in examples() {
            for prefix in [&["--no-pager"][..], &["--no-optional-locks", "--no-pager"]] {
                assert_eq!(
                    form(&[prefix, argv].concat()),
                    Some(expected.clone()),
                    "{argv:?}"
                );
            }
            assert_eq!(form(&[&["--git-dir=.git"][..], argv].concat()), None);
        }
    }

    #[test]
    fn a_rejected_call_says_what_was_not_accepted() {
        use Rejected::{Arguments, Command, GlobalOption};
        let quoted = "core.quotePath=true";
        let cases: &[(&[&str], Rejected)] = &[
            (&[], Command),
            (&["--no-pager"], Command),
            (&["blame", "a"], Command),
            (&["-c", quoted, "blame", "a"], Command),
            (&["-c", quoted, "rev-parse", "x^"], Arguments("rev-parse")),
            // The word after an unknown option need not be the command.
            (&["-C", "dir", "log"], GlobalOption),
            (&["--git-dir=.git", "log"], GlobalOption),
            (&["-c"], GlobalOption),
            (&["-c", "core.quotePath", "status"], GlobalOption),
            (&["-c", " core.quotePath=true", "status"], GlobalOption),
            (&["-c", "core.quotePath =true", "status"], GlobalOption),
            (&["-c", "core.quotePath= true", "status"], GlobalOption),
            (&["-c", "core.quotePath=true\t", "status"], GlobalOption),
            // Space to gix too.
            (&["-c", "core.pager=less\u{a0}", "status"], GlobalOption),
            (&["-c", ".quotePath=true", "status"], GlobalOption),
            (&["-ccore.quotePath=true", "status"], GlobalOption),
            (&["log", "--oneline"], Arguments("log")),
            (&["submodule", "update"], Arguments("submodule")),
        ];
        for (argv, expected) in cases {
            assert_eq!(outcome(argv), Err(*expected), "{argv:?}");
        }
    }

    fn textconv_example() -> Form {
        Form::Show(Show {
            textconv: true,
            target: TreePath {
                rev: Rev::Head,
                path: "a".to_owned(),
            },
            relative: false,
            ambiguous: Some("HEAD:a".to_owned()),
        })
    }

    #[test]
    fn commands_are_told_apart() {
        let log = || {
            Form::Log(Log {
                reference: None,
                range: None,
                reverse: false,
                max_count: Some(1),
                ending: Ending::Terminator,
                nul: false,
                template: vec![Part::Hash],
            })
        };
        let show = textconv_example();
        let cases: &[(&[&str], Option<Form>)] = &[
            (&["rev-parse", "HEAD"], Some(Form::RevParseRev(Rev::Head))),
            (
                &["--no-pager", "rev-parse", "HEAD"],
                Some(Form::RevParseRev(Rev::Head)),
            ),
            (&["log", "-1", "--format=%H"], Some(log())),
            (
                &["--no-pager", "--no-pager", "log", "-1", "--format=%H"],
                Some(log()),
            ),
            (&["show", "--textconv", "HEAD:a"], Some(show)),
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
                &["--no-optional-locks", "rev-parse", "HEAD"],
                Some(Form::RevParseRev(Rev::Head)),
            ),
            (
                &["--no-optional-locks", "status", "--porcelain=2", "-z"],
                Some(Form::Status(Status {
                    format: Format::V2,
                    ignore_submodules: None,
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
            (&["--git-dir=.git", "rev-parse", "HEAD"], None),
            (&["status"], None),
            (&["HEAD", "rev-parse"], None),
        ];
        for (argv, expected) in cases {
            assert_eq!(&form(argv), expected, "{argv:?}");
        }
    }
}
