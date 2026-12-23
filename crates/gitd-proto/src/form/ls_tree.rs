//! Recursive NUL-delimited names from a commit's tree, without pathspecs.

use super::{Form, Rev};

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let mut flags = 0;
    let mut rev = None;
    for (at, arg) in args.iter().enumerate() {
        flags |= match arg.as_str() {
            "-r" => 1,
            "--name-only" => 2,
            "-z" => 4,
            "--" if at + 1 == args.len() => break,
            name if rev.is_none() => {
                rev = Some(Rev::parse(name)?);
                0
            }
            _ => return None,
        };
    }
    rev.filter(|_| flags == 7).map(Form::LsTree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recursive_nul_names_with_no_pathspec() {
        let form = |args: &[&str]| parse(&args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>());
        assert_eq!(
            form(&["-z", "HEAD", "-r", "--name-only"]),
            Some(Form::LsTree(Rev::Head))
        );
        assert_eq!(form(&["-r", "HEAD", "--name-only"]), None);
        assert_eq!(form(&["-r", "HEAD", "-z", "main", "--name-only"]), None);
        assert_eq!(form(&["-r", "HEAD", "-z", "--name-only", "--", "a"]), None);
    }
}
