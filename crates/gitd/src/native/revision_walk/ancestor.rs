//! The two walks behind `merge-base --is-ancestor`. Both find out what a set
//! difference would, whatever the dates; they differ in what they read.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::hash::Hash;

use super::commits::Commits;

/// Git's walk with generation numbers (`can_all_from_reach_with_flag`): depth
/// first, first parent first, and not below the lower of the two generations.
pub(super) fn by_generation<Id: Copy + Eq + Hash>(
    commits: &mut Commits<'_, Id>,
    ancestor: Id,
    tip: Id,
    generation: impl Fn(&Id) -> Option<u64>,
) -> Option<bool> {
    commits.get(ancestor)?;
    let lowest = generation(&ancestor)?.min(generation(&tip)?);
    let mut seen = HashSet::new();
    let mut pending = vec![tip];
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let commit = commits.get(id)?;
        if id == ancestor {
            return Some(true);
        }
        if generation(&id)? >= lowest {
            pending.extend(commit.parents.iter().rev());
        }
    }
    Some(false)
}

const ANCESTOR: u8 = 1;
const TIP: u8 = 2;
const BOTH: u8 = ANCESTOR | TIP;
/// Below a commit that both sides reach.
const STALE: u8 = 4;

/// Git's walk without such numbers (`paint_down_to_common`): newest first,
/// until only stale commits are left. None of those leads back to `ancestor`,
/// since `ancestor` leads to them.
///
/// Versions of git differ in the order among equal dates, and so in how many
/// commits of the last date they read. This walk takes all of that date.
pub(super) fn by_date<Id: Copy + Eq + Hash + Ord>(
    commits: &mut Commits<'_, Id>,
    ancestor: Id,
    tip: Id,
) -> Option<bool> {
    let mut painted: HashMap<Id, u8> = HashMap::new();
    let mut fresh = HashSet::new();
    let mut queue = BinaryHeap::new();
    let mut queued = 0_u64;
    let mut pending = vec![(ancestor, ANCESTOR), (tip, TIP)];
    let mut last = 0;
    loop {
        for (id, paint) in pending.drain(..) {
            let known = painted.entry(id).or_default();
            if *known | paint == *known {
                continue;
            }
            *known |= paint;
            if *known & STALE == 0 {
                fresh.insert(id);
            } else {
                fresh.remove(&id);
            }
            queued += 1;
            queue.push((commits.get(id)?.date, Reverse(queued), id));
        }
        match queue.pop() {
            Some((date, _, id)) if !fresh.is_empty() || date == last => {
                fresh.remove(&id);
                last = date;
                let stale = if painted[&id] == BOTH { STALE } else { 0 };
                let paint = painted[&id] | stale;
                let parents = &commits.get(id)?.parents;
                pending.extend(parents.iter().map(|&parent| (parent, paint)));
            }
            _ => return Some(painted[&ancestor] & TIP != 0),
        }
    }
}
