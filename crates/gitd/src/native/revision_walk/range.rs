//! The walk behind `<excluded>..<included>` (`limit_list` in `revision.c`,
//! the same in git 2.44 and 2.56).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::hash::Hash;

use super::commits::Commits;

/// How many commits git still reads the parents of once only excluded ones
/// older than the last it found are left. Git has 5 (`SLOP`). With more, the
/// answer does not hang on that number, nor on the order among equal dates.
const SLOP: usize = 16;

struct Marks<Id> {
    /// Known to be reachable from the excluded side, also if not yet read.
    excluded: HashSet<Id>,
    /// In the queue and not known to be excluded.
    wanted: HashSet<Id>,
}

impl<Id: Copy + Eq + Hash> Marks<Id> {
    fn mark(&mut self, id: Id) -> bool {
        self.wanted.remove(&id);
        self.excluded.insert(id)
    }

    /// Exclude a commit and what it reaches through commits already read.
    fn exclude(&mut self, commits: &Commits<'_, Id>, id: Id) {
        let parents = |id| commits.known.get(id).map(|commit| &commit.parents);
        self.mark(id);
        let mut pending: Vec<_> = parents(&id).into_iter().flatten().collect();
        while let Some(id) = pending.pop() {
            if self.mark(*id) {
                pending.extend(parents(id).into_iter().flatten());
            }
        }
    }
}

/// The commits git finds, newest first, where equal dates leave the queue in
/// the order they came.
pub(super) fn range<Id: Copy + Eq + Hash + Ord>(
    commits: &mut Commits<'_, Id>,
    excluded: Id,
    included: Id,
) -> Option<Vec<Id>> {
    let mut marks = Marks {
        excluded: HashSet::new(),
        wanted: HashSet::from([included]),
    };
    let mut queue = BinaryHeap::new();
    let mut queued = HashSet::new();
    for id in [excluded, included] {
        let date = commits.get(id)?.date;
        if queued.insert(id) {
            queue.push((date, Reverse(queued.len()), id));
        }
    }
    marks.exclude(commits, excluded);
    let mut found = Vec::new();
    let mut oldest = u64::MAX;
    let mut slop = SLOP;
    while let Some((date, _, id)) = queue.pop() {
        let is_excluded = !marks.wanted.remove(&id);
        for parent in commits.get(id)?.parents.clone() {
            let date = commits.get(parent)?.date;
            if is_excluded {
                marks.exclude(commits, parent);
            }
            if queued.insert(parent) {
                queue.push((date, Reverse(queued.len()), parent));
                if !marks.excluded.contains(&parent) {
                    marks.wanted.insert(parent);
                }
            }
        }
        if !is_excluded {
            found.push(id);
            oldest = date;
        } else if !marks.wanted.is_empty() || queue.peek().is_some_and(|next| next.0 >= oldest) {
            slop = SLOP;
        } else {
            slop -= 1;
            if slop == 0 {
                break;
            }
        }
    }
    found.retain(|id| !marks.excluded.contains(id));
    Some(found)
}
