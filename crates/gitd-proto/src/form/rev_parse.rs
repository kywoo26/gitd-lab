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
