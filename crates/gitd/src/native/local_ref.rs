//! Single-commit queries take HEAD, a plain local branch or a full ID.
//! Check the other spellings Git tries before accepting a name.
use std::io::ErrorKind;

use gix::{ObjectId, Repository};

use super::revision;

pub(super) fn resolve(repo: &Repository, name: Option<&str>) -> Option<ObjectId> {
    let Some(name) = name.filter(|name| *name != "HEAD") else {
        return super::head(repo);
    };
    if revision::oid(name) {
        // Git warns even when it prefers the object to a ref of the same name.
        revision::unambiguous(repo, name, "")?;
        return ObjectId::from_hex(name.as_bytes()).ok();
    }
    let branch = name.strip_prefix("refs/heads/").unwrap_or(name);
    let full = format!("refs/heads/{branch}");
    let common = repo.common_dir();
    // A branch argument also delegates when another spelling is a directory.
    revision::check_alternatives(repo, name, &full, |other| {
        revision::absent(&common.join(other)) && revision::absent(&repo.git_dir().join(other))
    })?;
    // gix accepts trailing bytes on loose refs. Only a direct, well-formed
    // id is needed here. A missing loose file may have a packed entry.
    match common.join(&full).symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= 41 => {
            let raw = std::fs::read(common.join(full)).ok()?;
            ObjectId::from_hex(raw.strip_suffix(b"\n").unwrap_or(&raw)).ok()
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let reference = repo.find_reference(full.as_str()).ok()?;
            (reference.name().as_bstr() == full.as_bytes()).then_some(())?;
            reference.try_id().map(gix::Id::detach)
        }
        _ => None,
    }
}
