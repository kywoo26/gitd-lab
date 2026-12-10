//! `git rev-list --count <commit>..<commit>`.

pub(super) fn parse(args: &[String]) -> Option<[String; 2]> {
    let mut args = super::revision::operands(args, "--count")?;
    let (left, right) = args.next()?.split_once("..")?;
    args.next().is_none().then(|| super::revision::pair(left, right))?
}
