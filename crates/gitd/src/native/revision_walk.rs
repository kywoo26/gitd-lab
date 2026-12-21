//! Reachability over the parent edges of commits.

use std::{collections::HashMap, io::ErrorKind, path::Path};

use gix::{ObjectId, Repository};

use super::{
    commit_graph,
    log::{Commit, walk},
};

pub(super) struct History<'repo> {
    repo: &'repo Repository,
    graph: Option<gix::commitgraph::Graph>,
}

/// Check the object itself, including the loose framing and its identity.
pub(super) fn checked_commit(repo: &Repository, id: ObjectId) -> Option<gix::Commit<'_>> {
    let loose = super::loose_commit::open(repo, id).ok()?;
    let commit = repo.find_commit(id).ok()?;
    if let Some(file) = loose {
        super::loose_commit::check(file, &commit.data)?;
    }
    let actual = gix::objs::compute_hash(id.kind(), gix::objs::Kind::Commit, &commit.data).ok()?;
    (actual == id).then_some(commit)
}

impl<'repo> History<'repo> {
    pub(super) fn new(repo: &'repo Repository) -> Option<Self> {
        if !absent(&repo.shallow_file().ok()?)
            || !absent(&repo.common_dir().join("info/grafts"))
            || !no_loose_replace_refs(repo)?
            || repo
                .references()
                .ok()?
                .prefixed("refs/replace/")
                .ok()?
                .next()
                .is_some()
        {
            return None;
        }
        let graph = commit_graph::load(repo).ok()?;
        super::pack_index::check(repo)?;
        Some(Self { repo, graph })
    }

    pub(super) fn endpoints(&self, [left, right]: &[String; 2]) -> Option<[ObjectId; 2]> {
        Some([resolve(self.repo, left)?, resolve(self.repo, right)?])
    }

    fn commit(&self, id: ObjectId) -> Option<Commit<ObjectId>> {
        super::log::parse(&checked_commit(self.repo, id)?.data)
    }

    /// Validate both sides before relying on set subtraction. Without
    /// clock skew an excluded commit can only queue other excluded commits,
    /// which cannot change the order of the included commits.
    pub(super) fn ordered_range(
        &self,
        range: &[String; 2],
        count: usize,
    ) -> Option<Vec<(ObjectId, Commit<ObjectId>)>> {
        let [left, right] = self.endpoints(range)?;
        let mut excluded = self.walk(left);
        while let Some(entry) = excluded.next_commit() {
            let (id, commit) = entry.ok()?;
            self.check_graph_record(id, &commit)?;
        }
        let mut included = self.walk(right);
        included.seen = excluded.seen;
        let mut commits = HashMap::new();
        while let Some(entry) = included.next_commit() {
            let (id, commit) = entry.ok()?;
            self.check_graph_record(id, &commit)?;
            commits.insert(id, commit);
        }
        if !commits.contains_key(&right) {
            return Some(Vec::new());
        }
        let ids = walk(right, count, |id| {
            let mut commit = commits.get(id)?.clone();
            commit.parents.retain(|parent| commits.contains_key(parent));
            Some(commit)
        })?;
        ids.into_iter()
            .map(|id| Some((id, commits.remove(&id)?)))
            .collect()
    }

    fn check_graph_record(&self, id: ObjectId, commit: &Commit<ObjectId>) -> Option<()> {
        if let Some(graph) = &self.graph
            && let Some(record) = graph.commit_by_id(id)
            && commit_graph::walk_record(graph, record)? != *commit
        {
            return None;
        }
        Some(())
    }

    pub(super) fn walk(&self, tip: ObjectId) -> Walk<'_> {
        Walk {
            history: self,
            pending: vec![(tip, u64::MAX)],
            seen: HashMap::new(),
        }
    }
}

pub(super) struct Walk<'repo> {
    history: &'repo History<'repo>,
    pending: Vec<(ObjectId, u64)>,
    seen: HashMap<ObjectId, u64>,
}

impl Walk<'_> {
    /// Walk another tip while pruning all commits visited in the prior walk.
    pub(super) fn start(&mut self, tip: ObjectId) {
        self.pending.push((tip, u64::MAX));
    }

    fn next_commit(&mut self) -> Option<Result<(ObjectId, Commit<ObjectId>), ()>> {
        while let Some((id, child_date)) = self.pending.pop() {
            // Git's date-ordered range walk can stop marking excluded history
            // early. With clock skew the count can differ from a set difference.
            if let Some(&date) = self.seen.get(&id) {
                if date > child_date {
                    return Some(Err(()));
                }
                continue;
            }
            let Some(commit) = self
                .history
                .commit(id)
                .filter(|commit| commit.date <= child_date)
            else {
                return Some(Err(()));
            };
            self.pending.extend(
                commit
                    .parents
                    .iter()
                    .copied()
                    .rev()
                    .map(|parent| (parent, commit.date)),
            );
            self.seen.insert(id, commit.date);
            return Some(Ok((id, commit)));
        }
        None
    }
}

impl Iterator for Walk<'_> {
    type Item = Result<ObjectId, ()>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_commit().map(|result| result.map(|(id, _)| id))
    }
}

fn resolve(repo: &Repository, name: &str) -> Option<ObjectId> {
    if name == "HEAD" {
        return super::head(repo);
    }
    // Git tries the spelling as written first, including files like ORIG_HEAD.
    // Outside refs/ those can have command-specific semantics.
    if !name.starts_with("refs/")
        && (!absent(&repo.git_dir().join(name)) || !absent(&repo.common_dir().join(name)))
    {
        return None;
    }
    let mut found = None;
    for candidate in [
        name.to_owned(),
        format!("refs/{name}"),
        format!("refs/tags/{name}"),
        format!("refs/heads/{name}"),
        format!("refs/remotes/{name}"),
        format!("refs/remotes/{name}/HEAD"),
    ] {
        if candidate.starts_with("refs/")
            && let Some(reference) = repo.try_find_reference(candidate.as_str()).ok()?
            && reference.name().as_bstr() == candidate.as_bytes()
        {
            if found.is_some() {
                return None;
            }
            found = Some(reference.try_id()?.detach());
        }
    }
    if name.len() == 40 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return found
            .is_none()
            .then(|| ObjectId::from_hex(name.as_bytes()).ok())?;
    }
    found
}

pub(super) fn no_loose_replace_refs(repo: &Repository) -> Option<bool> {
    // gix's ref iterator can skip symlinks and invalid loose names
    // that Git follows or diagnoses.
    let loose = repo.common_dir().join("refs/replace");
    Some(absent(&loose) || loose.read_dir().ok()?.next().is_none())
}

pub(super) fn absent(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|error| matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory))
}
