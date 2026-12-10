//! Count the two sides of the tracking range. A verified commit graph lets
//! the walk settle descendants before ancestors and stop at shared history.

use std::{
    cell::OnceCell,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
    convert::Infallible,
    io::ErrorKind,
    path::Path,
};

use gix::{
    ObjectId, Repository,
    commitgraph::{File, GENERATION_NUMBER_MAX, Graph},
    objs::Kind,
};

use super::check_kind;

const LIMIT: usize = 4096;
// Unindexed commits do not have a trustworthy topological order. Bound
// provisional work separately, without charging indexed shared history.
const UNINDEXED_LIMIT: usize = 4 * LIMIT;
const BOTH: u8 = 3;

pub(super) struct History<'repo> {
    repo: &'repo Repository,
    graph: OnceCell<Result<Option<Graph>, ()>>,
}

impl<'repo> History<'repo> {
    pub(super) fn new(repo: &'repo Repository) -> Self {
        Self {
            repo,
            graph: OnceCell::new(),
        }
    }

    pub(super) fn counts(&self, ours: ObjectId, theirs: ObjectId) -> Option<(usize, usize)> {
        let graph = self
            .graph
            .get_or_init(|| self.load_graph())
            .as_ref()
            .ok()?
            .as_ref();
        if ours == theirs {
            self.parents(graph, ours)?;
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
                node.parents = Some(self.parents(graph, id)?);
            }
            for parent in node.parents.clone()? {
                walk.paint(graph, parent, sides)?;
            }
        }
        // Shared boundary commits still have to be readable. In particular
        // a symbolic upstream may resolve to a tree instead of a commit.
        for (&id, node) in &walk.nodes {
            if node.pending && node.parents.is_none() {
                self.parents(graph, id)?;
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

    fn parents(&self, graph: Option<&Graph>, id: ObjectId) -> Option<Vec<ObjectId>> {
        let commit = self.repo.find_commit(id).ok()?;
        let commit = commit.decode().ok()?;
        check_kind(self.repo, commit.tree(), Kind::Tree)?;
        let parents: Vec<_> = commit.parents().collect();
        for &parent in &parents {
            check_kind(self.repo, parent, Kind::Commit)?;
        }
        if let Some(record) = graph.and_then(|g| g.commit_by_id(id)) {
            let graph = graph?;
            let cached: Vec<_> = record
                .iter_parents()
                .map(|pos| Some(graph.id_at(pos.ok()?).to_owned()))
                .collect::<Option<_>>()?;
            if cached != parents
                || record.root_tree_id() != commit.tree().as_ref()
                || record.committer_timestamp()
                    != u64::try_from(commit.committer().ok()?.time().ok()?.seconds).ok()?
            {
                return None;
            }
        }
        Some(parents)
    }

    fn load_graph(&self) -> Result<Option<Graph>, ()> {
        if !self
            .repo
            .config_snapshot()
            .boolean("core.commitGraph")
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let info = self.repo.common_dir().join("objects/info");
        let single = info.join("commit-graph");
        let files = match single.symlink_metadata() {
            Ok(_) => vec![File::at(single).map_err(|_| ())?],
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let files = chain(&info.join("commit-graphs")).ok_or(())?;
                if files.is_empty() {
                    return Ok(None);
                }
                files
            }
            Err(_) => return Err(()),
        };
        let graph = Graph::new(files).map_err(|_| ())?;
        if graph.object_hash() != self.repo.object_hash() {
            return Err(());
        }
        let verified = graph
            .verify_integrity(|_| Ok::<_, Infallible>(()))
            .map_err(|_| ())?;
        verified.longest_path_length.ok_or(())?;
        Ok(Some(graph))
    }
}

fn chain(dir: &Path) -> Option<Vec<File>> {
    let bytes = match std::fs::read(dir.join("commit-graph-chain")) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let hashes = bytes.strip_suffix(b"\n")?.split(|&b| b == b'\n');
    let mut files = Vec::new();
    for hash in hashes {
        if files.len() == 256 || hash.len() != 40 {
            return None;
        }
        let id = ObjectId::from_hex(hash).ok()?;
        if id.to_string().as_bytes() != hash {
            return None;
        }
        let file = File::at(dir.join(format!("graph-{id}.graph"))).ok()?;
        (file.checksum() == id).then_some(())?;
        files.push(file);
    }
    Some(files)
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
