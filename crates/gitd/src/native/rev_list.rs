//! `git rev-list --count` and `--parents` over a two-dot range.

use std::{io::Write as _, path::Path};

use gitd_proto::form::{Rev, RevList};

use super::{objects::Objects, revision::absent, revision_walk::History};

pub(super) fn answer(list: &RevList, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    let (range, explicit) = match list {
        RevList::Count(range) => (range, false),
        RevList::Parents { range, explicit } => (range, *explicit),
    };
    let [left, right] = range;
    // With no explicit `--`, a range can also name a worktree path.
    if !explicit && !absent(&cwd.join(format!("{}..{}", left.as_str(), right.as_str()))) {
        return None;
    }
    let history = History::new(Objects::new(repo)?)?;
    match list {
        RevList::Count(_) => count(&history, range),
        RevList::Parents { .. } => parents(&history, range),
    }
}

fn count(history: &History<'_>, revs: &[Rev; 2]) -> Option<Vec<u8>> {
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

fn parents(history: &History<'_>, revs: &[Rev; 2]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for (id, commit) in history.ordered_range(revs, usize::MAX)? {
        write!(out, "{id}").ok()?;
        for parent in commit.parents {
            write!(out, " {parent}").ok()?;
        }
        writeln!(out).ok()?;
    }
    Some(out)
}
