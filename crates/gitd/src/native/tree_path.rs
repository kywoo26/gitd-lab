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

use super::objects::Objects;

/// The blob (or symbolic link) the path names. A directory, a submodule
/// commit, a missing path and a missing object are all `None`.
pub(super) fn blob(objects: Objects<'_>, target: &TreePath) -> Option<ObjectId> {
    let (mode, id) = lookup(objects, target)?;
    (mode.is_blob() || mode.is_link()).then_some(id)
}

pub(super) fn revision(objects: Objects<'_>, rev: &Rev) -> Option<ObjectId> {
    let repo = objects.repo();
    super::pack_index::check(repo)?;
    match rev {
        Rev::Head => super::head(repo),
        Rev::Id(hex) => unambiguous(repo, hex),
    }
}

pub(super) fn lookup(objects: Objects<'_>, target: &TreePath) -> Option<(EntryMode, ObjectId)> {
    let mut tree = tree_of(objects, revision(objects, &target.rev)?)?;
    let mut names = target.path.split('/').peekable();
    while let Some(name) = names.next() {
        let (mode, id) = entry(objects.repo(), tree, name.as_bytes())?;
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
    super::revision::unambiguous(repo, hex, "")?;
    ObjectId::from_hex(hex.as_bytes()).ok()
}

/// The tree of a commit. One written in upper-case hex is left to git.
pub(super) fn tree_of(objects: Objects<'_>, commit: ObjectId) -> Option<ObjectId> {
    let commit = objects.commit(commit)?;
    let (line, _) = commit.data.split_at_checked("tree ".len() + 40)?;
    (!line.iter().any(u8::is_ascii_uppercase)).then_some(())?;
    Some(commit.tree_id().ok()?.detach())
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
