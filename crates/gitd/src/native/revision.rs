//! Name resolution shared by every query that takes a revision.
//!
//! `resolve` is the one way from a `Rev` to an object ID. Where callers still
//! differ, they say so with `Take`.

use std::{io::ErrorKind, path::Path};

use gitd_proto::form::Rev;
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

fn missing(kind: ErrorKind) -> bool {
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

/// Whether a name is `clear` in both directories Git may look it up in.
fn loose_clear(repo: &Repository, name: &str, clear: fn(&Path) -> bool) -> bool {
    let (current, common) = (repo.git_dir(), repo.common_dir());
    clear(&current.join(name)) && (common == current || clear(&common.join(name)))
}

/// Reject ambiguous DWIM names and loose entries Git might diagnose.
pub(super) fn unambiguous(repo: &Repository, name: &str, selected: &str) -> Option<()> {
    for candidate in candidates(name) {
        if candidate == selected {
            continue;
        }
        if !loose_clear(repo, &candidate, absent_or_directory) {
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

/// What a caller takes so far. Whatever else `rev` might name is left to git.
/// These are the differences #234 found and kept, and #246 is to remove them.
///
/// An ID is its own answer, so no variant takes one that a ref has as a name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Take {
    /// `rev-parse` and `diff`: as `Branch`, but HEAD must hold an ID or name a
    /// branch that does, with no other symbolic ref in between.
    Direct,
    /// HEAD, wherever it leads. A name is only that of a local branch, whose
    /// loose file is as git writes it, and nothing else on disk may have the
    /// name, not even a directory. A directory does not matter to an ID.
    Branch,
    /// The ends of a range. HEAD is as for `Branch`. A name is that of the one
    /// ref gix finds, of any kind, if it holds an ID. For a name and an ID,
    /// only the path outside `refs/` is looked for on disk, where a directory
    /// counts too, so a symbolic link that gix does not follow goes unnoticed
    /// (#253).
    AnyRef,
}

/// The object `rev` names, not peeled and not read. `None` where git might
/// find another one, warn or fail.
pub(super) fn resolve(repo: &Repository, rev: &Rev, take: Take) -> Option<ObjectId> {
    let (name, id) = match rev {
        Rev::Head if take == Take::Direct => return direct_head(repo),
        Rev::Head => return head(repo),
        Rev::Id(hex) => (hex, Some(ObjectId::from_hex(hex.as_bytes()).ok()?)),
        Rev::Name(name) => (name, None),
    };
    let strict = take != Take::AnyRef;
    let selected = rev.branch().filter(|_| strict);
    let clear = if strict && id.is_some() {
        absent_or_directory
    } else {
        absent
    };
    // Git warns of a ref named like an ID, even though it takes the ID.
    let mut found = id;
    for candidate in candidates(name) {
        if selected.as_ref() == Some(&candidate) {
            found = Some(branch(repo, &candidate)?);
            continue;
        }
        let is_ref = candidate.starts_with("refs/");
        // Outside refs/ are files like ORIG_HEAD, which commands may read in
        // their own ways.
        if (strict || !is_ref) && !loose_clear(repo, &candidate, clear) {
            return None;
        }
        if is_ref && let Some(reference) = repo.try_find_reference(candidate.as_str()).ok()? {
            if strict {
                return None;
            }
            // gix also tries longer names.
            if reference.name().as_bstr() == candidate.as_bytes() {
                found.is_none().then_some(())?;
                found = Some(reference.try_id()?.detach());
            }
        }
    }
    found
}

/// gix accepts trailing bytes on loose refs. Only a direct, well-formed ID is
/// taken here. A missing loose file may have a packed entry.
fn branch(repo: &Repository, full: &str) -> Option<ObjectId> {
    let path = repo.common_dir().join(full);
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= 41 => {
            let raw = std::fs::read(path).ok()?;
            ObjectId::from_hex(raw.strip_suffix(b"\n").unwrap_or(&raw)).ok()
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let reference = repo.find_reference(full).ok()?;
            (reference.name().as_bstr() == full.as_bytes()).then_some(())?;
            reference.try_id().map(gix::Id::detach)
        }
        _ => None,
    }
}

fn head(repo: &Repository) -> Option<ObjectId> {
    unambiguous(repo, "HEAD", "HEAD")?;
    let mut head = repo.find_reference("HEAD").ok()?;
    head.follow_to_object().ok().map(gix::Id::detach)
}

fn direct_head(repo: &Repository) -> Option<ObjectId> {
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
