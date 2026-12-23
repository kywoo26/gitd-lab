//! Size and existence of a resolved object. Git supplies diagnostics for
//! missing paths, ambiguous names, malformed objects and failed peels.

use gitd_proto::form::CatFile;
use gix::object::Kind;

use super::{objects::Objects, tree_path};

pub(super) fn answer(query: &CatFile, repo: &gix::Repository) -> Option<Vec<u8>> {
    let objects = Objects::new(repo)?;
    match query {
        CatFile::Size(path) => {
            let id = tree_path::blob(objects, path)?;
            let header = repo.find_header(id).ok()?;
            (header.kind() == Kind::Blob).then(|| format!("{}\n", header.size()).into_bytes())
        }
        CatFile::Exists(path) => {
            let (_, id) = tree_path::lookup(objects, path)?;
            repo.find_header(id).ok()?;
            Some(Vec::new())
        }
        CatFile::Commit(rev) => {
            let id = tree_path::revision(objects, rev)?;
            if repo.is_shallow().ok()?
                || super::commit_graph::load(repo).ok()?.is_some()
                || repo.find_header(id).ok()?.size() > 16 << 20
            {
                return None;
            }
            let commit = objects.commit(id)?;
            commit.decode().ok()?;
            let hash =
                gix::objs::compute_hash(repo.object_hash(), Kind::Commit, &commit.data).ok()?;
            (hash == id).then(Vec::new)
        }
    }
}
