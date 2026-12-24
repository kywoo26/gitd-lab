//! Listings of a commit's tree in Git's tree order, with gitlinks as leaves:
//! every name below it, its own entries, or the entry of one path.

use std::path::Path;

use gitd_proto::form::{Listing, LsTree};
use gix::ObjectId;
use gix::object::Kind;
use gix::objs::TreeRefIter;
use gix::objs::tree::{EntryKind, EntryMode, name_order};

use super::objects::Objects;
use super::quote::end_record;
use super::tree_path;

pub(super) fn answer(query: &LsTree, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    let config = repo.config_snapshot();
    // Git can emit earlier names before exceeding a configured tree depth.
    if repo.workdir()? != cwd || config.string("core.maxTreeDepth").is_some() {
        return None;
    }
    super::commit_graph::load(repo).ok()?;
    let objects = Objects::new(repo)?;
    let commit = tree_path::revision(objects, &query.rev)?;
    let tree = tree_path::tree_of(objects, commit)?;
    let quote_high = config.boolean("core.quotePath").unwrap_or(true);
    let mut out = Vec::new();
    match &query.listing {
        Listing::Names => names(objects, tree, &mut Vec::new(), &mut out, 0)?,
        Listing::Level => entries(objects, tree, |name, mode, id| {
            let (mode, kind) = written(mode);
            out.extend_from_slice(format!("{mode} {kind} {id}\t").as_bytes());
            end_record(name, query.nul, quote_high, &mut out);
            Some(())
        })?,
        Listing::Path(path) => {
            if let Some((mode, id)) = tree_path::below(objects, tree, path).ok()? {
                let (mode, kind) = written(mode);
                let size = match kind {
                    "blob" => objects.stat(id)?.size().to_string(),
                    _ => "-".to_owned(),
                };
                out.extend_from_slice(format!("{mode} {kind} {id} {size:>7}\t").as_bytes());
                end_record(path.as_bytes(), query.nul, quote_high, &mut out);
            }
        }
    }
    Some(out)
}

/// What git writes for a mode, of which it only takes the kind
/// (`canon_mode`), and the type of the object there.
fn written(mode: EntryMode) -> (&'static str, &'static str) {
    match mode.kind() {
        EntryKind::Tree => ("040000", "tree"),
        EntryKind::Blob => ("100644", "blob"),
        EntryKind::BlobExecutable => ("100755", "blob"),
        EntryKind::Link => ("120000", "blob"),
        EntryKind::Commit => ("160000", "commit"),
    }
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
    let prefix = path.len();
    entries(objects, tree, |name, mode, id| {
        path.extend_from_slice(name);
        if mode.is_tree() {
            path.push(b'/');
            names(objects, id, path, out, depth + 1)?;
        } else {
            out.extend_from_slice(path);
            out.push(0);
        }
        path.truncate(prefix);
        Some(())
    })
}

/// Calls `each` with the entries of one tree, which has to be in git's order.
fn entries(
    objects: Objects<'_>,
    tree: ObjectId,
    mut each: impl FnMut(&[u8], EntryMode, ObjectId) -> Option<()>,
) -> Option<()> {
    let object = objects.find(tree)?;
    if object.kind != Kind::Tree {
        return None;
    }
    let mut previous = None;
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
        each(name, entry.mode, entry.oid.to_owned())?;
    }
    Some(())
}
