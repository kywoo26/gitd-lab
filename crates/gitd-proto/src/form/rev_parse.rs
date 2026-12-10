//! The revision and path queries accepted by `rev-parse`.

use super::Form;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevParsePart {
    Head,
    ShowToplevel,
    AbsoluteGitDir,
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    use RevParsePart::{AbsoluteGitDir, Head, ShowToplevel};

    match args {
        [] => None,
        [head] if head == "HEAD" => Some(Form::RevParseHead),
        args => args
            .iter()
            .map(|arg| match arg.as_str() {
                "HEAD" => Some(Head),
                "--show-toplevel" => Some(ShowToplevel),
                "--absolute-git-dir" => Some(AbsoluteGitDir),
                _ => None,
            })
            .collect::<Option<_>>()
            .map(Form::RevParse),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_parts() {
        let parsed = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
            parse(&args)
        };
        assert_eq!(parsed(&["HEAD"]), Some(Form::RevParseHead));
        for args in [
            &[][..],
            &["head"],
            &["HEAD", "--git-dir"],
            &["--verify", "HEAD"],
            &["HEAD", "--"],
            &["HEAD^{commit}"],
            &["@"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
