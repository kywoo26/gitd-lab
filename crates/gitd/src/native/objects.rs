//! The objects of a repository, read as git reads them.
//!
//! Git follows `refs/replace/` wherever it reads an object and `info/grafts`
//! wherever it parses a commit, and either can make it write to stderr.
//! `Objects` exists only for a repository with neither, and every command
//! that reads an object makes one first. A comparison of the work tree learns
//! only on the way whether it reads one: `Judged` judges just before that. A
//! shallow file is for each form to judge.

use std::borrow::Cow;
use std::io::ErrorKind::NotFound;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use gix::object::Kind;
use gix::odb::{Header as _, find};
use gix::refs::file::Store;
use gix::{ObjectId, Repository};

#[derive(Clone, Copy)]
pub(super) struct Objects<'repo>(&'repo Repository);

impl<'repo> Objects<'repo> {
    /// `None` with any replace ref, whatever its name or value, or a graft
    /// file. Opens no file unless there is a directory `refs/replace`.
    pub(super) fn new(repo: &'repo Repository) -> Option<Self> {
        read_as_written(&repo.refs).map(|()| Self(repo))
    }

    pub(super) fn repo(self) -> &'repo Repository {
        self.0
    }

    /// An object of any kind, but a commit only if git takes its `header`.
    pub(super) fn find(self, id: ObjectId) -> Option<gix::Object<'repo>> {
        let object = self.unchecked(id)?;
        if object.kind == Kind::Commit {
            header(&object.data)?;
        }
        Some(object)
    }

    /// What an object holds, whatever its kind and even if it is a commit
    /// that `find` refuses.
    pub(super) fn bytes(self, id: ObjectId) -> Option<Vec<u8>> {
        Some(self.unchecked(id)?.detach().data)
    }

    #[expect(clippy::disallowed_methods, reason = "judged by `new`")]
    fn unchecked(self, id: ObjectId) -> Option<gix::Object<'repo>> {
        self.0.find_object(id).ok()
    }

    pub(super) fn blob(self, id: ObjectId) -> Option<gix::Blob<'repo>> {
        self.find(id)?.try_into_blob().ok()
    }

    /// The kind and size. As for git, an empty tree is always there.
    #[expect(clippy::disallowed_methods, reason = "judged by `new`")]
    pub(super) fn stat(self, id: ObjectId) -> Option<find::Header> {
        self.0.find_header(id).ok()
    }

    /// As `stat`, but an empty tree is there only if it is stored.
    #[expect(clippy::disallowed_fields, reason = "judged by `new`")]
    pub(super) fn stored(self, id: ObjectId) -> Option<find::Header> {
        self.0.objects.try_header(&id).ok()?
    }

    /// A commit whose `header` git takes.
    pub(super) fn commit(self, id: ObjectId) -> Option<gix::Commit<'repo>> {
        self.find(id)?.try_into_commit().ok()
    }
}

/// Whether git reads every object as it was written.
fn read_as_written(refs: &Store) -> Option<()> {
    let common = refs.common_dir_resolved();
    // Git reads the common directory only, but gix also replaces objects
    // by what a linked worktree's own directory holds.
    let linked = (refs.git_dir() != common).then_some(refs.git_dir());
    for dir in std::iter::once(common).chain(linked) {
        let loose = dir.join("refs/replace");
        match loose.metadata() {
            Err(error) if error.kind() == NotFound => {}
            // A ref of that very name replaces nothing.
            Ok(found) if found.is_file() => {}
            _ => only_directories(&loose)?,
        }
    }
    if let Some(packed) = refs.cached_packed_buffer().ok()? {
        let mut replaced = packed.iter_prefixed("refs/replace/".into()).ok()?;
        replaced.next().is_none().then_some(())?;
    }
    // Any other error, as with a file in place of `info`, tells nothing.
    match common.join("info/grafts").symlink_metadata() {
        Err(error) if error.kind() == NotFound => Some(()),
        _ => None,
    }
}

/// gix's ref iterator passes over the symlinks and invalid names that git
/// follows or warns about, so anything else in `dir` counts as a ref, but for
/// the names git skips itself, such as a lock file that was left behind. A
/// directory of such a name is left to git, since gix does look into it.
fn only_directories(dir: &Path) -> Option<()> {
    for entry in dir.read_dir().ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        let skipped = name.starts_with(b".") || name.ends_with(b".lock");
        match (skipped, entry.file_type().ok()?.is_dir()) {
            (true, false) => {}
            (false, true) => only_directories(&entry.path())?,
            _ => return None,
        }
    }
    Some(())
}

/// Whether the common directory has no `refs/replace`, or an empty one that
/// is no symlink. What follows parents or compares with a base leaves anything
/// else there to git, even if it replaces no object.
pub(super) fn no_loose_replace_refs(repo: &Repository) -> Option<()> {
    let loose = repo.common_dir().join("refs/replace");
    match loose.symlink_metadata() {
        Err(error) if error.kind() == NotFound => Some(()),
        Ok(found) if found.is_dir() => loose.read_dir().ok()?.next().is_none().then_some(()),
        _ => None,
    }
}

/// A repository whose work tree is compared. Whether git reads its objects
/// as they were written is judged once: before the first of them is read,
/// and not at all if none is.
pub(super) struct Judged<'repo> {
    repo: Cow<'repo, Repository>,
    verdict: Arc<OnceLock<bool>>,
}

