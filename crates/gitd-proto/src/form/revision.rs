//! The plain revision names the reachability commands take.

pub(super) fn operands<'a>(
    args: &'a [String],
    flag: &'static str,
) -> Option<impl Iterator<Item = &'a str>> {
    args.iter().any(|arg| arg == flag).then(|| {
        args.iter()
            .map(String::as_str)
            .filter(move |arg| *arg != flag)
    })
}

pub(super) fn range(name: &str) -> Option<[String; 2]> {
    let (left, right) = name.split_once("..")?;
    pair(left, right)
}

pub(super) fn pair(left: &str, right: &str) -> Option<[String; 2]> {
    [left, right]
        .iter()
        .all(|name| {
            // Abbreviated object IDs can compete with refs.
            if (4..=40).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                return name.len() == 40 && !name.bytes().any(|b| b.is_ascii_uppercase());
            }
            // Git resolves these prefixes in a worktree's ref store before
            // considering a branch with the same spelling.
            !name.starts_with("main-worktree/")
                && !name.starts_with("worktrees/")
                && !name.contains("..")
                && name.split('/').all(|part| {
                    part.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
                        && !part.ends_with('.')
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
        })
        .then(|| [left.to_owned(), right.to_owned()])
}
