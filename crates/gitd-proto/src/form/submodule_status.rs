use super::Form;

pub(super) fn parse(args: &[String]) -> Option<Form> {
    matches!(args, [status] if status == "status").then_some(Form::SubmoduleStatus)
}
