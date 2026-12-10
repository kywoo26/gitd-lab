//! `git rev-list --count <commit>..<commit>`.

use std::path::Path;

use super::revision_walk::{History, absent};

pub(super) fn answer(revs: &[String; 2], repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    let [left, right] = revs;
    // With no explicit `--`, a range can also name a worktree path.
    if !absent(&cwd.join(format!("{left}..{right}"))) {
        return None;
    }
    let history = History::new(repo)?;
    let [left, right] = history.endpoints(revs)?;
    let mut walk = history.walk(left);
    for id in walk.by_ref() {
        id.ok()?;
    }
    // Retain the visited set as the exclusion set for the right side.
    walk.start(right);
    let mut count = 0_i32;
    for id in walk {
        id.ok()?;
        count = count.checked_add(1)?;
    }
    Some(format!("{count}\n").into_bytes())
}
