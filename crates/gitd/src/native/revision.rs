//! Name resolution shared by the revision, symbolic-ref and tree queries.

use std::{io::ErrorKind, path::Path};

use gix::{ObjectId, Repository};

use super::gitdir;

/// Git's `ref_rev_parse_rules`, also used in reverse to shorten ref names.
pub(super) const REF_RULES: &[(&str, &str)] = &[
    ("", ""),
    ("refs/", ""),
    ("refs/tags/", ""),
    ("refs/heads/", ""),
    ("refs/remotes/", ""),
    ("refs/remotes/", "/HEAD"),
];

pub(super) fn candidates(name: &str) -> impl Iterator<Item = String> {
    REF_RULES
        .iter()
        .map(move |(prefix, suffix)| format!("{prefix}{name}{suffix}"))
}

pub(super) fn missing(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Require confirmed absence. A dangling symlink still counts as present.
pub(super) fn absent(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|error| missing(error.kind()))
}

/// A directory cannot itself be a loose ref, even if it holds other refs.
pub(super) fn absent_or_directory(path: &Path) -> bool {
    match path.symlink_metadata() {
        Ok(meta) => meta.is_dir(),
        Err(error) => missing(error.kind()),
    }
}

/// Reject ambiguous DWIM names and loose entries Git might diagnose.
pub(super) fn unambiguous(repo: &Repository, name: &str, selected: &str) -> Option<()> {
    let current = repo.git_dir();
    let common = repo.common_dir();
    check_alternatives(repo, name, selected, |other| {
        absent_or_directory(&current.join(other))
            && (common == current || absent_or_directory(&common.join(other)))
    })
}

/// Check the caller's loose paths first, then let gix find packed alternatives.
pub(super) fn check_alternatives(
    repo: &Repository,
    name: &str,
    selected: &str,
    loose_clear: impl Fn(&str) -> bool,
) -> Option<()> {
    for candidate in candidates(name) {
        if candidate == selected {
            continue;
        }
        if !loose_clear(&candidate) {
            return None;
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

#[cfg(test)]
mod tests {
    #[test]
    fn candidates_follow_git_lookup_order() {
        assert_eq!(
            super::candidates("team/topic").collect::<Vec<_>>(),
            [
                "team/topic",
                "refs/team/topic",
                "refs/tags/team/topic",
                "refs/heads/team/topic",
                "refs/remotes/team/topic",
                "refs/remotes/team/topic/HEAD",
            ]
        );
    }
}
