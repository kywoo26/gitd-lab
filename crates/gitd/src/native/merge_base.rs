//! `git merge-base --is-ancestor <commit> <commit>`.

use gitd_proto::form::Rev;

use super::{Reply, objects::Objects, revision_walk::History};

pub(super) fn answer(revs: &[Rev; 2], repo: &gix::Repository) -> Option<Reply> {
    let history = History::new(Objects::new(repo)?)?;
    let [ancestor, tip] = history.endpoints(revs)?;
    let mut walk = history.walk(tip);
    // Finish both sides before returning. Git can diagnose bad parents even
    // when one of the paths has already reached the requested ancestor.
    let found = walk
        .try_fold(false, |found, id| id.map(|id| found || id == ancestor))
        .ok()?;
    walk.start(ancestor);
    for id in walk {
        id.ok()?;
    }
    Some(Reply {
        stdout: Vec::new(),
        code: i32::from(!found),
    })
}
