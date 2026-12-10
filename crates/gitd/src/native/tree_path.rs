//! A path in the tree of a commit, as git resolves `<rev>:<path>`.
//!
//! What `get_oid_with_context` and `get_tree_entry` do for the spellings
//! `gitd_proto::form::TreePath` takes: the commit `HEAD` or an id names, its
//! tree, and the entry along the path. Where git would report an error, or
//! read something this does not, the answer is `None`.

use gitd_proto::form::{Rev, TreePath};
use gix::ObjectId;
use gix::object::Kind;
use gix::objs::TreeRefIter;
use gix::objs::tree::{EntryMode, name_order};

/// The blob (or symbolic link) the path names. A directory, a submodule
/// commit, a missing path and a missing object are all `None`.
pub(super) fn blob(repo: &gix::Repository, target: &TreePath) -> Option<ObjectId> {
    let (mode, id) = lookup(repo, target)?;
    (mode.is_blob() || mode.is_link()).then_some(id)
}

pub(super) fn revision(repo: &gix::Repository, rev: &Rev) -> Option<ObjectId> {
    super::pack_index::check(repo)?;
    // git reads a replaced object in place of the original.
    let refs = repo.references().ok()?;
    if refs.prefixed("refs/replace/").ok()?.next().is_some() {
        return None;
    }
    match rev {
        Rev::Head => super::head(repo),
        Rev::Id(hex) => unambiguous(repo, hex),
    }
}

pub(super) fn lookup(repo: &gix::Repository, target: &TreePath) -> Option<(EntryMode, ObjectId)> {
    let commit = revision(repo, &target.rev)?;
    let mut tree = tree_of(repo, commit)?;
    let mut names = target.path.split('/').peekable();
    while let Some(name) = names.next() {
        let (mode, id) = entry(repo, tree, name.as_bytes())?;
        if names.peek().is_some() {
            if !mode.is_tree() {
                return None;
            }
            tree = id;
        } else {
            return Some((mode, id));
        }
    }
    None
}

/// A full id is taken as it is, but git warns that the name is ambiguous if
/// a ref has it as a name too, by any of the rules refs are looked up with
/// (`ref_rev_parse_rules`).
fn unambiguous(repo: &gix::Repository, hex: &str) -> Option<ObjectId> {
    let rules = [
        format!("refs/{hex}"),
        format!("refs/tags/{hex}"),
        format!("refs/heads/{hex}"),
        format!("refs/remotes/{hex}"),
        format!("refs/remotes/{hex}/HEAD"),
    ];
    for name in rules {
        if repo.try_find_reference(name.as_str()).ok()?.is_some() {
            return None;
        }
    }
    let at_the_top = |dir: &std::path::Path| dir.join(hex).symlink_metadata().is_ok();
    if at_the_top(repo.git_dir()) || at_the_top(repo.common_dir()) {
        return None;
    }
    ObjectId::from_hex(hex.as_bytes()).ok()
}

/// The tree of a commit, read as git's `parse_commit_buffer` reads the first
/// line: `tree`, forty lower-case hex digits, a newline, and more after it.
fn tree_of(repo: &gix::Repository, commit: ObjectId) -> Option<ObjectId> {
    let object = repo.find_object(commit).ok()?;
    if object.kind != Kind::Commit {
        return None;
    }
    let raw = object.data.as_slice();
    let hex = raw.strip_prefix(b"tree ")?.get(..40)?;
    let lower_hex = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    (raw.get(45) == Some(&b'\n') && raw.len() > 46 && hex.iter().all(lower_hex))
        .then(|| ObjectId::from_hex(hex).ok())
        .flatten()
}

/// The first entry of the tree with this name. git stops looking where a
/// tree is out of order, so a tree that is not in git's order is `None`.
fn entry(repo: &gix::Repository, tree: ObjectId, name: &[u8]) -> Option<(EntryMode, ObjectId)> {
    let object = repo.find_object(tree).ok()?;
    if object.kind != Kind::Tree {
        return None;
    }
    let mut found = None;
    let mut last: Option<(&[u8], bool)> = None;
    for entry in TreeRefIter::from_bytes(&object.data, repo.object_hash()) {
        let entry = entry.ok()?;
        let this = (entry.filename.as_ref(), entry.mode.is_tree());
        if let Some((before, before_is_tree)) = last
            && name_order(before, before_is_tree, this.0, this.1).is_ge()
        {
            return None;
        }
        last = Some(this);
        if found.is_none() && this.0 == name {
            found = Some((entry.mode, entry.oid.to_owned()));
        }
    }
    found
}
