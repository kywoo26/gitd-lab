//! `git rev-parse HEAD`.

use super::Form;

/// Only `HEAD` alone. Every other argument of rev-parse is either an option
/// with output of its own or a revision whose syntax git resolves.
pub(super) fn parse(args: &[String]) -> Option<Form> {
    matches!(args, [head] if head == "HEAD").then_some(Form::RevParseHead)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_head_alone() {
        let parsed = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
            parse(&args)
        };
        assert_eq!(parsed(&["HEAD"]), Some(Form::RevParseHead));
        for args in [
            &[][..],
            &["head"],
            &["HEAD", "HEAD"],
            &["--verify", "HEAD"],
            &["HEAD", "--"],
            &["HEAD^{commit}"],
            &["@"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
