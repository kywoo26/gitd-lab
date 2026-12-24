//! The index against the work tree, as gix sees it and as far as git is
//! known to see the same.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use gitd_proto::form::Untracked;
use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::dir::walk::EmissionMode::Matching;
use gix::index::entry::Mode;
use gix::status::plumbing::SymlinkCheck;
use gix::status::plumbing::index_as_worktree::traits::{CompareBlobs, FastEq, HashEq, ReadData};
use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};
use gix::status::plumbing::index_as_worktree_with_renames as worktree;

use super::collect::Worktree;
use super::submodule::{Dirty, Look, Submodules, holds_repository};
use crate::native::objects::Judged;

/// How a file whose stat data differs from the index is compared.
#[derive(Clone, Copy)]
pub(super) enum Compare {
    /// As `git status` does: another size is a change (`read-cache.c`,
    /// `ie_modified`). Where it converts the file git looks further since
    /// 2.98, which `conversions::settled` allows for.
    SizeFirst,
    /// As `git diff` does: by what the content converts to (`diff.c`,
    /// `diff_filespec_check_stat_unmatch`), refusing a file whose line
    /// endings it would warn about (`line_endings_kept`).
    Content,
}

/// What told that a file differs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Told {
    /// The size alone: the file was not read.
    Size,
    Content,
}

impl CompareBlobs for Compare {
    type Output = Told;

