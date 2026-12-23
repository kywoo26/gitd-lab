//! Walk a commit's tree in Git's tree order, treating gitlinks as leaves.

use std::path::Path;

use gitd_proto::form::Rev;
use gix::ObjectId;
use gix::object::Kind;
use gix::objs::{TreeRefIter, tree::name_order};

use super::objects::Objects;

pub(super) fn answer(rev: &Rev, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    // Git can emit earlier names before exceeding a configured tree depth.
    if repo.workdir()? != cwd || repo.config_snapshot().string("core.maxTreeDepth").is_some() {
        return None;
    }
    super::commit_graph::load(repo).ok()?;
    let objects = Objects::new(repo)?;
    let commit = super::tree_path::revision(objects, rev)?;
    let tree = super::tree_path::tree_of(objects, commit)?;
    let mut out = Vec::new();
    names(objects, tree, &mut Vec::new(), &mut out, 0)?;
    Some(out)
}

fn names(
    objects: Objects<'_>,
    tree: ObjectId,
    path: &mut Vec<u8>,
    out: &mut Vec<u8>,
    depth: usize,
) -> Option<()> {
    if depth > 256 {
        return None;
    }
    let object = objects.find(tree)?;
    if object.kind != Kind::Tree {
        return None;
    }
    let mut previous = None;
    let prefix = path.len();
    for entry in TreeRefIter::from_bytes(&object.data, objects.repo().object_hash()) {
        let entry = entry.ok()?;
        let name: &[u8] = entry.filename.as_ref();
        let directory = entry.mode.is_tree();
        if name.is_empty()
            || name.contains(&b'/')
            || previous.is_some_and(|(before, is_tree)| {
                name_order(before, is_tree, name, directory).is_ge()
            })
        {
            return None;
        }
        previous = Some((name, directory));
        path.extend_from_slice(name);
        if directory {
            path.push(b'/');
            names(objects, entry.oid.to_owned(), path, out, depth + 1)?;
        } else {
            out.extend_from_slice(path);
            out.push(0);
        }
        path.truncate(prefix);
    }
    Some(())
}
