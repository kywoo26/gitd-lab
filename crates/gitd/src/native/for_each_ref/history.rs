//! Count the two sides of the tracking range. A loadable commit graph lets
//! the walk settle descendants before ancestors and stop at shared history.

use std::{
    cell::OnceCell,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
};

use gix::{
    ObjectId, Repository,
    commitgraph::{GENERATION_NUMBER_MAX, Graph},
    objs::Kind,
};

use super::{
    super::{commit_graph, pack_index},
    check_kind,
};

const LIMIT: usize = 4096;
// Unindexed commits do not have a trustworthy topological order. Bound
// provisional work separately, without charging indexed shared history.
const UNINDEXED_LIMIT: usize = 4 * LIMIT;
const BOTH: u8 = 3;

pub(super) struct History<'repo> {
    repo: &'repo Repository,
    graph: OnceCell<Result<Option<Graph>, ()>>,
    packs: OnceCell<Option<()>>,
}

impl<'repo> History<'repo> {
    pub(super) fn new(repo: &'repo Repository) -> Self {
        Self {
            repo,
            graph: OnceCell::new(),
            packs: OnceCell::new(),
        }
    }

    pub(super) fn counts(&self, ours: ObjectId, theirs: ObjectId) -> Option<(usize, usize)> {
        let graph = self
            .graph
            .get_or_init(|| commit_graph::load(self.repo))
            .as_ref()
            .ok()?
            .as_ref();
        if ours == theirs {
            self.parents(ours)?;
            return Some((0, 0));
        }
        let mut walk = Walk::default();
        walk.paint(graph, ours, 1)?;
        walk.paint(graph, theirs, 2)?;
        let mut settled = 0;
        while let Some(&(rank, _, id)) = walk.queue.peek() {
            if walk.exclusive_pending == 0 && (graph.is_none() || rank != u32::MAX) {
                break;
            }
            walk.queue.pop();
            let node = walk.nodes.get_mut(&id)?;
            let sides = node.sides;
            node.pending = false;
            if sides != BOTH {
                walk.exclusive_pending -= 1;
                if rank != u32::MAX {
                    settled += 1;
                    (settled <= LIMIT).then_some(())?;
                }
            }
            if node.parents.is_none() {
                node.parents = Some(self.parents(id)?);
            }
            for parent in node.parents.clone()? {
                walk.paint(graph, parent, sides)?;
            }
        }
        // Shared boundary commits still have to be readable. In particular
        // a symbolic upstream may resolve to a tree instead of a commit.
        for (&id, node) in &walk.nodes {
            if node.pending && node.parents.is_none() {
                self.parents(id)?;
            }
        }
        let count = |side| {
            walk.nodes
                .values()
                .filter(|node| node.sides == side)
                .count()
        };
        let (ahead, behind) = (count(1), count(2));
        (ahead + behind <= LIMIT).then_some(())?;
        if graph.is_none() {
            walk.verify_cut(ahead + behind)?;
        }
        Some((ahead, behind))
    }

    fn parents(&self, id: ObjectId) -> Option<Vec<ObjectId>> {
        (*self.packs.get_or_init(|| pack_index::check(self.repo)))?;
        let commit = self.repo.find_commit(id).ok()?;
        let commit = commit.decode().ok()?;
        check_kind(self.repo, commit.tree(), Kind::Tree)?;
        let parents: Vec<_> = commit.parents().collect();
        for &parent in &parents {
            check_kind(self.repo, parent, Kind::Commit)?;
        }
        Some(parents)
    }
}

#[derive(Default)]
struct Node {
    sides: u8,
    pending: bool,
    parents: Option<Vec<ObjectId>>,
}

#[derive(Default)]
struct Walk {
    nodes: HashMap<ObjectId, Node>,
    queue: BinaryHeap<(u32, Reverse<usize>, ObjectId)>,
    sequence: usize,
    exclusive_pending: usize,
    unindexed: usize,
}

impl Walk {
    fn paint(&mut self, graph: Option<&Graph>, id: ObjectId, sides: u8) -> Option<()> {
        let node = self.nodes.entry(id).or_default();
        if node.sides & sides == sides {
            return Some(());
        }
        if node.pending && node.sides != BOTH {
            self.exclusive_pending -= 1;
        }
        if !node.pending {
            let rank = graph
                .and_then(|g| g.commit_by_id(id))
                .map_or(u32::MAX, |c| c.generation());
            if rank == u32::MAX && node.sides == 0 {
                self.unindexed += 1;
                (self.unindexed <= UNINDEXED_LIMIT).then_some(())?;
            }
            if rank == 0 || rank == GENERATION_NUMBER_MAX {
                return None;
            }
            self.queue.push((rank, Reverse(self.sequence), id));
            self.sequence += 1;
            node.pending = true;
        }
        node.sides |= sides;
        self.exclusive_pending += usize::from(node.sides != BOTH);
        Some(())
    }

    // Without generation numbers a commit popped earlier may be an
    // ancestor of a pending shared commit. Prove that each unresolved
    // shared boundary can only lead away from all provisional exclusives:
    // every exclusive already reaches the boundary.
    fn verify_cut(&self, exclusive: usize) -> Option<()> {
        let boundaries: Vec<_> = self
            .nodes
            .iter()
            .filter(|(_, node)| node.pending)
            .map(|(&id, _)| id)
            .collect();
        if boundaries.is_empty() || exclusive == 0 {
            return Some(());
        }
        if boundaries.len() > 16 {
            return None;
        }
        let mut children: HashMap<ObjectId, Vec<ObjectId>> = HashMap::new();
        for (&id, node) in &self.nodes {
            for &parent in node.parents.as_deref().unwrap_or_default() {
                children.entry(parent).or_default().push(id);
            }
        }
        for boundary in boundaries {
            let mut seen = HashSet::new();
            let mut work = vec![boundary];
            while let Some(id) = work.pop() {
                if seen.insert(id) {
                    work.extend(children.get(&id).into_iter().flatten().copied());
                }
            }
            if seen
                .iter()
                .filter(|&id| self.nodes[id].sides != BOTH)
                .count()
                != exclusive
            {
                return None;
            }
        }
        Some(())
    }
}
