//! The revision and path queries accepted by `rev-parse`.

use super::{Form, Rev};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevParsePart {
    Rev(Rev),
    ShowToplevel,
    AbsoluteGitDir,
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let part = |arg: &String| match arg.as_str() {
        "--show-toplevel" => Some(RevParsePart::ShowToplevel),
        "--absolute-git-dir" => Some(RevParsePart::AbsoluteGitDir),
        name => Rev::parse(name).map(RevParsePart::Rev),
    };
    let mut parts: Vec<_> = args.iter().map(part).collect::<Option<_>>()?;
    match parts.pop()? {
        RevParsePart::Rev(rev) if parts.is_empty() => Some(Form::RevParseRev(rev)),
        last => {
            parts.push(last);
            Some(Form::RevParse(parts))
        }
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
        assert_eq!(parsed(&["HEAD"]), Some(Form::RevParseRev(Rev::Head)));
        let topic = Rev::Name("topic".to_owned());
        let parts = vec![RevParsePart::Rev(topic), RevParsePart::ShowToplevel];
        assert_eq!(
            parsed(&["topic", "--show-toplevel"]),
            Some(Form::RevParse(parts))
        );
        for args in [
            &[][..],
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
