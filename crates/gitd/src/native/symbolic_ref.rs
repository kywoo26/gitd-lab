//! `git symbolic-ref --quiet --short HEAD` for a direct branch or detached HEAD.

use super::{Reply, gitdir, revision};

pub(super) fn answer(repo: &gix::Repository) -> Option<Reply> {
    let head = gitdir::read_regular(&repo.git_dir().join("HEAD"), 255)?;
    let head = gitdir::trim_eol(&head);
    if revision::oid(head) {
        return Some(Reply {
            stdout: Vec::new(),
            code: 1,
        });
    }
    let branch = revision::direct_branch(repo, head)?;
    // Git also resolves these spellings against another worktree's gitdir.
    if branch.starts_with("main-worktree/") || branch.starts_with("worktrees/") {
        return None;
    }
    revision::unambiguous(repo, branch, Some(head.strip_prefix("ref: ")?))?;
    Some(format!("{branch}\n").into_bytes().into())
}
