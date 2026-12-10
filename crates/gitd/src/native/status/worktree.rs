//! The index against the work tree, as gix sees it and as far as git is
//! known to see the same.

use std::sync::atomic::AtomicBool;

use gitd_proto::form::Untracked;
use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::index::entry::Mode;
use gix::status::plumbing::index_as_worktree::traits::{
    CompareBlobs, FastEq, HashEq, ReadData, SubmoduleStatus,
};
use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};
use gix::status::plumbing::index_as_worktree_with_renames as worktree;

use super::collect::Worktree;

/// How a file whose stat data differs from the index is compared.
#[derive(Clone, Copy)]
pub(super) enum Compare {
    /// As `git status` does: another size is a change, whatever the content
    /// converts to (`read-cache.c`, `ie_modified`).
    SizeFirst,
    /// As `git diff` does: by what the content converts to (`diff.c`,
    /// `diff_filespec_check_stat_unmatch`), refusing a file whose line
    /// endings it would warn about (`line_endings_kept`).
    Content,
}

impl CompareBlobs for Compare {
    type Output = ();

    fn compare_blobs<'a, 'b>(
        &mut self,
        entry: &gix::index::Entry,
        worktree_blob_size: u64,
        data: impl ReadData<'a>,
        buf: &mut Vec<u8>,
    ) -> gix::Result<Option<()>> {
        match self {
            Self::SizeFirst => FastEq.compare_blobs(entry, worktree_blob_size, data, buf),
            Self::Content => {
                let changed = HashEq.compare_blobs(entry, worktree_blob_size, data, buf)?;
                Ok(changed.map(|_| ()))
            }
        }
    }
}

/// What the work tree has against `index`.
pub(super) struct Compared {
    /// The entries that differ, in no order: path, the index's mode and
    /// id, and the work tree's side.
    pub(super) changed: Vec<(BString, Mode, gix::ObjectId, Worktree)>,
    /// Files, and repositories with a `/` at the end.
    pub(super) untracked: Vec<BString>,
    /// Comparing by content, as `Compare::Content` does, git read a blob
    /// the index names from the object database: a link's target
    /// (`read-cache.c`, `ce_compare_link`), or a file whose line endings
    /// it guesses at (`rules::line_endings_guessed`).
    pub(super) blob_read: bool,
}

