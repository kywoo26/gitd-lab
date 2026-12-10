//! `git show --textconv <rev>:<path>`.

use super::Form;
use super::tree_path::TreePath;

/// `--textconv` and one object name of the form `TreePath` takes, and
/// nothing in the path that `show` reads as more than a name: `..` is a
/// range, `^` selects parents (`x^@`, `x^!`, `x^-2`).
pub(super) fn parse(args: &[String]) -> Option<Form> {
    match args {
        [textconv, name] if textconv == "--textconv" => TreePath::parse(name)
            .filter(|target| !target.path.contains("..") && !target.path.contains('^'))
            .map(Form::Show),
        _ => None,
    }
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
        for args in [
            &[][..],
            &["--textconv"],
            &["HEAD:a"],
            &["HEAD:a", "--textconv"],
            &["--no-textconv", "HEAD:a"],
            &["--textconv", "HEAD"],
            &["--textconv", "HEAD:./a"],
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
