//! Commits reached through parent edges, read about as far as git reads them.
//!
//! What git has not read cannot change its answer or make it complain, so each
//! walk stops where git does or a little later, and never before.

mod ancestor;
mod commits;
mod range;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use gitd_proto::form::Rev;
use gix::{ObjectId, objs::Kind, odb::Header as _};

use super::{
    commit_graph,
    log::Commit,
    objects::{Objects, no_loose_replace_refs},
    revision::{Take, absent, resolve},
};
use commits::Commits;

/// How many commits one answer may read before the call is left to git, and
/// of how many more it may look up the kind.
const LIMIT: usize = 16_384;

pub(super) struct History<'repo> {
    objects: Objects<'repo>,
    graph: Option<gix::commitgraph::Graph>,
    /// Whether git walks by the generation numbers of the graph.
    numbered: bool,
}

/// Check the object itself, including the loose framing and its identity.
pub(super) fn checked_commit(objects: Objects<'_>, id: ObjectId) -> Option<gix::Commit<'_>> {
    let loose = super::loose_commit::open(objects.repo(), id).ok()?;
    let commit = objects.commit(id)?;
    if let Some(file) = loose {
        super::loose_commit::check(file, &commit.data)?;
    }
    let actual = gix::objs::compute_hash(id.kind(), gix::objs::Kind::Commit, &commit.data).ok()?;
    (actual == id).then_some(commit)
}

impl<'repo> History<'repo> {
    pub(super) fn new(objects: Objects<'repo>) -> Option<Self> {
        let repo = objects.repo();
        absent(&repo.shallow_file().ok()?).then_some(())?;
        no_loose_replace_refs(repo)?;
        let (graph, numbered) = commit_graph::load_numbered(repo).ok()?.unzip();
        super::pack_index::check(repo)?;
        Some(Self {
            objects,
            graph,
            numbered: numbered.unwrap_or(false),
        })
    }

    pub(super) fn endpoints(&self, [left, right]: &[Rev; 2]) -> Option<[ObjectId; 2]> {
        let end = |rev| resolve(self.objects.repo(), rev, Take::AnyRef);
        Some([end(left)?, end(right)?])
    }

    /// The commits only `right` reaches, in the order git shows them.
    /// `not_a_tree` tells the IDs git also meets elsewhere, as other objects.
    pub(super) fn range(
        &self,
        revs: &[Rev; 2],
        not_a_tree: impl Fn(&ObjectId) -> bool,
    ) -> Option<Vec<(ObjectId, Commit<ObjectId>)>> {
        let [left, right] = self.endpoints(revs)?;
        let (ids, mut known) =
            self.walk(not_a_tree, |commits| range::range(commits, left, right))?;
        ids.into_iter()
            .map(|id| Some((id, known.remove(&id)?)))
            .collect()
    }

    pub(super) fn is_ancestor(&self, revs: &[Rev; 2]) -> Option<bool> {
        let [ancestor, tip] = self.endpoints(revs)?;
        let generation = |id: &ObjectId| match &self.graph {
            Some(graph) => commit_graph::generation(self.objects.repo(), graph, id),
            None => Some(u64::MAX),
        };
        let (found, known) = self.walk(
            |_| false,
            |commits| {
                if self.numbered {
                    ancestor::by_generation(commits, ancestor, tip, generation)
                } else {
                    ancestor::by_date(commits, ancestor, tip)
                }
            },
        )?;
        // An older layer can still have numbers, and git puts them before dates.
        let by_date = || known.keys().all(|id| generation(id) == Some(u64::MAX));
        (self.numbered || by_date()).then_some(found)
    }

    /// What `walk` finds, and the commits it has read.
    ///
    /// `None` also for a history whose dates or IDs git may take another way
    /// than `walk`: a commit read is older than a parent read, a parent that
    /// was not read is not a commit, or the tree of a commit read is one or is
    /// `not_a_tree`. Git knows these IDs and complains when it meets one as
    /// another kind of object, in a commit or a ref.
    fn walk<T>(
        &self,
        not_a_tree: impl Fn(&ObjectId) -> bool,
        walk: impl FnOnce(&mut Commits<'_, ObjectId>) -> Option<T>,
    ) -> Option<(T, HashMap<ObjectId, Commit<ObjectId>>)> {
        let mut trees = Vec::new();
        let mut read = |id: &ObjectId| {
            let (tree, commit) = self.commit(*id)?;
            trees.push(tree);
            Some(commit)
        };
        let mut commits = Commits::new(LIMIT, &mut read);
        let found = walk(&mut commits)?;
        let known = commits.known;
        let odb = &self.objects.repo().objects;
        let mut unread = HashSet::new();
        for commit in known.values() {
            for parent in &commit.parents {
                match known.get(parent) {
                    Some(parent) => (parent.date <= commit.date).then_some(())?,
                    None if unread.insert(*parent) => {
                        (unread.len() <= LIMIT).then_some(())?;
                        (odb.try_header(parent).ok()??.kind() == Kind::Commit).then_some(())?;
                    }
                    None => {}
                }
            }
        }
        let bad = |id| known.contains_key(id) || unread.contains(id) || not_a_tree(id);
        (!trees.iter().any(bad)).then_some((found, known))
    }

    /// The tree and the rest of a commit, if the commit-graph agrees.
    fn commit(&self, id: ObjectId) -> Option<(ObjectId, Commit<ObjectId>)> {
        let object = checked_commit(self.objects, id)?;
        let commit = super::log::parse(&object.data)?;
        if let Some(graph) = &self.graph
            && let Some(record) = graph.commit_by_id(id)
            && commit_graph::walk_record(graph, record)? != commit
        {
            return None;
        }
        Some((object.tree_id().ok()?.detach(), commit))
    }
}
