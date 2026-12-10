//! Read-only, quiet, short lookup of HEAD.

use super::Form;

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let [a, b, c] = args else { return None };
    let parts = [a.as_str(), b.as_str(), c.as_str()];
    (parts.contains(&"HEAD")
        && parts.contains(&"--short")
        && (parts.contains(&"--quiet") || parts.contains(&"-q")))
    .then_some(Form::SymbolicRef)
}