/// Compares, or `None` in the states `collect::changes` lists for the work
/// tree.
pub(super) fn compared(
    repo: &gix::Repository,
    index: &gix::index::State,
    untracked: Untracked,
    compare: Compare,
    refresh: bool,
) -> Option<Compared> {
    let workdir = repo.workdir()?;
    #[cfg(windows)]
    let checked = super::windows_links::checked(repo, index)?;
    #[cfg(windows)]
    let index = checked.as_ref();
    if index
        .entries()
        .iter()
        .any(|entry| entry.mode == Mode::COMMIT)
    {
        // git reads `.gitmodules` to learn how to look at each submodule,
        // and warns or dies over what it does not like in it.
        crate::native::submodule_status::mappings(workdir)?;
    }
    let every_file = gix::dir::walk::EmissionMode::Matching;
    // Ignored names and empty directories are asked for to learn of
    // ignore files among them.
    let dirwalk = if untracked == Untracked::No {
        None
    } else {
        let options = repo.dirwalk_options().ok()?;
        Some(
            options
                .emit_untracked(every_file)
                .emit_ignored(Some(every_file))
                .emit_empty_directories(true),
        )
    };
    let mut seen = Seen {
        stat: repo.stat_options().ok()?,
        changed: Vec::new(),
        untracked: Vec::new(),
        ignored: Vec::new(),
        read: Vec::new(),
        stale: false,
        refused: false,
    };
    let outcome = repo
        .index_worktree_status(
            index,
            Vec::<BString>::new(),
            &mut seen,
            compare,
            NotCheckedOut(workdir.to_owned()),
            &mut gix::progress::Discard,
            &AtomicBool::new(false),
            gix::status::index_worktree::Options {
                dirwalk_options: dirwalk,
                #[cfg(feature = "status-profile")]
                thread_limit: std::env::var("GITD_STATUS_THREADS")
                    .ok()
                    .and_then(|value| value.parse().ok()),
                ..Default::default()
            },
        )
        .ok()?;
    #[cfg(feature = "status-profile")]
    gix::trace::info!(
        live_stat = outcome.tracked_file_modification.symlink_metadata_calls,
        stale = seen.stale,
        refused = seen.refused,
        compared_content = seen.read.len()
    );
    let unreadable = outcome.dirwalk.is_some_and(|walk| walk.read_dir_errors > 0);
    if seen.refused || unreadable || (refresh && seen.stale) {
        return None;
    }
    super::rules::converted_as_stored(repo, index, &seen.read).then_some(())?;
    super::rules::attribute_files_quiet(repo, index, &seen.read)?;
    if untracked != Untracked::No {
        let tracked = index.entries().iter().map(|entry| entry.path(index));
        let found = seen.untracked.iter().chain(&seen.ignored);
        let found = found.map(|path| path.as_bstr());
        super::rules::ignore_files_quiet(repo, tracked.chain(found))?;
    }
    for (path, _, _, state) in &seen.changed {
        if *state == Worktree::Deleted && holds_repository(workdir, path.as_ref())? {
            return None;
        }
    }
    if matches!(compare, Compare::Content) {
        // git reads a changed file only when its mode is the index's.
        let read = seen.changed.iter().filter_map(|(path, mode, _, state)| {
            let same_mode = *state == Worktree::Changed(*mode);
            (same_mode && *mode != Mode::SYMLINK).then_some(path.as_bstr())
        });
        line_endings_kept(repo, index, read.collect())?;
    }
    let blob_read = matches!(compare, Compare::Content)
        && (seen.read.iter().any(|(_, mode)| *mode == Mode::SYMLINK)
            || super::rules::line_endings_guessed(repo, index, &seen.read)?);
    Some(Compared {
        changed: seen.changed,
        untracked: seen.untracked,
        blob_read,
    })
}

/// `git diff` converts the changed files it reads and, unless
/// `core.safecrlf` is off, warns on stderr about one whose line endings a
/// checkout would not give back (`convert.c`,
/// `check_global_conv_flags_eol`). gix makes the same check and fails on it
/// when the setting is `true`, so `paths` are converted once more under
/// that setting. `None` if git would warn about one of them.
fn line_endings_kept(
    repo: &gix::Repository,
    index: &gix::index::State,
    paths: Vec<&BStr>,
) -> Option<()> {
    let _span = gix::trace::coarse!("gitd.line_endings", paths = paths.len());
    if paths.is_empty() || repo.config_snapshot().boolean("core.safecrlf") == Some(false) {
        return Some(());
    }
    let mut strict = repo.clone();
    let mut config = strict.config_snapshot_mut();
    config.set_raw_value("core.safecrlf", "true").ok()?;
    config.commit().ok()?;
    let workdir = strict.workdir()?.to_owned();
    let (mut pipeline, _) = strict.filter_pipeline(None).ok()?;
    for path in paths {
        let path = gix::path::from_bstr(path).ok()?;
        let file = std::fs::File::open(workdir.join(&path)).ok()?;
        pipeline.convert_to_git(file, &path, index).ok()?;
    }
    Some(())
}

/// What gix reports for the work tree.
struct Seen {
    stat: gix::index::entry::stat::Options,
    changed: Vec<(BString, Mode, gix::ObjectId, Worktree)>,
    /// Files, and repositories with a `/` at the end.
    untracked: Vec<BString>,
    /// What git does not list: what the ignore rules hide, a directory as
    /// one name, and directories without a file.
    ignored: Vec<BString>,
    /// Paths whose content was read and converted for the comparison.
    read: Vec<(BString, Mode)>,
    /// An unchanged file has stat data other than the index records.
    stale: bool,
    refused: bool,
}