impl<'repo> Judged<'repo> {
    pub(super) fn when_read(repo: &Repository) -> Self {
        let mut repo = repo.clone();
        let verdict = Arc::<OnceLock<bool>>::default();
        let judge = Judge {
            refs: repo.refs.clone(),
            verdict: Arc::clone(&verdict),
        };
        // Clones of the repository and the threads gix compares files in
        // get such a cache as well.
        #[expect(clippy::disallowed_fields, reason = "sets the cache that judges")]
        repo.objects
            .set_object_cache(move || Box::new(judge.clone()));
        Self {
            repo: Cow::Owned(repo),
            verdict,
        }
    }

    pub(super) fn already(objects: Objects<'repo>) -> Self {
        Self {
            repo: Cow::Borrowed(objects.0),
            verdict: Arc::new(true.into()),
        }
    }

    pub(super) fn repo(&self) -> &Repository {
        &self.repo
    }

    /// For a read gix's cache does not see: of a header, or one that git
    /// makes and gix does not.
    pub(super) fn judge(&self) -> Option<Objects<'_>> {
        judge(&self.repo.refs, &self.verdict).then_some(Objects(&self.repo))
    }

    /// `None` if gix asked for an object that git would read in another way,
    /// and so compared something else (`Judge`).
    pub(super) fn sound(&self) -> Option<()> {
        self.verdict.get().is_none_or(|&good| good).then_some(())
    }
}

fn judge(refs: &Store, verdict: &OnceLock<bool>) -> bool {
    *verdict.get_or_init(|| read_as_written(refs).is_some())
}

/// gix asks its object cache before it opens an object, also where only gix
/// knows that it needs one: attributes the work tree lacks, or the line
/// endings a file had. This cache holds nothing. In a repository that does
/// not pass it gives an empty blob, so that gix opens nothing there.
#[derive(Clone)]
struct Judge {
    refs: Store,
    verdict: Arc<OnceLock<bool>>,
}

impl gix::odb::pack::cache::Object for Judge {
    fn put(&mut self, _: ObjectId, _: Kind, _: &[u8]) {}

    fn get(&mut self, _: &ObjectId, out: &mut Vec<u8>) -> Option<Kind> {
        if judge(&self.refs, &self.verdict) {
            return None;
        }
        out.clear();
        Some(Kind::Blob)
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
/// recorded as a tree.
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

/// Forty hex digits, of either case as git takes them, and a newline, and
/// what follows.
fn id_line(line: &[u8]) -> Option<(ObjectId, &[u8])> {
    let (hex, rest) = line.split_at_checked(40)?;
    Some((ObjectId::from_hex(hex).ok()?, rest.strip_prefix(b"\n")?))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use testkit::{Fixture, Repo};

    use super::{Objects, header};

    /// Whatever way it is asked for, so that no command can go on with it.
    #[test]
    fn a_commit_whose_header_is_refused_is_not_given() {
        let fixture = Repo::new(Fixture::Clean).unwrap();
        let written = |text: String| {
            let file = fixture.path().join("raw");
            fs::write(&file, text).unwrap();
            let args = ["hash-object", "-t", "commit", "-w", "--literally", "raw"];
            let id = String::from_utf8(fixture.git(&args).unwrap().stdout).unwrap();
            gix::ObjectId::from_hex(id.trim().as_bytes()).unwrap()
        };
        let repo = gix::open(fixture.path()).unwrap();
        let objects = Objects::new(&repo).unwrap();
        let tree = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
        let good = written(format!("tree {tree}\n\ngood\n"));
        assert!(objects.find(good).is_some() && objects.commit(good).is_some());
        for parent in ["1234", tree] {
            let bad = written(format!("tree {tree}\nparent {parent}\n\nbad\n"));
            assert!(objects.find(bad).is_none() && objects.commit(bad).is_none());
            assert!(objects.bytes(bad).unwrap().ends_with(b"\n\nbad\n"));
        }
    }

    #[test]
    fn a_header_git_reports_an_error_on_is_refused() {
        let (tree, parent) = ("a".repeat(40), "b".repeat(40));
        let read =
            |raw: &str| header(raw.as_bytes()).map(|read| (read.parents.len(), read.rest.to_vec()));
        let good = format!("tree {tree}\nparent {parent}\nparent {parent}\nauthor");
        assert_eq!(read(&good), Some((2, b"author".to_vec())));
        let upper = format!("tree {}\nauthor", tree.to_uppercase());
        assert_eq!(read(&upper), Some((0, b"author".to_vec())));
        for bad in [
            format!("tree {tree}\n"),
            format!("tree {tree}\nparent {parent}\n"),
            format!("tree {tree}\nparent {tree}\nauthor"),
            format!("tree {tree}\nparent {parent}\nparent {tree}\nauthor"),
            format!("tree {tree}\nparent 1234\nauthor"),
            format!("tree {tree}\nparent {parent} \nauthor"),
            format!("tree {tree}\nparent {}\nauthor", tree.to_uppercase()),
            format!("tree {}\nauthor", "g".repeat(40)),
            format!("parent {parent}\nauthor"),
        ] {
            assert_eq!(read(&bad), None, "{bad:?}");
        }
    }
}
