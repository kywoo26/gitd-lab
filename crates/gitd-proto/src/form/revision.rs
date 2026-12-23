//! One revision, as an argument names it. `Rev::parse` is the only grammar,
//! and every command that takes a revision takes all of it.

/// A revision, with its kind settled here. The daemon does not read the
/// string again to tell an ID from a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rev {
    Head,
    /// Forty lower-case hex digits.
    Id(String),
    /// The name of a ref as it was written, short or in full.
    Name(String),
}

impl Rev {
    /// Any other syntax is for git to resolve: abbreviated and upper-case
    /// IDs, which compete with refs, the operators, and the names git looks
    /// up in another worktree, before a branch of the same name.
    pub(super) fn parse(name: &str) -> Option<Self> {
        if name == "HEAD" {
            return Some(Self::Head);
        }
        if (4..=40).contains(&name.len()) && hex(name) {
            let full = name.len() == 40 && !name.bytes().any(|b| b.is_ascii_uppercase());
            return full.then(|| Self::Id(name.to_owned()));
        }
        let part = |part: &str| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part.strip_suffix(".lock").is_none()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        let elsewhere = name.starts_with("main-worktree/") || name.starts_with("worktrees/");
        (!elsewhere && !name.starts_with('-') && !name.contains("..") && name.split('/').all(part))
            .then(|| Self::Name(name.to_owned()))
    }

    /// The argument it was parsed from.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Head => "HEAD",
            Self::Id(name) | Self::Name(name) => name,
        }
    }
}

fn hex(name: &str) -> bool {
    name.bytes().all(|b| b.is_ascii_hexdigit())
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

pub(super) fn range(name: &str) -> Option<[Rev; 2]> {
    let (left, right) = name.split_once("..")?;
    pair(left, right)
}

pub(super) fn pair(left: &str, right: &str) -> Option<[Rev; 2]> {
    Some([Rev::parse(left)?, Rev::parse(right)?])
}

#[cfg(test)]
mod tests {
    use super::Rev;

    #[test]
    fn one_grammar_for_every_command() {
        let [id, long, upper] = ["a".repeat(40), "a".repeat(41), "A".repeat(40)];
        let [digits, short] = ["1".repeat(40), "1".repeat(39)];
        for (taken, names) in [
            (
                true,
                &[
                    "HEAD",
                    &id,
                    &digits,
                    "main",
                    "abc",
                    "feat.x",
                    "1topic",
                    "_topic",
                    &long,
                    "team/_topic-",
                    "team/-topic",
                    "topic.locked/x",
                    "worktrees-old/topic",
                    "refs/heads/main",
                    "refs/heads/1topic",
                    "refs/heads/deadbeef",
                    "refs/heads/main-worktree/HEAD",
                    "refs/heads/worktrees/linked/HEAD",
                ][..],
            ),
            (
                false,
                &[
                    "",
                    "@",
                    "-topic",
                    "deadbeef",
                    &upper,
                    &short,
                    "topic/",
                    "topic//x",
                    "topic/.x",
                    "topic.",
                    "topic.lock",
                    "topic.lock/x",
                    "a..b",
                    "HEAD~1",
                    "HEAD^",
                    "@{u}",
                    "main-worktree/HEAD",
                    "main-worktree/ORIG_HEAD",
                    "worktrees/linked/HEAD",
                ],
            ),
        ] {
            for &name in names {
                let rev = Rev::parse(name);
                assert_eq!(rev.is_some(), taken, "{name}");
                assert!(rev.iter().all(|rev| rev.as_str() == name), "{name}");
            }
        }
    }

    #[test]
    fn the_kind_is_settled_when_parsed() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(Rev::parse("HEAD"), Some(Rev::Head));
        assert_eq!(Rev::parse(id), Some(Rev::Id(id.to_owned())));
        assert_eq!(Rev::parse("head"), Some(Rev::Name("head".to_owned())));
    }
}
