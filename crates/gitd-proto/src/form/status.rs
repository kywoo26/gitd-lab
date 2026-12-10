//! `git status --porcelain=v2`, with or without `-b`, `-z` and an untracked
//! mode.

/// Which untracked files are listed (`-u<mode>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untracked {
    No,
    /// A directory without tracked files is one line.
    Normal,
    /// Every file.
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// `-b`: the `# branch.*` lines.
    pub branch: bool,
    /// `-z`: NUL ends every line and paths are not quoted.
    pub nul: bool,
    /// `None` leaves the mode to `status.showUntrackedFiles`.
    pub untracked: Option<Untracked>,
}

/// One `--porcelain=v2` and, at most once each and in any order, a branch
/// switch, `-z` and an untracked mode. The spellings are the ones the
/// parity tests run against git:
///
/// - format: `--porcelain=v2`, `--porcelain=2`
/// - branch: `-b`, `--branch`
/// - untracked: `-u<mode>`, `--untracked-files=<mode>` with `no`, `normal`
///   or `all`
///
/// Path arguments, `--`, clustered switches (`-bz`), a bare `-u` and every
/// other option stay with git.
pub(super) fn parse(args: &[String]) -> Option<Status> {
    let (mut format, mut branch, mut nul, mut untracked) = (None, None, None, None);
    for arg in args {
        let fresh = match arg.as_str() {
            "--porcelain=v2" | "--porcelain=2" => format.replace(()).is_none(),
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
    format?;
    Some(Status {
        branch: branch.is_some(),
        nul: nul.is_some(),
        untracked,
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
            branch,
            nul,
            untracked,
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
    fn anything_else_stays_with_git() {
        let cases: &[&[&str]] = &[
            &[],
            &["-b"],
            &["--porcelain"],
            &["--porcelain=v1"],
            &["--porcelain=1"],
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
