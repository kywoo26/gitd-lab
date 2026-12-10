//! `git cat-file -s <rev>:<path>`.

use super::Form;
use super::tree_path::TreePath;

/// Only `-s` and one object name of the form `TreePath` takes. The other
/// modes (`-p`, `-t`, `-e`, `--batch`) have output of their own.
pub(super) fn parse(args: &[String]) -> Option<Form> {
    match args {
        [size, name] if size == "-s" => TreePath::parse(name).map(Form::CatFileSize),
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
    fn size_of_a_path_in_a_tree() {
        assert!(matches!(
            parsed(&["-s", "HEAD:a/b"]),
            Some(Form::CatFileSize(_))
        ));
        for args in [
            &[][..],
            &["-s"],
            &["-s", "HEAD"],
            &["-s", "HEAD:a", "HEAD:b"],
            &["-s", "HEAD:./a"],
            &["-t", "HEAD:a"],
            &["-p", "HEAD:a"],
            &["--batch-check"],
            &["HEAD:a", "-s"],
            &["-s", "--", "HEAD:a"],
            &["-s", "--follow-symlinks", "HEAD:a"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
