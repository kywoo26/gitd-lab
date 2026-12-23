//! `git merge-base --is-ancestor <commit> <commit>`.

use super::{Reply, objects::Objects, revision_walk::History};

pub(super) fn answer(revs: &[String; 2], repo: &gix::Repository) -> Option<Reply> {
    let found = History::new(Objects::new(repo)?)?.is_ancestor(revs)?;
    Some(Reply {
        stdout: Vec::new(),
        code: i32::from(!found),
    })
}
