//! What changed: HEAD against the index, the index against the work tree,
//! and what the work tree has that the index does not.
//!
//! gix does the comparing; this module asks for it the way `git status`
//! asks (`wt-status.c`, `wt_status_collect`) and refuses every state in
//! which the two are not known to agree.
//!
//! git refreshes the index before it compares and writes it back when it
//! may. The daemon never writes it. An entry as new as the index itself
//! (racy) is compared by content on every call, as git does. An entry
//! whose stat data no longer matches a file that is unchanged is left to
//! git when the caller's git would write the refreshed index: the next
//! call is then cheap. Otherwise it too is compared by content.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use gitd_proto::form::Untracked;
use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::index::entry::{Flags, Mode};
use gix::status::plumbing::index_as_worktree::traits::{FastEq, SubmoduleStatus};
use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};
use gix::status::plumbing::index_as_worktree_with_renames as worktree;

/// A blob as a tree or the index records it.
pub(super) type Side = Option<(Mode, gix::ObjectId)>;

/// The work tree's side of a path that is in the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Worktree {
    Unchanged,
    Deleted,
    /// Content, mode or type differ; the mode is the one the file has now.
    Changed(Mode),
}

/// A path that differs between HEAD and the index, or between the index
/// and the work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) head: Side,
    pub(super) index: Side,
    pub(super) worktree: Worktree,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Changes {
    /// In git's order: by the bytes of the path.
    pub(super) tracked: BTreeMap<BString, Entry>,
    /// Sorted, a directory with a `/` at its end.
    pub(super) untracked: Vec<BString>,
}

/// The changes of `repo` whose HEAD commit has the tree `head_tree`, or
/// `None` if this is a state for git:
///
/// - the index is sparse, or has unmerged, intent-to-add, skip-worktree
///   or assume-unchanged entries;
/// - a submodule is checked out, or its directory is gone, or the index
///   has one and `.gitmodules` is not a file git reads without a word;
/// - HEAD and the index differ in a submodule, or by an addition together
///   with a deletion (or with anything, when copies are looked for): git
///   would look for renames;
/// - a tracked path is now a directory with a repository in it, or neither
///   a file nor a symbolic link;
/// - a file that had to be read has a configured filter, `ident` or an
///   encoding, or attributes from a file git would complain about;
/// - an ignore file that git would warn about (`rules`);
/// - a directory could not be read (git warns), or holds something that
///   is neither file, link nor directory;
/// - an untracked name is not git's to list plainly (`listed`);
/// - `refresh`, and an unchanged file has stale stat data.
pub(super) fn changes(
    repo: &gix::Repository,
    head_tree: gix::ObjectId,
    untracked: Untracked,
    copies: bool,
    refresh: bool,
) -> Option<Changes> {
    let index = repo.index_or_empty().ok()?;
    let refused = Flags::ASSUME_VALID | Flags::SKIP_WORKTREE | Flags::INTENT_TO_ADD;
    let plain = index.entries().iter().all(|entry| {
        let known = matches!(
            entry.mode,
            Mode::FILE | Mode::FILE_EXECUTABLE | Mode::SYMLINK | Mode::COMMIT
        );
        known && entry.stage_raw() == 0 && !entry.flags.intersects(refused)
    });
    if index.is_sparse() || !plain {
        return None;
    }
    let workdir = repo.workdir()?;
    if index
        .entries()
        .iter()
        .any(|entry| entry.mode == Mode::COMMIT)
    {
        // git reads `.gitmodules` to learn how to look at each submodule,
        // and warns or dies over what it does not like in it.
        crate::native::submodule_status::mappings(workdir)?;
    }

    let mut tracked = super::staged::staged(repo, &head_tree, &index, copies)?;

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
            &index,
            Vec::<BString>::new(),
            &mut seen,
            FastEq,
            NotCheckedOut(workdir.to_owned()),
            &mut gix::progress::Discard,
            &AtomicBool::new(false),
            gix::status::index_worktree::Options {
                dirwalk_options: dirwalk,
                ..Default::default()
            },
        )
        .ok()?;
    let unreadable = outcome.dirwalk.is_some_and(|walk| walk.read_dir_errors > 0);
    if seen.refused || unreadable || (refresh && seen.stale) {
        return None;
    }
    super::rules::converted_as_stored(repo, &index, &seen.read).then_some(())?;
    super::rules::attribute_files_quiet(repo, &index, &seen.read)?;
    if untracked != Untracked::No {
        let tracked = index.entries().iter().map(|entry| entry.path(&index));
        let found = seen.untracked.iter().chain(&seen.ignored);
        let found = found.map(|path| path.as_bstr());
        super::rules::ignore_files_quiet(repo, tracked.chain(found))?;
    }
    for (path, mode, id, state) in seen.changed {
        if state == Worktree::Deleted && holds_repository(workdir, path.as_ref())? {
            return None;
        }
        let same = Some((mode, id));
        let entry = tracked.entry(path).or_insert(Entry {
            head: same,
            index: same,
            worktree: Worktree::Unchanged,
        });
        entry.worktree = state;
    }
    let ignore_case = repo.filesystem_options().ok()?.ignore_case;
    let fold = untracked == Untracked::Normal;
    let untracked = super::untracked::listed(&index, seen.untracked, fold, ignore_case)?;
    Some(Changes { tracked, untracked })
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
                self.stale |= !now.matches(&entry.stat, self.stat);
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
