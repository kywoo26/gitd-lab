//! Recursive NUL-delimited names from HEAD, without pathspecs.

use super::Form;

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let mut flags = 0;
    let mut head = false;
    for (at, arg) in args.iter().enumerate() {
        flags |= match arg.as_str() {
            "-r" => 1,
            "--name-only" => 2,
            "-z" => 4,
            "HEAD" if !head => {
                head = true;
                0
            }
            "--" if at + 1 == args.len() => break,
            _ => return None,
        };
    }
    (head && flags == 7).then_some(Form::LsTree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recursive_nul_names_with_no_pathspec() {
        let form = |args: &[&str]| parse(&args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>());
        assert_eq!(
            form(&["-z", "HEAD", "-r", "--name-only"]),
            Some(Form::LsTree)
        );
        assert_eq!(form(&["-r", "HEAD", "--name-only"]), None);
        assert_eq!(form(&["-r", "HEAD", "-z", "--name-only", "--", "a"]), None);
    }
}
