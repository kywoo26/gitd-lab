//! Tracking counts shared by status and ref formatting (Git’s
//! `remote.c:stat_branch_pair`).

mod cut;

use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{BinaryHeap, HashMap};
use std::hash::Hash;

use gix::{ObjectId, Repository, objs::Kind, odb::Header as _};

pub(super) struct History<'repo> {
    repo: &'repo Repository,
    storage: OnceCell<Option<()>>,
}

impl<'repo> History<'repo> {
    pub(super) fn new(repo: &'repo Repository) -> Self {
        Self {
            repo,
            storage: OnceCell::new(),
        }
    }

    pub(super) fn counts(&self, ours: ObjectId, theirs: ObjectId) -> Option<(usize, usize)> {
        (*self.storage.get_or_init(|| {
            super::commit_graph::load(self.repo).ok()?;
            super::pack_index::check(self.repo)
        }))?;
        let counts = between(self.repo, ours, theirs, Some(16_384))?;
        (counts.0 + counts.1 <= 4096).then_some(counts)
    }
}

/// Commits only `ours` reaches and commits only `theirs` reaches, or
/// `None` if history is not what the objects say (shallow, grafts, replace
/// refs) or the count is not plain (`ahead_behind`).
pub(super) fn between(
    repo: &gix::Repository,
    ours: gix::ObjectId,
    theirs: gix::ObjectId,
    budget: Option<usize>,
) -> Option<(usize, usize)> {
    let replaced = repo.references().ok()?;
    let replaced = replaced.prefixed("refs/replace/").ok()?.next().is_some();
    let grafts = repo.common_dir().join("info").join("grafts");
    if replaced || repo.is_shallow().ok()? || grafts.exists() {
        return None;
    }
    ahead_behind(ours, theirs, budget, |id| {
        let object = repo.try_find_object(*id).ok()??;
        let commit = object.try_into_commit().ok()?;
        let parsed = super::log::parse(&commit.data)?;
        let tree = commit.tree_id().ok()?.detach();
        let kind =
            |id: ObjectId, kind| (repo.objects.try_header(&id).ok()??.kind() == kind).then_some(());
        kind(tree, Kind::Tree)?;
        for &parent in &parsed.parents {
            kind(parent, Kind::Commit)?;
        }
        Some((parsed.date, parsed.parents))
    })
}

const OURS: u8 = 1;
const THEIRS: u8 = 2;
const BOTH: u8 = OURS | THEIRS;

/// How many commits further git reads once it has its answer (`SLOP` in
/// `revision.c` is 5), with room for the order among equal dates.
const SLOP: usize = 16;

/// A commit on the walk.
struct Walked<Id> {
    date: u64,
    parents: Vec<Id>,
    /// The sides that reach it, and those already passed to its parents.
    reached: u8,
    passed: u8,
}

