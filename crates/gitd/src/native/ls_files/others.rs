//! Standard excludes and an unfolded directory walk for ls-files --others.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use gix::bstr::{BStr, ByteSlice as _};
use gix::dir::entry::{Kind, Status};
use gix::dir::walk::{EmissionMode, delegate::Collect};
use gix::index::entry::Flags;

use crate::native::quote::end_record;
use crate::native::status::{rules, unmonitored, untracked, worktree_supported};

pub(in crate::native) fn answer(nul: bool, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    let config = repo.config_snapshot();
    if repo.workdir()? != cwd || !unmonitored(&config) || !worktree_supported(&config) {
        return None;
    }
    rules::standard_excludes_quiet(repo)?;
    untracked::git_dir_unlisted(repo)?;
    let index = super::index::read(repo)?;
    index.verify_entries().ok()?;
    if index.entries().iter().any(|entry| {
        entry
            .flags
            .intersects(Flags::SKIP_WORKTREE | Flags::ASSUME_VALID)
    }) {
        return None;
    }
    let tracked = index.entries().iter().map(|entry| entry.path(&index));
    // ls-files does not use the index copy of a missing ignore file.
    for path in tracked
        .clone()
        .filter(|path| path.rsplit(|&b| b == b'/').next() == Some(b".gitignore"))
    {
        let file = cwd.join(gix::path::from_bstr(path).ok()?);
        if !file.symlink_metadata().ok()?.is_file() {
            return None;
        }
    }

    let options = repo
        .dirwalk_options()
        .ok()?
        .emit_untracked(EmissionMode::Matching)
        .emit_ignored(Some(EmissionMode::Matching))
        .emit_empty_directories(true);
    let mut collected = Collect::default();
    let walk = repo
        .dirwalk(
            &index,
            std::iter::empty::<&BStr>(),
            &AtomicBool::new(false),
            options,
            &mut collected,
        )
        .ok()?;
    if walk.dirwalk.read_dir_errors != 0 {
        return None;
    }
    rules::ignore_files_quiet(
        repo,
        tracked.chain(
            collected
                .unorded_entries
                .iter()
                .map(|(entry, _)| entry.rela_path.as_bstr()),
        ),
    )?;
    let mut found = Vec::new();
    for (entry, _) in collected.unorded_entries {
        match (entry.status, entry.disk_kind) {
            (Status::Untracked, Some(Kind::File | Kind::Symlink)) => found.push(entry.rela_path),
            (Status::Ignored(_), _) | (Status::Untracked, Some(Kind::Directory)) => {}
            // An embedded repository can be listed with a slash or traversed
            // by Git depending on its .git layout and the index.
            _ => return None,
        }
    }
    let icase = config.boolean("core.ignoreCase").unwrap_or(false);
    let quote_high = config.boolean("core.quotePath").unwrap_or(true);
    let mut out = Vec::new();
    for path in untracked::listed(&index, found, false, icase)? {
        end_record(&path, nul, quote_high, &mut out);
    }
    Some(out)
}
