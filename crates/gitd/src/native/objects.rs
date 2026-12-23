//! The objects of a repository, read as git reads them.
//!
//! Git follows `refs/replace/` wherever it reads an object and `info/grafts`
//! wherever it parses a commit, and either can make it write to stderr.
//! `Objects` exists only for a repository with neither, and every command
//! that reads an object makes one first. A shallow file only changes what is
//! behind a commit's parents, so the commands that follow those check it
//! themselves.

use gix::{ObjectId, Repository};

use super::revision::absent;

#[derive(Clone, Copy)]
pub(super) struct Objects<'repo>(&'repo Repository);

impl<'repo> Objects<'repo> {
    /// `None` with any replace ref, whatever its name or value, or a graft
    /// file. Opens no file unless there is a directory `refs/replace`.
    pub(super) fn new(repo: &'repo Repository) -> Option<Self> {
        let common = repo.common_dir();
        // Git reads the common directory only, but gix also replaces objects
        // by what a linked worktree's own directory holds.
        let linked = (repo.git_dir() != common).then_some(repo.git_dir());
        for dir in std::iter::once(common).chain(linked) {
            // gix's ref iterator passes over the symlinks and invalid names
            // that git follows or warns about, so nothing may be there.
            let loose = dir.join("refs/replace");
            if !absent(&loose) && loose.read_dir().ok()?.next().is_some() {
                return None;
            }
        }
        if let Some(packed) = repo.refs.cached_packed_buffer().ok()? {
            let mut replaced = packed.iter_prefixed("refs/replace/".into()).ok()?;
            if replaced.next().is_some() {
                return None;
            }
        }
        absent(&common.join("info/grafts")).then_some(Self(repo))
    }

    pub(super) fn repo(self) -> &'repo Repository {
        self.0
    }

    /// A commit whose `header` git takes.
    pub(super) fn commit(self, id: ObjectId) -> Option<gix::Commit<'repo>> {
        let commit = self.0.find_commit(id).ok()?;
        header(&commit.data)?;
        Some(commit)
    }
}

pub(super) struct Header<'a> {
    pub(super) tree: ObjectId,
    pub(super) parents: Vec<ObjectId>,
    /// What follows the last parent.
    pub(super) rest: &'a [u8],
}

/// The tree and parents of a raw commit, or `None` where git's
/// `parse_commit_buffer` reports an error: a line of another shape, nothing
/// after the lines, or the commit's own tree as a parent, which git has just
/// recorded as a tree. Upper-case hex, which git takes, is `None` as well.
pub(super) fn header(raw: &[u8]) -> Option<Header<'_>> {
    let (tree, mut rest) = id_line(raw.strip_prefix(b"tree ")?)?;
    let mut parents = Vec::new();
    while let Some(line) = rest.strip_prefix(b"parent ") {
        let (parent, after) = id_line(line)?;
        parents.push(parent);
        rest = after;
    }
    (!rest.is_empty() && !parents.contains(&tree)).then_some(Header {
        tree,
        parents,
        rest,
    })
}

/// Forty lower-case hex digits and a newline, and what follows.
fn id_line(line: &[u8]) -> Option<(ObjectId, &[u8])> {
    let (hex, rest) = line.split_at_checked(40)?;
    let lower_hex = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    hex.iter().all(lower_hex).then_some(())?;
    Some((ObjectId::from_hex(hex).ok()?, rest.strip_prefix(b"\n")?))
}

#[cfg(test)]
mod tests {
    use super::header;

    #[test]
    fn a_header_git_reports_an_error_on_is_refused() {
        let (tree, parent) = ("a".repeat(40), "b".repeat(40));
        let read =
            |raw: &str| header(raw.as_bytes()).map(|read| (read.parents.len(), read.rest.to_vec()));
        let good = format!("tree {tree}\nparent {parent}\nparent {parent}\nauthor");
        assert_eq!(read(&good), Some((2, b"author".to_vec())));
        for bad in [
            format!("tree {tree}\n"),
            format!("tree {tree}\nparent {parent}\n"),
            format!("tree {tree}\nparent {tree}\nauthor"),
            format!("tree {tree}\nparent {parent}\nparent {tree}\nauthor"),
            format!("tree {tree}\nparent 1234\nauthor"),
            format!("tree {tree}\nparent {parent} \nauthor"),
            format!("tree {}\nauthor", tree.to_uppercase()),
            format!("parent {parent}\nauthor"),
        ] {
            assert_eq!(read(&bad), None, "{bad:?}");
        }
    }
}
