//! Size and existence of a resolved object. Git supplies diagnostics for
//! missing paths, ambiguous names, malformed objects and failed peels.

use gitd_proto::form::CatFile;
use gix::object::Kind;

use super::tree_path;

pub(super) fn answer(query: &CatFile, repo: &gix::Repository) -> Option<Vec<u8>> {
    match query {
        CatFile::Size(path) => {
            let id = tree_path::blob(repo, path)?;
            let header = repo.find_header(id).ok()?;
            (header.kind() == Kind::Blob).then(|| format!("{}\n", header.size()).into_bytes())
        }
        CatFile::Exists(path) => {
            let (_, id) = tree_path::lookup(repo, path)?;
            repo.find_header(id).ok()?;
            Some(Vec::new())
        }
        CatFile::Commit(rev) => {
            let id = tree_path::revision(repo, rev)?;
            if repo.common_dir().join("info/grafts").try_exists().ok()?
                || repo.is_shallow().ok()?
                || super::commit_graph::load(repo).ok()?.is_some()
            {
                return None;
            }
            let header = repo.find_header(id).ok()?;
            if header.kind() != Kind::Commit || header.size() > 16 << 20 {
                return None;
            }
            let commit = repo.find_object(id).ok()?.try_into_commit().ok()?;
            // Git interns the tree and parents in the same object table.
            let decoded = commit.decode().ok()?;
            if decoded.parents().any(|parent| parent == decoded.tree()) {
                return None;
            }
            let hash =
                gix::objs::compute_hash(repo.object_hash(), Kind::Commit, &commit.data).ok()?;
            (hash == id).then(Vec::new)
        }
    }
}
