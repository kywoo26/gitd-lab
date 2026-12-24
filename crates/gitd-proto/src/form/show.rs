//! Blob display with optional text conversion.

use super::{Form, TreePath};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Show {
    pub target: TreePath,
    /// The path was written `./<path>`: it starts at the caller's directory.
    pub relative: bool,
    pub textconv: bool,
    /// The argument as written, if it may be the name of a file as well. A
    /// `--` after it says that it is not.
    pub ambiguous: Option<String>,
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let (args, ended) = match args {
        [args @ .., end] if end == "--" => (args, true),
        _ => (args, false),
    };
    let (name, textconv) = match args {
        [name] => (name, false),
        [flag, name] if flag == "--textconv" => (name, true),
        _ => return None,
    };
    let (rev, path) = name.split_once(':')?;
    let here = path.strip_prefix("./");
    let target = TreePath::new(rev, here.unwrap_or(path))?;
    // Revision ranges and parent selectors have special meaning even in paths.
    // On Windows git takes a `\` for a `/` in a path it has to put together.
    let read_otherwise = target.path.contains("..")
        || target.path.contains('^')
        || here.is_some_and(|path| path.contains('\\'));
    (!read_otherwise).then(|| {
        Form::Show(Show {
            target,
            relative: here.is_some(),
            textconv,
            ambiguous: (!ended).then(|| name.clone()),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Form> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        parse(&args)
    }

    #[test]
    fn textconv_of_a_path_in_a_tree() {
        assert!(matches!(
            parsed(&["--textconv", "HEAD:a/b"]),
            Some(Form::Show(_))
        ));
        assert!(matches!(
            parsed(&["--textconv", "HEAD:a b-c.txt"]),
            Some(Form::Show(_))
        ));
        assert!(matches!(
            parsed(&["HEAD:a"]),
            Some(Form::Show(Show {
                textconv: false,
                ..
            }))
        ));
        for (args, relative, ambiguous) in [
            (&["HEAD:a"][..], false, Some("HEAD:a")),
            (&["--textconv", "HEAD:./a"], true, Some("HEAD:./a")),
            (&["HEAD:a", "--"], false, None),
            (&["--textconv", "HEAD:./a", "--"], true, None),
        ] {
            let read = match parsed(args) {
                Some(Form::Show(show)) => (show.target.path, show.relative, show.ambiguous),
                _ => (String::new(), relative, None),
            };
            let ambiguous = ambiguous.map(str::to_owned);
            assert_eq!(read, ("a".to_owned(), relative, ambiguous), "{args:?}");
        }
        for args in [
            &[][..],
            &["--"],
            &["--textconv", "--"],
            &["HEAD:a", "--", "--"],
            &["HEAD:a", "--", "b"],
            &["--textconv"],
            &["HEAD:a", "--textconv"],
            &["--no-textconv", "HEAD:a"],
            &["--textconv", "HEAD"],
            &["--textconv", "HEAD:../a"],
            &["--textconv", "HEAD:./../a"],
            &["--textconv", "HEAD:././a"],
            &["--textconv", "HEAD:.//a"],
            &["--textconv", "HEAD:./"],
            &["--textconv", "HEAD:./a\\b"],
            &["--textconv", "HEAD:./a-gabcd"],
            &["--textconv", "HEAD:./a..b"],
            &["--textconv", "HEAD:a..b"],
            &["--textconv", "HEAD:a^@"],
            &["--textconv", "HEAD:a^!"],
            &["--textconv", "HEAD:a^-"],
            &["--textconv", "HEAD:a", "HEAD:b"],
            &["--textconv", "--", "HEAD:a"],
            &["--textconv", "-s", "HEAD:a"],
            &["-p", "--textconv", "HEAD:a"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
