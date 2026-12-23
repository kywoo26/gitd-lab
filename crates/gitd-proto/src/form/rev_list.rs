//! Range counts and parent lists.

use super::Rev;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevList {
    Count([Rev; 2]),
    Parents { range: [Rev; 2], explicit: bool },
}

pub(super) fn parse(args: &[String]) -> Option<RevList> {
    if let Some(mut operands) = super::revision::operands(args, "--count") {
        let range = super::revision::range(operands.next()?)?;
        return operands.next().is_none().then_some(RevList::Count(range));
    }
    let (args, explicit) = match args {
        [args @ .., end] if end == "--" => (args, true),
        _ => (args, false),
    };
    let [first, second] = args else { return None };
    let range = match (first.as_str(), second.as_str()) {
        ("--parents", range) | (range, "--parents") => super::revision::range(range)?,
        _ => return None,
    };
    Some(RevList::Parents { range, explicit })
}
