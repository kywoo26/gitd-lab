//! `<rev>:<path>`, the name of a path in the tree of a commit, as `cat-file`
//! and `show` take it.

/// The revisions that are taken. Any other syntax, a branch name included,
/// is for git to resolve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rev {
    Head,
    /// Forty lower-case hex digits.
    Id(String),
}

impl Rev {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "HEAD" => Some(Self::Head),
            id if id.len() == 40 && id.bytes().all(lower_hex) => Some(Self::Id(id.to_owned())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreePath {
    pub rev: Rev,
    /// Components of a name in a tree, joined by `/`.
    pub path: String,
}

impl TreePath {
    /// The argument it was parsed from.
    pub fn name(&self) -> String {
        match &self.rev {
            Rev::Head => format!("HEAD:{}", self.path),
            Rev::Id(id) => format!("{id}:{}", self.path),
        }
    }

    /// `HEAD:<path>` or `<40 hex>:<path>`, where `<path>` is only names, as
    /// stored in a tree. `./x` and `../x` are relative to the directory the
    /// call runs in, and `a//b`, `a/./b`, `a/` and the empty path are not
    /// names in a tree: git reads those in its own ways.
    pub(super) fn parse(arg: &str) -> Option<Self> {
        let (rev, path) = arg.split_once(':')?;
        let rev = Rev::parse(rev)?;
        // Git 2.44 tries a describe suffix before splitting the object path.
        if path.rsplit_once("-g").is_some_and(|(_, suffix)| {
            (4..=40).contains(&suffix.len()) && suffix.bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            return None;
        }
        let names = !path.is_empty()
            && path
                .split('/')
                .all(|name| !name.is_empty() && name != "." && name != "..");
        names.then(|| Self {
            rev,
            path: path.to_owned(),
        })
    }
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef01234567";

    fn parsed(arg: &str) -> Option<TreePath> {
        TreePath::parse(arg)
    }

    #[test]
    fn head_and_full_ids_with_names() {
        let path = |rev, path: &str| {
            Some(TreePath {
                rev,
                path: path.to_owned(),
            })
        };
        assert_eq!(parsed("HEAD:a"), path(Rev::Head, "a"));
        assert_eq!(parsed("HEAD:a/b c/ü.txt"), path(Rev::Head, "a/b c/ü.txt"));
        assert_eq!(parsed("HEAD:a:b"), path(Rev::Head, "a:b"));
        assert_eq!(parsed("HEAD:a..b^@\t"), path(Rev::Head, "a..b^@\t"));
        assert_eq!(
            parsed(&format!("{ID}:src/lib.rs")),
            path(Rev::Id(ID.to_owned()), "src/lib.rs")
        );
    }

    #[test]
    fn the_name_is_what_was_parsed() {
        let id = format!("{ID}:a/b");
        for arg in ["HEAD:a", "HEAD:a/b c", id.as_str()] {
            assert_eq!(
                parsed(arg).map(|target| target.name()).as_deref(),
                Some(arg)
            );
        }
    }

    #[test]
    fn what_git_reads_otherwise_is_not_taken() {
        let upper = ID.to_uppercase();
        let upper = format!("{upper}:a");
        let short = format!("{}:a", &ID[..39]);
        for arg in [
            "HEAD",
            "HEAD:",
            ":a",
            "head:a",
            "@:a",
            "main:a",
            "HEAD~1:a",
            "HEAD^:a",
            "HEAD^{tree}:a",
            "HEAD:./a",
            "HEAD:../a",
            "HEAD:a/../b",
            "HEAD:a/./b",
            "HEAD:a//b",
            "HEAD:/a",
            "HEAD:a/",
            ":0:a",
            &upper,
            &short,
        ] {
            assert_eq!(parsed(arg), None, "{arg:?}");
        }
    }
}
