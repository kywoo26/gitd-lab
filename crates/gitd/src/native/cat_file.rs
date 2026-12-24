//! Size and existence of a resolved object. Git supplies diagnostics for
//! missing paths, ambiguous names, malformed objects and failed peels.

use gitd_proto::form::CatFile;
use gix::ObjectId;
use gix::object::Kind;

use super::{objects::Objects, tree_path};

pub(super) fn answer(query: &CatFile, repo: &gix::Repository) -> Option<Vec<u8>> {
    let objects = Objects::new(repo)?;
    match query {
        CatFile::Size(path) => {
            let id = tree_path::blob(objects, path)?;
            let header = objects.stat(id)?;
            (header.kind() == Kind::Blob).then(|| format!("{}\n", header.size()).into_bytes())
        }
        CatFile::ObjectSize(id) => {
            let header = objects.stat(tree_path::revision(objects, id)?)?;
            Some(format!("{}\n", header.size()).into_bytes())
        }
        CatFile::Exists(path) => {
            let (_, id) = tree_path::lookup(objects, path)?;
            objects.stat(id)?;
            Some(Vec::new())
        }
        CatFile::Commit(rev) => {
            let id = tree_path::revision(objects, rev)?;
            if repo.is_shallow().ok()? || super::commit_graph::load(repo).ok()?.is_some() {
                return None;
            }
            let commit = parsed(objects, id)?.try_into_commit().ok()?;
            commit.decode().ok()?;
            Some(Vec::new())
        }
        CatFile::Tree(rev) => {
            super::commit_graph::load(repo).ok()?;
            let mut object = parsed(objects, tree_path::revision(objects, rev)?)?;
            // An annotated tag may name another one.
            while object.kind == Kind::Tag {
                let tag = object.into_tag();
                let tag = tag.decode().ok()?;
                object = parsed(objects, tag.target()).filter(|to| to.kind == tag.target_kind)?;
            }
            if object.kind == Kind::Commit {
                object = parsed(objects, tree_path::tree_in(&object.data)?)?;
            }
            (object.kind == Kind::Tree).then(Vec::new)
        }
    }
}

/// An object as git reads it to look inside: whole, and only if it has the
/// ID it is stored under. One too large to hold is left to git.
fn parsed(objects: Objects<'_>, id: ObjectId) -> Option<gix::Object<'_>> {
    (objects.stat(id)?.size() <= 16 << 20).then_some(())?;
    let object = objects.find(id)?;
    let hash = gix::objs::compute_hash(id.kind(), object.kind, &object.data).ok()?;
    (hash == id).then_some(object)
}
