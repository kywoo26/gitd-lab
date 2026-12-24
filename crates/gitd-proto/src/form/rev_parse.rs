//! The revision and repository location queries accepted by `rev-parse`.

use super::{Form, Rev};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevParsePart {
    Rev(Rev),
    ShowToplevel,
    GitDir,
    AbsoluteGitDir,
    GitCommonDir,
    /// `--git-common-dir` after `--path-format=absolute`.
    AbsoluteGitCommonDir,
    ShowCdup,
    ShowPrefix,
    ShowSuperprojectWorkingTree,
    IsInsideWorkTree,
    IsBareRepository,
}

/// `--path-format=absolute` is taken only in front, where it is for every
/// path after it.
pub(super) fn parse(args: &[String]) -> Option<Form> {
    use RevParsePart as Part;
    let absolute = args
        .first()
        .is_some_and(|arg| arg == "--path-format=absolute");
    let part = |arg: &String| match arg.as_str() {
        "--show-toplevel" => Some(Part::ShowToplevel),
        "--git-dir" if !absolute => Some(Part::GitDir),
        "--git-dir" | "--absolute-git-dir" => Some(Part::AbsoluteGitDir),
        "--git-common-dir" if !absolute => Some(Part::GitCommonDir),
        "--git-common-dir" => Some(Part::AbsoluteGitCommonDir),
        "--show-cdup" => Some(Part::ShowCdup),
        "--show-prefix" => Some(Part::ShowPrefix),
        "--show-superproject-working-tree" => Some(Part::ShowSuperprojectWorkingTree),
        "--is-inside-work-tree" => Some(Part::IsInsideWorkTree),
        "--is-bare-repository" => Some(Part::IsBareRepository),
        name => Rev::parse(name).map(Part::Rev),
    };
    let args = args.iter().skip(usize::from(absolute));
    let mut parts: Vec<_> = args.map(part).collect::<Option<_>>()?;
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
        let dirs = ["--git-dir", "--git-common-dir"];
        assert_eq!(
            parsed(&dirs),
            Some(Form::RevParse(vec![
                RevParsePart::GitDir,
                RevParsePart::GitCommonDir
            ]))
        );
        assert_eq!(
            parsed(&[&["--path-format=absolute"], &dirs[..]].concat()),
            Some(Form::RevParse(vec![
                RevParsePart::AbsoluteGitDir,
                RevParsePart::AbsoluteGitCommonDir
            ]))
        );
        for args in [
            &[][..],
            &["--path-format=absolute"],
            &["--path-format=relative", "--git-dir"],
            &["--path-format", "absolute", "--git-dir"],
            &["--git-dir", "--path-format=absolute"],
            &["--path-format=absolute", "--path-format=absolute"],
            &["--git-path", "HEAD"],
            &["--verify", "HEAD"],
            &["HEAD", "--"],
            &["HEAD^{commit}"],
            &["@"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
