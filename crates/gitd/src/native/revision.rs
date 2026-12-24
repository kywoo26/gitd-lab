//! Name resolution shared by every query that takes a revision.
//!
//! `resolve` is the one way from a `Rev` to an object ID. It reads the refs
//! itself, as git's files backend does. gix passes over what git follows or
//! warns of: a symbolic link to a ref, or text right after an ID.

use std::io::ErrorKind::{self, NotADirectory, NotFound};
use std::path::Path;

use gitd_proto::form::Rev;
use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::refs::FullNameRef;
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
    matches!(kind, NotFound | NotADirectory)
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

/// Whether no ref but `selected` has this name, and git warns of none.
pub(super) fn unambiguous(repo: &Repository, name: &str, selected: Option<&str>) -> Option<()> {
    candidates(name)
        .filter(|candidate| Some(candidate.as_str()) != selected)
        .all(|other| matches!(find(repo, other.as_str().into()), Some(Found::Nothing)))
        .then_some(())
}

/// Accept a direct loose, packed or unborn branch.
pub(super) fn direct_branch<'a>(repo: &Repository, head: &'a str) -> Option<&'a str> {
    let branch = head.strip_prefix("ref: refs/heads/")?;
    let path = repo.common_dir().join(head.strip_prefix("ref: ")?);
    match path.symlink_metadata() {
        Ok(meta) if oid(gitdir::trim_eol(&gitdir::read_known(&path, &meta, 255)?)) => Some(branch),
        Err(err) if err.kind() == NotFound => Some(branch),
        _ => None,
    }
}

pub(super) fn oid(hex: &str) -> bool {
    hex.len() == 40 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The object `rev` names, not peeled and not read. `None` unless one ref has
/// the name, or for a full ID no ref, and git warns of none.
pub(super) fn resolve(repo: &Repository, rev: &Rev) -> Option<ObjectId> {
    let mut only = match rev {
        Rev::Id(hex) => Some(ObjectId::from_hex(hex.as_bytes()).ok()?),
        Rev::Head | Rev::Name(_) => None,
    };
    for candidate in candidates(rev.as_str()) {
        match find(repo, candidate.as_str().into())? {
            Found::Nothing => {}
            Found::Object(id) => only.replace(id).is_none().then_some(())?,
            Found::Symbolic(_) => return None,
        }
    }
    only
}

pub(super) enum Found {
    Nothing,
    Object(ObjectId),
    Symbolic(BString),
}

/// The object that the ref of this full name leads to. `None` where git warns
/// or this does not look, `Symbolic` where git stops following.
fn find(repo: &Repository, full: &BStr) -> Option<Found> {
    let mut found = read(repo, full)?;
    // Git's SYMREF_MAXDEPTH, which includes the direct ref at the end.
    for _ in 1..5 {
        let Found::Symbolic(next) = &found else { break };
        found = read(repo, next.as_ref())?;
        // Git warns of a symbolic ref to nothing.
        (!matches!(found, Found::Nothing)).then_some(())?;
    }
    Some(found)
}

/// What git's `files_read_raw_ref` and `parse_loose_ref_contents` read.
pub(super) fn read(repo: &Repository, full: &BStr) -> Option<Found> {
    let path = directory(repo, full).join(gix::path::from_bstr(full).ok()?);
    let mut meta = match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => return packed(repo, full),
        Err(error) if error.kind() == NotFound => return packed(repo, full),
        Err(error) if error.kind() == NotADirectory => return Some(Found::Nothing),
        meta => meta.ok()?,
    };
    if meta.is_symlink() {
        // Git reads a link to refs/ as a symbolic ref, even if it leads nowhere.
        let target = gix::path::into_bstr(path.read_link().ok()?).ok()?;
        let target = gix::path::to_unix_separators_on_windows(target);
        (!target.starts_with(b"refs/")).then_some(())?;
        meta = path.metadata().ok()?;
        // Not looked up as a packed ref, unlike in place of a directory.
        if meta.is_dir() {
            return Some(Found::Nothing);
        }
    }
    // Outside refs/ are files like ORIG_HEAD, which commands may read in
    // their own ways.
    (full == "HEAD" || full.starts_with(b"refs/")).then_some(())?;
    meta.is_file().then_some(())?;
    let raw = std::fs::read(path).ok()?;
    if let Some(next) = raw.strip_prefix(b"ref:") {
        let next = next.trim_with(|c| " \t\n\r".contains(c)).as_bstr();
        let valid = next.starts_with(b"refs/") && <&FullNameRef>::try_from(next).is_ok();
        return valid.then(|| Found::Symbolic(next.to_owned()));
    }
    let (hex, rest) = raw.split_at_checked(40)?;
    let ended = rest.first().is_none_or(|next| b" \t\n\r\0".contains(next));
    ended.then_some(())?;
    ObjectId::from_hex(hex).ok().map(Found::Object)
}

/// `files_ref_path`: each worktree has its own refs of some names, and of
/// those in capitals outside `refs/`.
fn directory<'repo>(repo: &'repo Repository, full: &BStr) -> &'repo Path {
    let root = |byte: &u8| byte.is_ascii_uppercase() || b"-_".contains(byte);
    if private_ref(full) || full.iter().all(root) {
        repo.git_dir()
    } else {
        repo.common_dir()
    }
}

/// `is_per_worktree_ref`
pub(super) fn private_ref(full: &[u8]) -> bool {
    [&b"refs/bisect/"[..], b"refs/rewritten/", b"refs/worktree/"]
        .iter()
        .any(|prefix| full.starts_with(prefix))
}

fn packed(repo: &Repository, full: &BStr) -> Option<Found> {
    if !full.starts_with(b"refs/") {
        return Some(Found::Nothing);
    }
    let Some(refs) = repo.refs.cached_packed_buffer().ok()? else {
        return Some(Found::Nothing);
    };
    // Unlike a lookup by name, this gives a ref of a worktree as well.
    let first = refs.iter_prefixed(full.to_owned()).ok()?.next();
    Some(match first.transpose().ok()? {
        Some(packed) if packed.name.as_bstr() == full => Found::Object(packed.target()),
        _ => Found::Nothing,
    })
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
