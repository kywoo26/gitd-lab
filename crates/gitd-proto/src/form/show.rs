//! Blob display with optional text conversion.

use super::{Form, TreePath};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Show {
    pub target: TreePath,
    pub textconv: bool,
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let (name, textconv) = match args {
        [name] => (name, false),
        [flag, name] if flag == "--textconv" => (name, true),
        _ => return None,
    };
    let target = TreePath::parse(name)?;
    // Revision ranges and parent selectors have special meaning even in paths.
    (!target.path.contains("..") && !target.path.contains('^'))
        .then_some(Form::Show(Show { target, textconv }))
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
        for args in [
            &[][..],
            &["--textconv"],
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
