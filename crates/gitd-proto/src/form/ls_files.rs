//! `git ls-files --stage -- <path>...`.

use super::Form;

/// The paths of `ls-files --stage -- <path>...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LsFiles {
    /// At least one. Each is a name in the index, or a directory, as
    /// written from the top of the work tree.
    pub paths: Vec<String>,
}

/// `--stage`, `--`, and at least one path that git takes literally: names
/// joined by `/`, with no empty name, `.` or `..` (git reads those relative
/// to the directory and normalizes them), no `.git` and no second `--`,
/// nothing a pathspec gives a meaning (`:` for magic and Windows drive
/// letters, `*?[` for globs, `\` for escapes, a leading `/`), and no control
/// character.
/// Anything else stays with git, as do the other options and the call
/// without `--`.
pub(super) fn parse(args: &[String]) -> Option<Form> {
    let [stage, separator, paths @ ..] = args else {
        return None;
    };
    if stage != "--stage"
        || separator != "--"
        || paths.is_empty()
        || !paths.iter().all(|p| literal(p))
    {
        return None;
    }
    Some(Form::LsFilesStage(LsFiles {
        paths: paths.to_vec(),
    }))
}

fn literal(path: &str) -> bool {
    path != "--"
        && !path.contains(|c: char| c.is_control() || ":*?[\\".contains(c))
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
            &["--stage", "-z", "--", "a"],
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
            &["--stage", "--", ":/a"],
            &["--stage", "--", "C:/a"],
            &["--stage", "--", "a\nb"],
            &["--stage", "--", "a", "*"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
