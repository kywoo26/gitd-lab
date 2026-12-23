//! `git rev-list --count` and `--parents` over a two-dot range.

use std::{io::Write as _, path::Path};

use gitd_proto::form::RevList;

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
    let commits = History::new(Objects::new(repo)?)?.range(range, |_| false)?;
    let mut out = Vec::new();
    if let RevList::Count(_) = list {
        writeln!(out, "{}", commits.len()).ok()?;
        return Some(out);
    }
    for (id, commit) in commits {
        write!(out, "{id}").ok()?;
        for parent in commit.parents {
            write!(out, " {parent}").ok()?;
        }
        writeln!(out).ok()?;
    }
    Some(out)
}
