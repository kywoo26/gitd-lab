use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::{BOTH, Walked};

// A date cannot rule out a hidden path from shared history back to a
// provisional exclusive commit. Each pending boundary must already be an
// ancestor of every exclusive, which would make such a path a cycle.
pub(super) fn verify<Id: Copy + Eq + Hash>(walked: &HashMap<Id, Walked<Id>>) -> Option<()> {
    let boundaries: Vec<_> = walked
        .iter()
        .filter(|(_, c)| c.passed != c.reached)
        .collect();
    if boundaries.is_empty() {
        return Some(());
    }
    (boundaries.len() <= 16).then_some(())?;
    let mut children: HashMap<_, Vec<_>> = HashMap::new();
    for (&id, c) in walked {
        for &parent in &c.parents {
            children.entry(parent).or_default().push(id);
        }
    }
    let exclusive = walked.values().filter(|c| c.reached != BOTH).count();
    for (&boundary, _) in boundaries {
        let mut seen = HashSet::new();
        let mut work = vec![boundary];
        while let Some(id) = work.pop() {
            if seen.insert(id) {
                work.extend(children.get(&id).into_iter().flatten().copied());
            }
        }
        (seen.iter().filter(|id| walked[id].reached != BOTH).count() == exclusive).then_some(())?;
    }
    Some(())
}