    fn compare_blobs<'a, 'b>(
        &mut self,
        entry: &gix::index::Entry,
        worktree_blob_size: u64,
        data: impl ReadData<'a>,
        buf: &mut Vec<u8>,
    ) -> gix::Result<Option<Told>> {
        match self {
            Self::SizeFirst => {
                let changed = FastEq.compare_blobs(entry, worktree_blob_size, data, buf)?;
                // A recorded size of zero is not trusted, so the file is read.
                let recorded = u64::from(entry.stat.size);
                let by_size = recorded != 0 && recorded != worktree_blob_size;
                Ok(changed.map(|()| if by_size { Told::Size } else { Told::Content }))
            }
            Self::Content => {
                let changed = HashEq.compare_blobs(entry, worktree_blob_size, data, buf)?;
                Ok(changed.map(|_| Told::Content))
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
    judged: &Judged<'_>,
    index: &gix::index::State,
    untracked: Untracked,
    compare: Compare,
    look: Look,
) -> Option<Compared> {
    let repo = judged.repo();
    let workdir = repo.workdir()?;
    check_zero_stat_sizes(workdir, index)?;
    #[cfg(windows)]
    let checked = super::windows_links::checked(judged, index)?;
    #[cfg(windows)]
    let index = checked.as_ref();
    let plain = if index.entries().iter().any(|e| e.mode == Mode::COMMIT) {
        // git reads `.gitmodules` to learn how to look at each submodule,
        // and warns or dies over what it does not like in it.
        crate::native::submodule_status::mappings(workdir)?;
        super::submodule::plain(repo, workdir)?
    } else {
        true
    };
    // Whatever converts a file does so without a filter driver.
    let inert = super::rules::without_drivers(repo)?;
    // Ignored names and empty directories are asked for to learn of
    // ignore files among them.
    let dirwalk = if untracked == Untracked::No {
        None
    } else {
        let options = inert.dirwalk_options().ok()?;
        Some(
            options
                .emit_untracked(Matching)
                .emit_ignored(Some(Matching))
                .emit_empty_directories(true),
        )
    };
    let mut seen = Seen {
        stat: repo.stat_options().ok()?,
        changed: Vec::new(),
        untracked: Vec::new(),
        ignored: Vec::new(),
        read: Vec::new(),
        unread: BTreeMap::new(),
        stale: false,
        refused: false,
        plain,
    };
    let submodules = Submodules {
        workdir: workdir.to_owned(),
        look,
        plain,
    };
    #[expect(clippy::disallowed_methods, reason = "a clone of what `judged` has")]
    let outcome = inert
        .index_worktree_status(
            index,
            Vec::<BString>::new(),
            &mut seen,
            compare,
            submodules,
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
    // `git diff` always writes the index it refreshed; `look.refresh` is
    // about the status inside a submodule then.
    let refresh = matches!(compare, Compare::Content) || look.refresh?;
    if seen.refused || unreadable || (refresh && seen.stale) {
        return None;
    }
    super::conversions::settled(judged, index, &seen.read, &seen.unread)?;
    super::rules::attribute_files_quiet(judged, index, &seen.read)?;
    if untracked != Untracked::No {
        let tracked = index.entries().iter().map(|entry| entry.path(index));
        let found = seen.untracked.iter().chain(&seen.ignored);
        let found = found.map(|path| path.as_bstr());
        super::rules::ignore_files_quiet(repo, tracked.chain(found))?;
    }
    for (path, _, _, state) in &seen.changed {
        if *state == Worktree::Deleted {
            gone(workdir, path)?;
        }
    }
    if matches!(compare, Compare::Content) {
        // git reads a changed file only when its mode is the index's.
        let read = seen.changed.iter().filter_map(|(path, mode, _, state)| {
            let same_mode = *state == Worktree::Changed(*mode);
            (same_mode && *mode != Mode::SYMLINK).then_some(path.as_bstr())
        });
        line_endings_kept(&inert, index, read.collect())?;
    }
    let blob_read = matches!(compare, Compare::Content) && blob_read(repo, index, &seen.read)?;
    judged.sound()?;
    Some(Compared {
        changed: seen.changed,
        untracked: seen.untracked,
        blob_read,
    })
}

/// `None` if the tracked `path` is now a directory with a `.git` in it: git
/// calls that a type change to a submodule, where gix sees a deletion.
fn gone(workdir: &Path, path: &BString) -> Option<()> {
    let dir = workdir.join(gix::path::from_bstr(path.as_bstr()).ok()?);
    (!holds_repository(&dir)?).then_some(())
}

/// Whether git reads a blob to compare the `read` files (`Compared::blob_read`).
fn blob_read(
    repo: &gix::Repository,
    index: &gix::index::State,
    read: &[(BString, Mode)],
) -> Option<bool> {
    let link = read.iter().any(|(_, mode)| *mode == Mode::SYMLINK);
    Some(link || super::rules::line_endings_guessed(repo, index, read)?)
}

/// Git treats a zero stat size on a nonempty blob as smudged
/// (`ce_match_stat_basic`). gix can accept matching stat data without
/// reading the file, bypassing our conversion checks. Fall back if its
/// size check could match. A nonzero size still takes gix's comparison
/// path, including after `read-tree` leaves stat data unset.
fn check_zero_stat_sizes(workdir: &Path, index: &gix::index::State) -> Option<()> {
    let mut paths = SymlinkCheck::new(workdir.to_owned());
    for entry in index.entries() {
        if entry.stat.size != 0 || entry.mode == Mode::COMMIT || entry.id.is_empty_blob() {
            continue;
        }
        let metadata = paths
            .verified_path(gix::path::from_bstr(entry.path(index)).ok()?.as_ref())
            .and_then(Path::symlink_metadata);
        match metadata {
            // gix compares the low 32 bits of the worktree size.
            Ok(stat) if !stat.is_dir() && stat.len().is_multiple_of(1_u64 << u32::BITS) => {
                return None;
            }
            Ok(_) => {}
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(_) => return None,
        }
    }
    Some(())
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
    #[expect(clippy::disallowed_methods, reason = "a clone of what `judged` has")]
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
    /// Paths whose content was read and converted for the comparison, and
    /// those whose size told enough.
    read: Vec<(BString, Mode)>,
    /// The latter, with the index's id (`Told::Size`). Not a file whose mode
    /// differs too: that is a change to every git.
    unread: BTreeMap<BString, gix::ObjectId>,
    /// An unchanged file has stat data other than the index records.
    stale: bool,
    refused: bool,
    plain: bool,
}

type Status = EntryStatus<Told, Option<Dirty>>;

impl<'index> worktree::VisitEntry<'index> for Seen {
    type ContentChange = Told;
    type SubmoduleStatus = Option<Dirty>;

    fn visit_entry(&mut self, entry: worktree::Entry<'index, Told, Option<Dirty>>) {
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
    fn tracked(&mut self, entry: &gix::index::Entry, path: &BStr, status: &Status) {
        let state = match status {
            EntryStatus::Change(Change::SubmoduleModification(Some(dirty))) => {
                Worktree::Submodule(*dirty)
            }
            // The directory of a submodule is gone, which is a deletion
            // unless git is told to pass over the submodule.
            EntryStatus::Change(Change::Removed) if entry.mode == Mode::COMMIT && self.plain => {
                Worktree::Deleted
            }
            // A submodule that is replaced, or one whose state is git's.
            _ if entry.mode == Mode::COMMIT => {
                self.refused = true;
                return;
            }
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
                content_change,
                ..
            }) => {
                self.read.push((path.to_owned(), entry.mode));
                if *content_change == Some(Told::Size) && !executable_bit_changed {
                    self.unread.insert(path.to_owned(), entry.id);
                }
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
            EntryStatus::Change(Change::Type { .. } | Change::SubmoduleModification(_))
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
