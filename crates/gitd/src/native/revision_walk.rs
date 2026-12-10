//! Reachability over the parent edges of commits.

use std::{collections::HashMap, io::ErrorKind, path::Path};

use gix::{ObjectId, Repository};

pub(super) struct History<'repo>(&'repo Repository);

impl<'repo> History<'repo> {
    pub(super) fn new(repo: &'repo Repository) -> Option<Self> {
        if !absent(&repo.shallow_file().ok()?)
            || !absent(&repo.common_dir().join("info/grafts"))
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
        super::commit_graph::load(repo).ok()?;
        super::pack_index::check(repo)?;
        Some(Self(repo))
    }

    pub(super) fn endpoints(&self, [left, right]: &[String; 2]) -> Option<[ObjectId; 2]> {
        let commit = |name: &str| {
            let id = resolve(self.0, name)?;
            self.commit(id)?;
            Some(id)
        };
        Some([commit(left)?, commit(right)?])
    }

    fn commit(&self, id: ObjectId) -> Option<super::log::Commit<ObjectId>> {
        super::log::parse(&self.0.find_commit(id).ok()?.data)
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
}

impl Iterator for Walk<'_> {
    type Item = Result<ObjectId, ()>;

    fn next(&mut self) -> Option<Self::Item> {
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
            self.seen.insert(id, commit.date);
            self.pending.extend(
                commit
                    .parents
                    .into_iter()
                    .rev()
                    .map(|parent| (parent, commit.date)),
            );
            return Some(Ok(id));
        }
        None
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

pub(super) fn absent(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|error| matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory))
}
