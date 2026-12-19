//! Machine-readable status layouts and their work tree options.

/// The lines git prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// `XY path`, also selected by a lone `-z`.
    V1,
    /// `--porcelain=v2`.
    V2,
}

/// Which untracked files are listed (`-u<mode>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untracked {
    No,
    /// A directory without tracked files is one line.
    Normal,
    /// Every file.
    All,
}

/// Explicit policy for inspecting a checked-out gitlink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoreSubmodules {
    None,
    Dirty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub format: Format,
    /// `-b`: the `# branch.*` lines.
    pub branch: bool,
    /// `-z`: NUL ends every line and paths are not quoted.
    pub nul: bool,
    /// `None` leaves the mode to `status.showUntrackedFiles`.
    pub untracked: Option<Untracked>,
    pub ignore_submodules: Option<IgnoreSubmodules>,
}

/// Each option occurs at most once. A branch header requires v2.
pub(super) fn parse(args: &[String]) -> Option<Status> {
    let (mut format, mut branch, mut nul, mut untracked) = (None, None, None, None);
    let mut ignore_submodules = None;
    for arg in args {
        let fresh = match arg.as_str() {
            "--porcelain=v2" | "--porcelain=2" => format.replace(Format::V2).is_none(),
            "--porcelain" | "--porcelain=v1" | "--porcelain=1" => {
                format.replace(Format::V1).is_none()
            }
            "--ignore-submodules=none" => {
                ignore_submodules.replace(IgnoreSubmodules::None).is_none()
            }
            "--ignore-submodules=dirty" => {
                ignore_submodules.replace(IgnoreSubmodules::Dirty).is_none()
            }
            "-b" | "--branch" => branch.replace(()).is_none(),
            "-z" => nul.replace(()).is_none(),
            _ => {
                let mode = arg
                    .strip_prefix("--untracked-files=")
                    .or_else(|| arg.strip_prefix("-u"))?;
                let mode = match mode {
                    "no" => Untracked::No,
                    "normal" => Untracked::Normal,
                    "all" => Untracked::All,
                    _ => return None,
                };
                untracked.replace(mode).is_none()
            }
        };
        fresh.then_some(())?;
    }
    let format = match format {
        Some(Format::V2) => Format::V2,
        Some(Format::V1) if branch.is_none() => Format::V1,
        None if nul.is_some() && branch.is_none() => Format::V1,
        _ => return None,
    };
    Some(Status {
        format,
        branch: branch.is_some(),
        nul: nul.is_some(),
        untracked,
        ignore_submodules,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Status> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        parse(&args)
    }

    const fn status(branch: bool, nul: bool, untracked: Option<Untracked>) -> Status {
        Status {
            format: Format::V2,
            branch,
            nul,
            untracked,
            ignore_submodules: None,
        }
    }

    #[test]
    fn every_spelling_in_any_order() {
        use Untracked::{All, No, Normal};
        let cases: &[(&[&str], Status)] = &[
            (&["--porcelain=v2"], status(false, false, None)),
            (&["--porcelain=2"], status(false, false, None)),
            (&["--porcelain=v2", "-b"], status(true, false, None)),
            (&["--branch", "--porcelain=2"], status(true, false, None)),
            (&["-z", "--porcelain=v2"], status(false, true, None)),
            (
                &["--porcelain=v2", "-uall"],
                status(false, false, Some(All)),
            ),
            (&["--porcelain=v2", "-uno"], status(false, false, Some(No))),
            (
                &["--porcelain=v2", "-unormal"],
                status(false, false, Some(Normal)),
            ),
            (
                &["--porcelain=v2", "--untracked-files=no"],
                status(false, false, Some(No)),
            ),
            (
                &["--porcelain=v2", "--untracked-files=normal"],
                status(false, false, Some(Normal)),
            ),
            (
                &["--untracked-files=all", "--branch", "--porcelain=2", "-z"],
                status(true, true, Some(All)),
            ),
        ];
        for (args, expected) in cases {
            assert_eq!(parsed(args).as_ref(), Some(expected), "{args:?}");
        }
    }

    #[test]
    fn nul_without_a_format_is_the_first_format() {
        let v1 = |untracked| Status {
            format: Format::V1,
            ..status(false, true, untracked)
        };
        let cases: &[(&[&str], Status)] = &[
            (&["-z"], v1(None)),
            (&["-z", "-uall"], v1(Some(Untracked::All))),
            (&["-uno", "-z"], v1(Some(Untracked::No))),
            (
                &["--untracked-files=normal", "-z"],
                v1(Some(Untracked::Normal)),
            ),
        ];
        for (args, expected) in cases {
            assert_eq!(parsed(args).as_ref(), Some(expected), "{args:?}");
        }
    }

    #[test]
    fn explicit_porcelain_and_submodule_modes() {
        for format in ["--porcelain", "--porcelain=1", "--porcelain=v1"] {
            for (arg, mode) in [
                ("--ignore-submodules=dirty", IgnoreSubmodules::Dirty),
                ("--ignore-submodules=none", IgnoreSubmodules::None),
            ] {
                let expected = Status {
                    format: Format::V1,
                    ignore_submodules: Some(mode),
                    ..status(false, false, Some(Untracked::All))
                };
                assert_eq!(parsed(&[arg, format, "-uall"]), Some(expected));
            }
        }
    }

    #[test]
    fn anything_else_stays_with_git() {
        let cases: &[&[&str]] = &[
            &[],
            &["-b"],
            &["-uall"],
            &["-z", "-b"],
            &["-z", "--branch"],
            &["-z", "-z"],
            &["-z", "-s"],
            &["-z", "--short"],
            &["-z", "--long"],
            &["-z", "--"],
            &["--porcelain", "-b"],
            &[
                "--porcelain",
                "--ignore-submodules=dirty",
                "--ignore-submodules=none",
            ],
            &["--porcelain", "--ignore-submodules=all"],
            &["--null"],
            &["--porcelain=V2"],
            &["--porcelain", "v2"],
            &["--porcelain=v2", "--porcelain=v2"],
            &["--porcelain=v2", "-b", "--branch"],
            &["--porcelain=v2", "-z", "-z"],
            &["--porcelain=v2", "-uall", "-uno"],
            &["--porcelain=v2", "-bz"],
            &["--porcelain=v2", "-u"],
            &["--porcelain=v2", "-uALL"],
            &["--porcelain=v2", "-u", "all"],
            &["--porcelain=v2", "--untracked-files"],
            &["--porcelain=v2", "--untracked-files=bogus"],
            &["--porcelain=v2", "--null"],
            &["--porcelain=v2", "--no-branch"],
            &["--porcelain=v2", "--show-stash"],
            &["--porcelain=v2", "--ignored"],
            &["--porcelain=v2", "--ignore-submodules"],
            &["--porcelain=v2", "--no-renames"],
            &["--porcelain=v2", "--ahead-behind"],
            &["--porcelain=v2", "--no-ahead-behind"],
            &["--porcelain=v2", "-s"],
            &["--porcelain=v2", "--long"],
            &["--porcelain=v2", "-v"],
            &["--porcelain=v2", "--"],
            &["--porcelain=v2", "."],
            &["--porcelain=v2", "--", "file"],
        ];
        for args in cases {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
