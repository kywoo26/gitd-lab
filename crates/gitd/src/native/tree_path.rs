//! A path in the tree of a commit, as git resolves `<rev>:<path>`.
//!
//! What `get_oid_with_context` and `get_tree_entry` do for the spellings
//! `gitd_proto::form::TreePath` takes: the commit a revision names, its
//! tree, and the entry along the path. Where git would report an error, or
//! read something this does not, the answer is `None`.

use gitd_proto::form::{Rev, TreePath};
use gix::ObjectId;
use gix::object::Kind;
use gix::objs::TreeRefIter;
use gix::objs::tree::{EntryMode, name_order};

use super::objects::{Objects, header};
use super::revision::resolve;

/// The blob (or symbolic link) the path names. A directory, a submodule
/// commit, a missing path and a missing object are all `None`.
pub(super) fn blob(objects: Objects<'_>, target: &TreePath) -> Option<ObjectId> {
    let (mode, id) = lookup(objects, target)?;
    (mode.is_blob() || mode.is_link()).then_some(id)
}

pub(super) fn revision(objects: Objects<'_>, rev: &Rev) -> Option<ObjectId> {
    let repo = objects.repo();
    super::pack_index::check(repo)?;
    resolve(repo, rev)
}

type Entry = (EntryMode, ObjectId);

pub(super) fn lookup(objects: Objects<'_>, target: &TreePath) -> Option<Entry> {
    let tree = tree_of(objects, revision(objects, &target.rev)?)?;
    below(objects, tree, &target.path).ok()?
}

/// The entry along the path, if there is one. An error is for git to report.
pub(super) fn below(objects: Objects<'_>, tree: ObjectId, path: &str) -> Result<Option<Entry>, ()> {
    let (mut tree, mut path) = (tree, path);
    while let Some((name, rest)) = path.split_once('/') {
        match entry(objects, tree, name.as_bytes())? {
            Some((mode, id)) if mode.is_tree() => (tree, path) = (id, rest),
            _ => return Ok(None),
        }
    }
    entry(objects, tree, path.as_bytes())
}

pub(super) fn tree_of(objects: Objects<'_>, commit: ObjectId) -> Option<ObjectId> {
    tree_in(&objects.commit(commit)?.data)
}

/// The tree of a raw commit. One written in upper-case hex is left to git.
pub(super) fn tree_in(commit: &[u8]) -> Option<ObjectId> {
    let (line, _) = commit.split_at_checked("tree ".len() + 40)?;
    (!line.iter().any(u8::is_ascii_uppercase)).then_some(())?;
    Some(header(commit)?.tree)
}

/// The first entry of the tree with this name. git stops looking where a
/// tree is out of order, so a tree that is not in git's order is an error.
fn entry(objects: Objects<'_>, tree: ObjectId, name: &[u8]) -> Result<Option<Entry>, ()> {
    let object = objects.find(tree).ok_or(())?;
    if object.kind != Kind::Tree {
        return Err(());
    }
    let mut found = None;
    let mut last: Option<(&[u8], bool)> = None;
    for entry in TreeRefIter::from_bytes(&object.data, objects.repo().object_hash()) {
        let entry = entry.map_err(drop)?;
        let this = (entry.filename.as_ref(), entry.mode.is_tree());
        if let Some((before, before_is_tree)) = last
            && name_order(before, before_is_tree, this.0, this.1).is_ge()
        {
            return Err(());
        }
        last = Some(this);
        if found.is_none() && this.0 == name {
            found = Some((entry.mode, entry.oid.to_owned()));
        }
    }
    Ok(found)
}
