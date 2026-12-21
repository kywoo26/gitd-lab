//! The plain revision names used by single-commit and reachability queries.

// Git은 같은 이름의 브랜치보다 작업 트리 전용 ref를 먼저 찾는다.
// refs/heads/를 명시한 이름은 이 표기와 구분한다.
fn worktree_qualified(name: &str) -> bool {
    name.starts_with("main-worktree/") || name.starts_with("worktrees/")
}

/// A single diff base or log starting point. Bare hex names can compete
/// with abbreviated object IDs. Only take a full lower-case ID.
pub(super) fn single(name: &str) -> bool {
    if name.len() >= 4 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return name.len() == 40 && !name.bytes().any(|b| b.is_ascii_uppercase());
    }
    let branch = name.strip_prefix("refs/heads/").unwrap_or(name);
    !worktree_qualified(name)
        && branch.starts_with(|c: char| c.is_ascii_alphabetic())
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_/".contains(&b))
        && !branch.ends_with('/')
        && !branch.contains("//")
}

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
            !worktree_qualified(name)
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

#[cfg(test)]
mod tests {
    use super::single;

    #[test]
    fn single_commit_ids_and_local_names() {
        for name in [
            "HEAD",
            "main",
            "refs/heads/deadbeef",
            "refs/heads/main-worktree/HEAD",
            "refs/heads/worktrees/linked/HEAD",
            "worktrees-old/topic",
            &"1".repeat(40),
            &"a".repeat(40),
        ] {
            assert!(single(name), "{name}");
        }
        for name in [
            "deadbeef",
            "1topic",
            "refs/heads/1topic",
            "topic//x",
            "main-worktree/HEAD",
            "main-worktree/ORIG_HEAD",
            "worktrees/linked/HEAD",
            &"A".repeat(40),
            &"1".repeat(39),
            &"a".repeat(41),
        ] {
            assert!(!single(name), "{name}");
        }
    }
}
