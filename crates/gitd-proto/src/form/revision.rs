//! One revision, as an argument names it.
//!
//! `Rev::parse` is the only grammar. Commands still differ in what they take,
//! and say so with a limit on the parsed revision (`unnamed`, `local`,
//! `endpoint`) in place of a grammar of their own.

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

    /// The full name of the local branch that a name may stand for.
    pub fn branch(&self) -> Option<String> {
        let Self::Name(name) = self else { return None };
        let short = name.strip_prefix("refs/heads/").unwrap_or(name);
        Some(format!("refs/heads/{short}"))
    }

    /// `<rev>:<path>` and `<rev>^{commit}` take no name.
    pub(super) fn unnamed(self) -> Option<Self> {
        (!matches!(self, Self::Name(_))).then_some(self)
    }

    /// `log -1 <rev> --` and `diff <rev>` take the plain name of a local
    /// branch, with or without `refs/heads/`: a letter first, no dot, and not
    /// all hex digits where that is longer than an ID.
    pub(super) fn local(self) -> Option<Self> {
        if let Self::Name(name) = &self {
            let branch = name.strip_prefix("refs/heads/").unwrap_or(name);
            let letter = branch.starts_with(|c: char| c.is_ascii_alphabetic());
            let long_hex = name.len() > 40 && hex(name);
            (letter && !branch.contains('.') && !long_hex).then_some(())?;
        }
        Some(self)
    }

    /// The ends of a range and `merge-base` take any name but one with a
    /// component that starts with `-`.
    pub(super) fn endpoint(self) -> Option<Self> {
        (!self.as_str().contains("/-")).then_some(self)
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
    let end = |name| Rev::parse(name)?.endpoint();
    Some([end(left)?, end(right)?])
}

#[cfg(test)]
mod tests {
    use super::Rev;

    /// Every spelling with the limits it is within: `unnamed`, `local` and
    /// `endpoint`. `None` is a spelling no command takes.
    #[test]
    fn one_grammar_and_the_limits_of_the_commands() {
        let [id, long, upper] = ["a".repeat(40), "a".repeat(41), "A".repeat(40)];
        let [digits, short] = ["1".repeat(40), "1".repeat(39)];
        for (name, limits) in [
            ("HEAD", Some([true, true, true])),
            (&id, Some([true, true, true])),
            (&digits, Some([true, true, true])),
            ("main", Some([false, true, true])),
            ("abc", Some([false, true, true])),
            ("team/_topic-", Some([false, true, true])),
            ("worktrees-old/topic", Some([false, true, true])),
            ("refs/heads/main", Some([false, true, true])),
            ("refs/heads/deadbeef", Some([false, true, true])),
            ("refs/heads/main-worktree/HEAD", Some([false, true, true])),
            (
                "refs/heads/worktrees/linked/HEAD",
                Some([false, true, true]),
            ),
            ("team/-topic", Some([false, true, false])),
            ("feat.x", Some([false, false, true])),
            ("1topic", Some([false, false, true])),
            ("_topic", Some([false, false, true])),
            ("refs/heads/1topic", Some([false, false, true])),
            (&long, Some([false, false, true])),
            ("", None),
            ("@", None),
            ("-topic", None),
            ("deadbeef", None),
            (&upper, None),
            (&short, None),
            ("topic/", None),
            ("topic//x", None),
            ("topic/.x", None),
            ("topic.", None),
            ("a..b", None),
            ("HEAD~1", None),
            ("HEAD^", None),
            ("@{u}", None),
            ("main-worktree/HEAD", None),
            ("main-worktree/ORIG_HEAD", None),
            ("worktrees/linked/HEAD", None),
        ] {
            let rev = Rev::parse(name);
            assert!(rev.iter().all(|rev| rev.as_str() == name), "{name}");
            let within = rev.map(|rev| {
                let limits = [Rev::unnamed, Rev::local, Rev::endpoint];
                limits.map(|limit| limit(rev.clone()).is_some())
            });
            assert_eq!(within, limits, "{name}");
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