/// The commits reachable from `ours` but not from `theirs`, and the
/// reverse, counted as `git rev-list --left-right ours...theirs` counts
/// them. `read` gives a commit's date and parents.
///
/// Walk newest first, passing the sides that reach a commit to its parents.
/// Git's date-ordered `limit_list` can stop after five uninteresting
/// commits older than its last interesting commit. Check whole date groups
/// beyond that point so ties and skew cannot change what Git sees there.
fn ahead_behind<Id: Copy + Eq + Hash + Ord>(
    ours: Id,
    theirs: Id,
    budget: Option<usize>,
    mut read: impl FnMut(&Id) -> Option<(u64, Vec<Id>)>,
) -> Option<(usize, usize)> {
    let mut walked: HashMap<Id, Walked<Id>> = HashMap::new();
    let mut queue = BinaryHeap::new();
    let mut queued = 0_u64;
    // Commits in the queue that only one side reaches.
    let mut one_sided = 0_usize;
    for (id, side) in [(ours, OURS), (theirs, THEIRS)] {
        let (date, parents) = read(&id)?;
        if ours == theirs {
            return Some((0, 0));
        }
        let (reached, passed) = (side, 0);
        walked.insert(
            id,
            Walked {
                date,
                parents,
                reached,
                passed,
            },
        );
        queue.push((date, Reverse(queued), id));
        queued += 1;
        one_sided += 1;
    }
    let mut oldest_counted = u64::MAX;
    let mut slop = SLOP;
    let mut slop_date = u64::MAX;
    while let Some((date, _, id)) = queue.pop() {
        if slop == 0 && date < slop_date {
            cut::verify(&walked)?;
            break;
        }
        let commit = walked.get_mut(&id)?;
        if commit.passed == commit.reached {
            continue;
        }
        let side = commit.reached;
        commit.passed = side;
        if side != BOTH {
            one_sided -= 1;
            oldest_counted = date;
        } else if one_sided == 0 && date < oldest_counted {
            slop = slop.saturating_sub(1);
            slop_date = date;
        }
        let parents = commit.parents.clone();
        for parent in parents {
            if budget.is_some_and(|limit| walked.len() >= limit) && !walked.contains_key(&parent) {
                return None;
            }
            let known = match walked.entry(parent) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => {
                    let (date, parents) = read(&parent)?;
                    let (reached, passed) = (0, 0);
                    new.insert(Walked {
                        date,
                        parents,
                        reached,
                        passed,
                    })
                }
            };
            if known.date > date {
                return None;
            }
            if known.reached | side == known.reached {
                continue;
            }
            let was = known.passed != known.reached && known.reached != BOTH;
            known.reached |= side;
            match (was, known.reached != BOTH) {
                (false, true) => one_sided += 1,
                (true, false) => one_sided -= 1,
                _ => {}
            }
            queue.push((known.date, Reverse(queued), parent));
            queued += 1;
        }
    }
    let count = |side| walked.values().filter(|c| c.reached == side).count();
    Some((count(OURS), count(THEIRS)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts over a made-up history given as `(id, date, parents)`.
    fn counted(history: &[(u32, u64, &[u32])], ours: u32, theirs: u32) -> Option<(usize, usize)> {
        ahead_behind(ours, theirs, None, |id| {
            let &(_, date, parents) = history.iter().find(|(known, ..)| known == id)?;
            Some((date, parents.to_vec()))
        })
    }

    /// The sets themselves, without regard to dates.
    fn by_sets(history: &[(u32, u64, &[u32])], ours: u32, theirs: u32) -> (usize, usize) {
        let reach = |start: u32| {
            let (mut seen, mut todo) = (std::collections::BTreeSet::new(), vec![start]);
            while let Some(id) = todo.pop() {
                if seen.insert(id) {
                    let parents = history.iter().find(|(known, ..)| *known == id).unwrap().2;
                    todo.extend(parents);
                }
            }
            seen
        };
        let (a, b) = (reach(ours), reach(theirs));
        (a.difference(&b).count(), b.difference(&a).count())
    }

    #[test]
    fn counts_what_only_one_side_reaches() {
        // 1 - 2 - 3 - 4 (ours)
        //      \
        //       5 - 6 - 7 (theirs), and 8 merges 4 and 6.
        let history: &[(u32, u64, &[u32])] = &[
            (1, 10, &[]),
            (2, 20, &[1]),
            (3, 30, &[2]),
            (4, 40, &[3]),
            (5, 25, &[2]),
            (6, 35, &[5]),
            (7, 45, &[6]),
            (8, 50, &[4, 6]),
        ];
        assert_eq!(counted(history, 4, 7), Some((2, 3)));
        assert_eq!(counted(history, 7, 4), Some((3, 2)));
        assert_eq!(counted(history, 4, 4), Some((0, 0)));
        assert_eq!(counted(history, 4, 2), Some((2, 0)));
        assert_eq!(counted(history, 2, 4), Some((0, 2)));
        assert_eq!(counted(history, 8, 7), Some((3, 1)));
        assert_eq!(counted(history, 1, 8), Some((0, 6)));
        assert_eq!(counted(history, 4, 9), None, "a commit that is missing");
    }

    #[test]
    fn equal_dates_do_not_hide_a_shared_commit() {
        // Every commit has the same date; 3 is reached from ours first and
        // from theirs only through 5 and 4.
        let history: &[(u32, u64, &[u32])] = &[
            (1, 7, &[]),
            (2, 7, &[1]),
            (3, 7, &[2]),
            (4, 7, &[3]),
            (5, 7, &[4]),
            (6, 7, &[3]),
        ];
        for (ours, theirs) in [(6, 5), (5, 6), (3, 5), (6, 1), (2, 6)] {
            let expected = by_sets(history, ours, theirs);
            assert_eq!(
                counted(history, ours, theirs),
                Some(expected),
                "{ours} {theirs}"
            );
        }
    }

    #[test]
    fn a_parent_newer_than_its_child_is_left_to_git() {
        // 3 was committed with a clock in the past.
        let history: &[(u32, u64, &[u32])] = &[
            (1, 10, &[]),
            (2, 50, &[1]),
            (3, 5, &[2]),
            (4, 6, &[3]),
            (5, 60, &[2]),
        ];
        assert_eq!(counted(history, 5, 4), None);
        assert_eq!(counted(history, 4, 5), None);
        // Seen within the slop, past the answer.
        let deep: &[(u32, u64, &[u32])] = &[
            (1, 99, &[]),
            (2, 20, &[1]),
            (3, 30, &[2]),
            (4, 40, &[3]),
            (5, 41, &[3]),
        ];
        assert_eq!(counted(deep, 4, 5), None);
    }

    #[test]
    fn every_pair_of_a_branching_history_matches_the_sets() {
        // Dates never decrease from parent to child, with many ties.
        let history: &[(u32, u64, &[u32])] = &[
            (1, 1, &[]),
            (2, 1, &[1]),
            (3, 2, &[1]),
            (4, 2, &[2, 3]),
            (5, 2, &[2]),
            (6, 3, &[4]),
            (7, 3, &[5, 3]),
            (8, 3, &[6, 7]),
            (9, 4, &[5]),
            (10, 4, &[8, 9]),
            (11, 4, &[6]),
            (12, 9, &[]),
        ];
        for &(ours, ..) in history {
            for &(theirs, ..) in history {
                let expected = by_sets(history, ours, theirs);
                assert_eq!(
                    counted(history, ours, theirs),
                    Some(expected),
                    "{ours} {theirs}"
                );
            }
        }
    }
}
