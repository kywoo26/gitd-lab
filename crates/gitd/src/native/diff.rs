//! Name-only and name-status diffs across the tree, index and worktree.
//!
//! 1. arguments: the legacy index-to-worktree form or a one-tree comparison.
//! 2. repository: settings that change the list (`supported`), and a state
//!    in which gix compares the index with the work tree as `git diff` does
//!    (`status::unstaged`).
//! 3. output: a letter and a path per file that differs, each ended by a
//!    NUL, in the order of the index (`diff.c`, `diff_flush_raw`).

use std::collections::BTreeMap;
use std::path::Path;

use gitd_proto::{
    form::{DiffNames, DiffOutput, DiffTarget},
    request::Request,
};
use gix::bstr::BString;

use super::status::{collect, staged};

/// Between the index and the work tree a file is modified (`M`), deleted
/// (`D`) or of another type (`T`), which the filter drops. Nothing is added
/// or renamed there: that takes an intent-to-add entry, which is git's.
pub(super) fn answer(
    repo: &gix::Repository,
    request: &gitd_proto::request::Request,
) -> Option<Vec<u8>> {
    let config = repo.config_snapshot();
    supported(&config).then_some(())?;
    let mut out = Vec::new();
    for (path, letter) in super::status::unstaged(repo, request)? {
        if matches!(letter, b'M' | b'D') {
            out.extend_from_slice(&[letter, 0]);
            out.extend_from_slice(&path);
            out.push(0);
        }
    }
    Some(out)
}

/// Not with:
///
/// - `diff.orderFile`, which orders the list, and without which git dies
///   if it is named;
/// - `diff.relative`, which leaves out what is not below the caller's
///   directory;
/// - what `status::worktree_supported` lists.
fn supported(config: &gix::config::Snapshot<'_>) -> bool {
    let ordered = config.string("diff.orderFile").is_some();
    let relative = config.boolean("diff.relative").unwrap_or(false);
    !ordered && !relative && super::status::worktree_supported(config)
}

/// Compare one commit's tree with the index or with its tracked worktree
/// paths. An untracked file does not replace a deleted index entry.
pub(super) fn names(
    form: &DiffNames,
    repo: &gix::Repository,
    cwd: &Path,
    request: &Request,
) -> Option<Vec<u8>> {
    let config = repo.config_snapshot();
    let compare_worktree = form.target == DiffTarget::Worktree;
    if !supported(&config)
        || config.string("diff.ignoreSubmodules").is_some()
        || config.string("core.maxTreeDepth").is_some()
        || config.boolean("core.fsmonitor") == Some(true)
        || compare_worktree && config.boolean("diff.autoRefreshIndex") == Some(false)
        || !form.separator && !super::revision_walk::absent(&cwd.join(&form.base))
    {
        return None;
    }
    super::revision_walk::History::new(repo)?;
    let base = if form.base == "HEAD" {
        super::revision::direct_head(repo)?
    } else {
        super::local_ref::resolve(repo, Some(&form.base))?
    };
    let commit = if super::revision::oid(&form.base) {
        super::revision_walk::checked_commit(repo, base)?
    } else {
        repo.find_commit(base).ok()?
    };
    let tree = commit.tree_id().ok()?.detach();
    // Git's parse_commit_buffer registers the tree before parsing parents.
    // It rejects that ID as a parent without opening the parent objects.
    if super::log::parse(&commit.data)?.parents.contains(&tree) {
        return None;
    }
    let index = super::ls_files::index::read(repo)?;
    collect::plain(&index).then_some(())?;
    let staged = staged::staged(repo, &tree, &index, None)?;
    let mut paths: BTreeMap<BString, u8> = staged
        .into_iter()
        .map(|(path, entry)| {
            let letter = match (entry.head, entry.index) {
                (None, _) => b'A',
                (_, None) => b'D',
                (Some((old, _)), Some((new, _))) => collect::change(old, new),
            };
            (path, letter)
        })
        .collect();
    if compare_worktree {
        for (path, letter) in
            collect::unstaged_index(repo, &index, super::status::refreshes(request))?
        {
            // Git opens the old blob when ruling out a stat-only change.
            if letter == b'M' && !paths.contains_key(&path) {
                repo.find_blob(index.entry_by_path(path.as_ref())?.id)
                    .ok()?;
            }
            match (paths.get(&path), letter) {
                (Some(b'A'), b'D') => {
                    paths.remove(&path);
                }
                (Some(b'A'), _) => {}
                (None, _) | (_, b'D') => {
                    paths.insert(path, letter);
                }
                // An edit over a staged change may restore the base. The
                // worktree comparison only knows whether it equals the index.
                _ => return None,
            }
        }
    }
    let added = paths.values().any(|&letter| letter == b'A');
    let deleted = paths.values().any(|&letter| letter == b'D');
    let copies = config
        .string("diff.renames")
        .is_some_and(|value| value == "copy" || value == "copies");
    let renames = !form.no_renames && config.boolean("diff.renames") != Some(false);
    if renames && added && (deleted || copies && paths.len() > 1) {
        return None;
    }

    let mut out = Vec::new();
    let quote_high = config.boolean("core.quotePath").unwrap_or(true);
    for (path, letter) in paths {
        if form.output == DiffOutput::NameStatus {
            out.extend([letter, if form.nul { 0 } else { b'\t' }]);
        }
        if form.nul {
            out.extend_from_slice(&path);
            out.push(0);
        } else {
            super::quote::c_style(&path, quote_high, &mut out);
            out.push(b'\n');
        }
    }
    Some(out)
}
