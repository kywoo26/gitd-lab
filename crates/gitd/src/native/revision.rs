//! Name resolution shared by the revision, symbolic-ref and tree queries.

use std::io::ErrorKind;

use gix::{ObjectId, Repository};

use super::gitdir;

/// Reject ambiguous DWIM names and loose entries Git might diagnose.
pub(super) fn unambiguous(repo: &Repository, name: &str, selected: &str) -> Option<()> {
    for candidate in [
        name.to_owned(),
        format!("refs/{name}"),
        format!("refs/tags/{name}"),
        format!("refs/heads/{name}"),
        format!("refs/remotes/{name}"),
        format!("refs/remotes/{name}/HEAD"),
    ] {
        if candidate == selected {
            continue;
        }
        let common = repo.common_dir();
        let distinct_common = (common != repo.git_dir()).then_some(common);
        for dir in std::iter::once(repo.git_dir()).chain(distinct_common) {
            match dir.join(&candidate).symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                Err(err)
                    if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
                _ => return None,
            }
        }
        if candidate.starts_with("refs/")
            && repo.try_find_reference(candidate.as_str()).ok()?.is_some()
        {
            return None;
        }
    }
    Some(())
}

/// Accept a direct loose, packed or unborn branch.
pub(super) fn direct_branch<'a>(repo: &Repository, head: &'a str) -> Option<&'a str> {
    let branch = head.strip_prefix("ref: refs/heads/")?;
    let path = repo.common_dir().join(head.strip_prefix("ref: ")?);
    match path.symlink_metadata() {
        Ok(_) if oid(gitdir::trim_eol(&gitdir::read_regular(&path, 255)?)) => Some(branch),
        Err(err) if err.kind() == ErrorKind::NotFound => Some(branch),
        _ => None,
    }
}

pub(super) fn oid(hex: &str) -> bool {
    hex.len() == 40 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Resolve HEAD without peeling a tag or reading the object.
pub(super) fn head(repo: &Repository) -> Option<ObjectId> {
    unambiguous(repo, "HEAD", "HEAD")?;
    let mut head = repo.find_reference("HEAD").ok()?;
    head.follow_to_object().ok().map(gix::Id::detach)
}

pub(super) fn direct_head(repo: &Repository) -> Option<ObjectId> {
    unambiguous(repo, "HEAD", "HEAD")?;
    let head = gitdir::read_regular(&repo.git_dir().join("HEAD"), 255)?;
    let head = gitdir::trim_eol(&head);
    if oid(head) {
        return ObjectId::from_hex(head.as_bytes()).ok();
    }
    direct_branch(repo, head)?;
    let name = head.strip_prefix("ref: ")?;
    let tip = repo.find_reference(name).ok()?;
    (tip.name().as_bstr() == name).then_some(tip.try_id()?.detach())
}
