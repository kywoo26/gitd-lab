//! `git cat-file -s <rev>:<path>`.
//!
//! 1. arguments: `form::TreePath`, `HEAD` or an id and a name in the tree.
//! 2. repository: the path names a blob, read from the object database as
//!    git reads it (`tree_path`).
//! 3. output: the size of the blob in decimal and a newline.

use gitd_proto::form::TreePath;
use gix::object::Kind;

pub(super) fn answer(target: &TreePath, repo: &gix::Repository) -> Option<Vec<u8>> {
    let id = super::tree_path::blob(repo, target)?;
    let header = repo.find_header(id).ok()?;
    (header.kind() == Kind::Blob).then(|| format!("{}\n", header.size()).into_bytes())
}
