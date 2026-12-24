use super::Form;

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    matches!(words[..], ["status"] | ["status", "--"]).then_some(Form::SubmoduleStatus)
}
