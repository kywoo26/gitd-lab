use std::collections::HashSet;

use gix::{ObjectId, Repository};

use super::super::objects::Objects;

/// Exact single tag, or (without tags) first exact ref in Git's name order.
/// For an abbreviated OID, prove that no ref is reachable from HEAD.
pub(super) fn label(repo: &Repository, id: ObjectId) -> Option<String> {
    let objects = Objects::new(repo)?;
    super::super::pack_index::check(repo)?;
    let commit = objects.commit(id)?;
    // What `header` does not look at, such as the author, is left to git too.
    commit.decode().ok()?;
    let refs = repo.references().ok()?;
    let mut other_tips = HashSet::new();
    let (mut exact, mut tag) = (None::<String>, None);
    for reference in refs.all().ok()? {
        let mut reference = reference.ok()?;
        let name = std::str::from_utf8(reference.name().as_bstr())
            .ok()?
            .strip_prefix("refs/")?
            .to_owned();
        let tip = reference.follow_to_object().ok()?;
        if let Some(name) = name.strip_prefix("tags/") {
            if tag.is_some() {
                return None;
            }
            let object = objects.find(tip.detach())?;
            match object.kind {
                gix::object::Kind::Commit if tip == id => (),
                gix::object::Kind::Tag => {
                    let object = object.try_into_tag().ok()?;
                    let decoded = object.decode().ok()?;
                    if decoded.name != name
                        || decoded.target() != id
                        || decoded.target_kind != gix::object::Kind::Commit
                    {
                        return None;
                    }
                }
                _ => return None,
            }
            tag = Some(name.to_owned());
        } else if name.starts_with("heads/") || name.starts_with("remotes/") {
            if tip == id {
                if exact.as_ref().is_none_or(|known| name < *known) {
                    exact = Some(name);
                }
            } else {
                if objects.stat(tip.detach())?.kind() != gix::object::Kind::Commit {
                    return None;
                }
                other_tips.insert(tip.detach());
            }
        } else {
            return None;
        }
    }
    if let Some(label) = tag.or(exact) {
        return Some(label);
    }
    if !other_tips.is_empty() {
        let shallow = repo.shallow_commits().ok()?;
        let (mut todo, mut seen) = (vec![id], HashSet::new());
        while let Some(current) = todo.pop() {
            if !seen.insert(current) {
                continue;
            }
            if seen.len() > 32_768 || other_tips.contains(&current) {
                return None;
            }
            if shallow
                .as_ref()
                .is_none_or(|ids| ids.binary_search(&current).is_err())
            {
                todo.extend(objects.commit(current)?.decode().ok()?.parents());
            }
        }
    }
    commit.id().shorten().ok().map(|prefix| prefix.to_string())
}
