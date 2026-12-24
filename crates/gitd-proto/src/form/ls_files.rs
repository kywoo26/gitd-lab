//! `git ls-files --stage -- <path>...` and `--others --exclude-standard`.

use super::Form;

/// The paths of `ls-files --stage -- <path>...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LsFiles {
    /// At least one. Each is a name in the index, or a directory, as
    /// written from the top of the work tree.
    pub paths: Vec<String>,
    pub nul: bool,
}

pub(super) fn example() -> LsFiles {
    LsFiles {
        paths: vec!["tracked.txt".to_owned()],
        nul: false,
    }
}

/// `--stage`, `--`, and at least one path that git takes literally (`literal`),
/// or the untracked files of the whole work tree, for which the `--` says
/// nothing. Anything else stays with git, as do the other options.
pub(super) fn parse(args: &[String]) -> Option<Form> {
    let end = args.iter().position(|arg| arg == "--");
    let (options, tail) = args.split_at(end.unwrap_or(args.len()));
    let paths = tail.get(1..).unwrap_or_default();
    let mut flags = 0;
    for option in options {
        flags |= match option.as_str() {
            "--stage" => 1,
            "-z" => 2,
            "--others" => 4,
            "--exclude-standard" => 8,
            _ => return None,
        };
    }
    match flags {
        1 | 3 if !paths.is_empty() => {
            let paths = paths.iter().map(|path| literal(path));
            Some(Form::LsFilesStage(LsFiles {
                paths: paths.collect::<Option<_>>()?,
                nul: flags == 3,
            }))
        }
        12 | 14 if paths.is_empty() => Some(Form::LsFilesOthers(flags == 14)),
        _ => None,
    }
}

/// The path git looks for: one with no glob in it, or any after `:(literal)`.
fn literal(path: &str) -> Option<String> {
    let whole = path.strip_prefix(":(literal)");
    let plain = whole.or_else(|| (!path.contains(['*', '?', '['])).then_some(path))?;
    names(plain).then(|| plain.to_owned())
}

/// Names joined by `/`, with no empty name, `.` or `..` (git reads those
/// relative to the directory and normalizes them), no `.git` and no second
/// `--`, nothing but `*?[` that a pathspec gives a meaning (`:` for magic and
/// Windows drive letters, `\` for escapes, a leading `/`), and no control
/// character.
pub(super) fn names(path: &str) -> bool {
    path != "--"
        && !path.contains(|c: char| c.is_control() || ":\\".contains(c))
        && path.split('/').all(|name| {
            !name.is_empty() && name != "." && name != ".." && !name.eq_ignore_ascii_case(".git")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Vec<String>> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        match parse(&args) {
            Some(Form::LsFilesStage(found)) => Some(found.paths),
            _ => None,
        }
    }

    #[test]
    fn literal_paths_after_the_separator() {
        let paths = |found: &[&str]| Some(found.iter().map(|&p| p.to_owned()).collect::<Vec<_>>());
        assert_eq!(parsed(&["--stage", "--", "a"]), paths(&["a"]));
        assert_eq!(
            parsed(&["--stage", "--", "a/b c", "한글", "-x", "d/.gitignore"]),
            paths(&["a/b c", "한글", "-x", "d/.gitignore"])
        );
        assert_eq!(
            parsed(&["--stage", "--", ":(literal)d/[id]*?.tsx", "a"]),
            paths(&["d/[id]*?.tsx", "a"])
        );
    }

    #[test]
    fn untracked_files_with_or_without_the_separator() {
        for (args, expected) in [
            (&["--others", "--exclude-standard"][..], Some(false)),
            (&["--exclude-standard", "--others", "--"], Some(false)),
            (&["--others", "-z", "--exclude-standard"], Some(true)),
            (&["-z", "--others", "--exclude-standard", "--"], Some(true)),
            (&["--others"], None),
            (&["--others", "--exclude-standard", "a"], None),
            (&["--others", "--exclude-standard", "--", "a"], None),
            (&["--others", "--exclude-standard", "--stage"], None),
        ] {
            let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
            let form = expected.map(Form::LsFilesOthers);
            assert_eq!(parse(&args), form, "{args:?}");
        }
    }

    #[test]
    fn anything_else_stays_with_git() {
        for args in [
            &[][..],
            &["--stage"],
            &["--stage", "--"],
            &["--stage", "a"],
            &["-s", "--", "a"],
            &["--", "--stage", "a"],
            &["--stage", "--", "a", "--", "b"],
            &["--stage", "--", ""],
            &["--stage", "--", "."],
            &["--stage", "--", "./a"],
            &["--stage", "--", "../a"],
            &["--stage", "--", "a/../b"],
            &["--stage", "--", "a//b"],
            &["--stage", "--", "/a"],
            &["--stage", "--", "a/"],
            &["--stage", "--", ".git/config"],
            &["--stage", "--", "x/.GIT"],
            &["--stage", "--", "*.rs"],
            &["--stage", "--", "a?"],
            &["--stage", "--", "[a]"],
            &["--stage", "--", "a\\b"],
            &["--stage", "--", ":(glob)a"],
            &["--stage", "--", ":(literal)"],
            &["--stage", "--", ":(literal)./a"],
            &["--stage", "--", ":(literal)a/"],
            &["--stage", "--", ":(literal)a\\b"],
            &["--stage", "--", ":(literal)c:d"],
            &["--stage", "--", ":(literal,icase)a"],
            &["--stage", "--", ":(top,literal)a"],
            &["--stage", "--", ":(literal):(literal)a"],
            &["--stage", "--", ":/a"],
            &["--stage", "--", "C:/a"],
            &["--stage", "--", "a\nb"],
            &["--stage", "--", "a", "*"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
