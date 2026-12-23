//! `git merge-base --is-ancestor <commit> <commit>`.

use super::Rev;

pub(super) fn parse(args: &[String]) -> Option<[Rev; 2]> {
    let mut args = super::revision::operands(args, "--is-ancestor")?;
    match (args.next(), args.next(), args.next()) {
        (Some(left), Some(right), None) => super::revision::pair(left, right),
        _ => None,
    }
}