impl<'index> worktree::VisitEntry<'index> for Seen {
    type ContentChange = ();
    type SubmoduleStatus = ();

    fn visit_entry(&mut self, entry: worktree::Entry<'index, (), ()>) {
        match entry {
            worktree::Entry::Modification {
                entry,
                rela_path,
                status,
                ..
            } => self.tracked(entry, rela_path, &status),
            worktree::Entry::DirectoryContents { entry, .. } => self.untracked(entry),
            worktree::Entry::Rewrite { .. } => self.refused = true,
        }
    }
}

impl Seen {
    fn tracked(&mut self, entry: &gix::index::Entry, path: &BStr, status: &EntryStatus<(), ()>) {
        if entry.mode == Mode::COMMIT {
            // A submodule that is gone, replaced or checked out.
            self.refused = true;
            return;
        }
        let state = match status {
            EntryStatus::NeedsUpdate(now) => {
                let stale = !now.matches(&entry.stat, self.stat);
                #[cfg(feature = "status-profile")]
                if stale && !self.stale {
                    gix::trace::info!(?path, mode = ?entry.mode, indexed = ?entry.stat, observed = ?now);
                }
                self.stale |= stale;
                self.read.push((path.to_owned(), entry.mode));
                return;
            }
            EntryStatus::Change(Change::Removed) => Worktree::Deleted,
            EntryStatus::Change(Change::Modification {
                executable_bit_changed,
                ..
            }) => {
                self.read.push((path.to_owned(), entry.mode));
                let flipped = match entry.mode {
                    Mode::FILE => Mode::FILE_EXECUTABLE,
                    _ => Mode::FILE,
                };
                Worktree::Changed(if *executable_bit_changed {
                    flipped
                } else {
                    entry.mode
                })
            }
            // git takes anything that is neither file nor link for a file.
            EntryStatus::Change(Change::Type { worktree_mode })
                if (*worktree_mode == Mode::SYMLINK) != (entry.mode == Mode::SYMLINK) =>
            {
                Worktree::Changed(*worktree_mode)
            }
            EntryStatus::Change(Change::Type { .. } | Change::SubmoduleModification(()))
            | EntryStatus::Conflict { .. }
            | EntryStatus::IntentToAdd => {
                self.refused = true;
                return;
            }
        };
        self.changed
            .push((path.to_owned(), entry.mode, entry.id, state));
    }

    fn untracked(&mut self, entry: gix::dir::Entry) {
        use gix::dir::entry::{Kind, Status};
        let mut path = entry.rela_path;
        match (entry.status, entry.disk_kind) {
            (Status::Untracked, Some(Kind::File | Kind::Symlink)) => {}
            (Status::Untracked, Some(Kind::Repository)) => path.push(b'/'),
            (Status::Ignored(_), _) | (Status::Untracked, Some(Kind::Directory)) => {
                return self.ignored.push(path);
            }
            _ => {
                self.refused = true;
                return;
            }
        }
        self.untracked.push(path);
    }
}

/// A submodule whose directory has no `.git` is not checked out, and to
/// git not modified (`submodule.c`, `is_submodule_modified`). One that has
/// is reported as changed, which `Seen` refuses: git would run a status
/// inside it.
#[derive(Clone)]
struct NotCheckedOut(std::path::PathBuf);

impl SubmoduleStatus for NotCheckedOut {
    type Output = ();

    fn status(
        &mut self,
        _entry: &gix::index::Entry,
        rela_path: &BStr,
    ) -> gix::Result<Option<Self::Output>> {
        let checked_out = holds_repository(&self.0, rela_path).unwrap_or(true);
        Ok(checked_out.then_some(()))
    }
}

/// Whether the tracked `path` is now a directory with a `.git` in it. git
/// calls that a type change to a submodule where gix sees a deletion.
/// `None` if the path cannot be looked at.
fn holds_repository(workdir: &std::path::Path, path: &BStr) -> Option<bool> {
    let dir = workdir.join(gix::path::from_bstr(path).ok()?);
    Some(dir.join(".git").symlink_metadata().is_ok())
}
