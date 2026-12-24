//! Listings of the tree of a commit: the names below it, its own entries, or
//! the entry of one path.

use super::{Form, Rev, ls_files};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LsTree {
    pub rev: Rev,
    pub listing: Listing,
    pub nul: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// `-r --name-only -z`
    Names,
    /// No option but `-z`: one level.
    Level,
    /// `-l`, with one path after the `--`. Two may lead git into a directory
    /// that is one of them, as a `/` at the end does.
    Path(String),
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let end = args.iter().position(|arg| arg == "--");
    let (options, tail) = args.split_at(end.unwrap_or(args.len()));
    let mut flags = 0;
    let mut rev = None;
    for arg in options {
        flags |= match arg.as_str() {
            "-r" => 1,
            "--name-only" => 2,
            "-z" => 4,
            "-l" => 8,
            "-lz" => 12,
            name if rev.is_none() => {
                rev = Some(Rev::parse(name)?);
                0
            }
            _ => return None,
        };
    }
    let listing = match (flags, tail) {
        (7, [] | [_]) => Listing::Names,
        (0 | 4, [] | [_]) => Listing::Level,
        // git takes `*?[` in it as they are.
        (8 | 12, [_, path]) if ls_files::names(path) => Listing::Path(path.clone()),
        _ => return None,
    };
    let nul = flags & 4 != 0;
    rev.map(|rev| Form::LsTree(LsTree { rev, listing, nul }))
}

/// Every name, and one path, which reads a blob too.
pub(super) fn examples() -> [Form; 2] {
    let listings = [Listing::Names, Listing::Path("tracked.txt".to_owned())];
    listings.map(|listing| {
        let nul = listing == Listing::Names;
        let rev = Rev::Head;
        Form::LsTree(LsTree { rev, listing, nul })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(args: &[&str]) -> Option<Form> {
        parse(&args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>())
    }

    #[test]
    fn names_a_level_or_a_path() {
        let path = |path: &str| Listing::Path(path.to_owned());
        for (args, listing, nul) in [
            (
                &["-z", "HEAD", "-r", "--name-only"][..],
                Listing::Names,
                true,
            ),
            (&["HEAD"], Listing::Level, false),
            (&["HEAD", "-z", "--"], Listing::Level, true),
            (
                &["-l", "HEAD", "--", "d/[id].tsx"],
                path("d/[id].tsx"),
                false,
            ),
            (&["-lz", "HEAD", "--", "한 글"], path("한 글"), true),
            (&["-z", "HEAD", "-l", "--", "-r"], path("-r"), true),
        ] {
            let rev = Rev::Head;
            let expected = Form::LsTree(LsTree { rev, listing, nul });
            assert_eq!(form(args), Some(expected), "{args:?}");
        }
    }

    #[test]
    fn anything_else_stays_with_git() {
        for args in [
            &[][..],
            &["-z"],
            &["--", "HEAD"],
            &["-r", "HEAD", "--name-only"],
            &["-r", "HEAD", "-z", "main", "--name-only"],
            &["-r", "HEAD", "-z", "--name-only", "--", "a"],
            &["-r", "HEAD"],
            &["--name-only", "HEAD"],
            &["HEAD", "a"],
            &["HEAD", "--", "a"],
            &["-l", "HEAD"],
            &["-l", "HEAD", "--"],
            &["-l", "HEAD", "a"],
            &["-l", "HEAD", "--", "a", "b"],
            &["-l", "-r", "HEAD", "--", "a"],
            &["-zl", "HEAD", "--", "a"],
            &["-l", "HEAD", "--", "a/"],
            &["-l", "HEAD", "--", "./a"],
            &["-l", "HEAD", "--", "../a"],
            &["-l", "HEAD", "--", "."],
            &["-l", "HEAD", "--", ""],
            &["-l", "HEAD", "--", ":(literal)a"],
            &["-l", "HEAD", "--", "a\\b"],
            &["-l", "HEAD^{tree}", "--", "a"],
        ] {
            assert_eq!(form(args), None, "{args:?}");
        }
    }
}
