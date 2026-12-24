//! What changed: HEAD against the index, the index against the work tree,
//! and what the work tree has that the index does not.
//!
//! gix finds what may have changed, asked the way `git status` asks
//! (`wt-status.c`, `wt_status_collect`), and `content` reads those files.
//! Every state in which git is not known to agree is refused.
//!
//! git refreshes the index before it compares and writes it back when it
//! may. The daemon never writes it. An entry as new as the index itself
//! (racy) is compared by content on every call, as git does. An entry
//! whose stat data no longer matches a file that is unchanged is left to
//! git when the caller's git would write the refreshed index: the next
//! call is then cheap. Otherwise it too is compared by content.

use std::collections::BTreeMap;

use gitd_proto::form::Untracked;
use gix::bstr::BString;
use gix::index::entry::{Flags, Mode};

use super::submodule::{Dirty, Look};
use super::worktree::{Compare, compared};
use crate::native::objects::{Judged, Objects};

/// A blob as a tree or the index records it.
pub(in crate::native) type Side = Option<(Mode, gix::ObjectId)>;

/// The work tree's side of a path that is in the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Worktree {
    Unchanged,
    Deleted,
    /// Content, mode or type differ; the mode is the one the file has now.
    Changed(Mode),
    /// A checked-out submodule that is not as the index records it.
    Submodule(Dirty),
}

/// A path that differs between HEAD and the index, or between the index
/// and the work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct Entry {
    pub(in crate::native) head: Side,
    pub(in crate::native) index: Side,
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
/// - the index has a submodule and `.gitmodules` is not a file git reads
///   without a word, or a checked-out submodule is not one to look into
///   (`submodule`);
/// - HEAD and the index differ by an addition together with a deletion
///   (or with anything, when copies are looked for): git would look for
///   renames;
/// - a tracked path is now a directory with a repository in it, or neither
///   a file nor a symbolic link;
/// - a file that had to be read has a configured filter, `ident` or an
///   encoding, or attributes from a file git would complain about
///   (`attributes`);
/// - a file has another size than the index records, but the content of the
///   index once its line endings are converted (`content::compare`);
/// - untracked files are listed and the git directory is among them
///   (`untracked::git_dir_unlisted`);
/// - an ignore file that git would warn about (`rules`);
/// - a directory could not be read (git warns), or holds something that
///   is neither file, link nor directory;
/// - an untracked name is not git's to list plainly (`listed`);
/// - `refresh`, and an unchanged file has stale stat data.
pub(super) fn changes(
    objects: Objects<'_>,
    head_tree: gix::ObjectId,
    untracked: Untracked,
    copies: bool,
    look: Look,
) -> Option<Changes> {
    let repo = objects.repo();
    let index = plain_index(repo)?;
    super::rules::standard_excludes_quiet(repo)?;
    if untracked != Untracked::No {
        super::untracked::git_dir_unlisted(repo)?;
    }
    let mut tracked = super::staged::staged(objects, &head_tree, &index, Some(copies))?;
    let judged = Judged::already(objects);
    let seen = compared(&judged, &index, untracked, Compare::SizeFirst, look)?;
    for (path, mode, id, state) in seen.changed {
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

/// The paths of the index whose file differs, in git's order, each with
/// the letter `git diff` gives the difference: `M`, `D` or `T`. `None` in
/// the states `changes` lists for the index and the work tree; a file with
/// stale stat data is always one, since `git diff` writes the index it
/// refreshed whatever it is told about locks (`builtin/diff.c`,
/// `refresh_index_quietly`).
///
/// A submodule is `M` when its commit is not the index's, and otherwise
/// when the status git runs in it, without the untracked files, lists a
/// change (`diff.c`, `repo_diff_setup`; `diff-lib.c`,
/// `match_stat_with_submodule`). That status heeds the locks: `refresh` is
/// whether it may write the submodule's index, `None` if git would die of
/// the setting.
pub(in crate::native) fn unstaged(
    repo: &gix::Repository,
    refresh: Option<bool>,
) -> Option<Vec<(BString, u8)>> {
    let index = plain_index(repo)?;
    unstaged_index(&Judged::when_read(repo), &index, refresh)
}

pub(in crate::native) fn unstaged_index(
    judged: &Judged<'_>,
    index: &gix::index::State,
    refresh: Option<bool>,
) -> Option<Vec<(BString, u8)>> {
    let look = Look {
        untracked: false,
        ignore_dirty: false,
        refresh,
    };
    let repo = judged.repo();
    let seen = compared(judged, index, Untracked::No, Compare::Content, look)?;
    // git opens the object database, and with it the pack indexes, in two
    // cases. diff_filespec_check_stat_unmatch reads the indexed size even
    // for name-status, when both sides exist and the mode is the same; it
    // runs when the index is refreshed. And an entry whose stat data does
    // not settle whether it changed is compared by content, refreshed or
    // not; for a link, and for a file whose line endings git guesses at,
    // that reads the blob the index names.
    let refreshes = repo.config_snapshot().boolean("diff.autoRefreshIndex");
    let sizes_read = refreshes.unwrap_or(true)
        && seen
            .changed
            .iter()
            .any(|(_, mode, _, state)| *state == Worktree::Changed(*mode));
    if sizes_read || seen.blob_read {
        judged.judge()?;
        super::super::pack_index::check(repo)?;
    }
    let mut changed: Vec<(BString, u8)> = seen
        .changed
        .into_iter()
        .filter_map(|(path, mode, _, state)| match state {
            Worktree::Unchanged => None,
            Worktree::Deleted => Some((path, b'D')),
            Worktree::Changed(now) => Some((path, change(mode, now))),
            Worktree::Submodule(_) => Some((path, b'M')),
        })
        .collect();
    changed.sort();
    Some(changed)
}

/// `T` when the path is of another type, of file, link and submodule; `M`
/// otherwise.
pub(in crate::native) fn change(from: Mode, to: Mode) -> u8 {
    let kind = |mode: Mode| {
        [Mode::SYMLINK, Mode::COMMIT]
            .iter()
            .position(|m| *m == mode)
    };
    if kind(from) == kind(to) { b'M' } else { b'T' }
}

/// The index, unless it is sparse or has an entry that is unmerged,
/// intent-to-add, skip-worktree, assume-unchanged or of an unknown kind.
fn plain_index(repo: &gix::Repository) -> Option<gix::worktree::Index> {
    let index = repo.index_or_empty().ok()?;
    plain(&index).then_some(index)
}

pub(in crate::native) fn plain(index: &gix::index::State) -> bool {
    let refused = Flags::ASSUME_VALID | Flags::SKIP_WORKTREE | Flags::INTENT_TO_ADD;
    let plain = index.entries().iter().all(|entry| {
        let known = matches!(
            entry.mode,
            Mode::FILE | Mode::FILE_EXECUTABLE | Mode::SYMLINK | Mode::COMMIT
        );
        known && entry.stage_raw() == 0 && !entry.flags.intersects(refused)
    });
    !index.is_sparse() && plain
}

#[cfg(test)]
mod tests {
    use std::fs;

    use testkit::{Fixture, Repo};

    use super::{Compare, Judged, Look, Untracked, compared, plain_index, unstaged};

    /// Replace refs are judged before the comparison opens an object, and not
    /// at all where it needs none.
    #[test]
    fn no_object_is_opened_before_replace_refs_are_judged() {
        let fixture = Repo::new(Fixture::Clean).unwrap();
        let git = |args: &[&str]| {
            let out = fixture.git(args).unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        let (attributes, tracked) = [".gitattributes", "tracked.txt"]
            .map(|name| fixture.path().join(name))
            .into();
        // The paths that differ, and whether the object database was opened.
        #[expect(clippy::disallowed_fields, reason = "looks at the store alone")]
        let unstaged = || {
            let repo = gix::open(fixture.path()).unwrap();
            let paths = unstaged(&repo, Some(true)).map(|changed| changed.len());
            (paths, repo.objects.store_ref().metrics().num_refreshes > 0)
        };
        // Git for Windows would warn that a checkout changes the line endings.
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "core.eol", "lf"]);
        fs::write(&attributes, "tracked.txt text=auto\n").unwrap();
        git(&["add", ".gitattributes"]);
        git(&["commit", "-qm", "attributes"]);
        git(&["replace", "HEAD:.gitattributes", "HEAD:tracked.txt"]);
        let before = fs::metadata(&tracked).unwrap().modified().unwrap();
        let set_index = |time| {
            let index = fixture.path().join(".git/index");
            let index = fs::File::options().write(true).open(index).unwrap();
            index.set_modified(time).unwrap();
        };
        let later = before + std::time::Duration::from_secs(3600);
        set_index(later);
        assert_eq!(unstaged(), (Some(0), false), "nothing to compare");
        // Now the attributes come from the index.
        fs::remove_file(&attributes).unwrap();
        assert_eq!(unstaged(), (Some(1), false), "a file that is gone");
        set_index(before);
        assert_eq!(unstaged(), (None, false), "a file as new as the index");
        set_index(later);
        fs::write(&tracked, "changed\n").unwrap();
        assert_eq!(unstaged(), (None, false), "a changed file");
        git(&["replace", "-d", "HEAD:.gitattributes"]);
        assert_eq!(unstaged(), (Some(2), true), "without replace refs");
    }

    /// To guess at the line endings of a changed file git reads the blob the
    /// index has, or what replaces it.
    #[test]
    fn nothing_compared_with_a_replaced_object_is_given_out() {
        let fixture = Repo::new(Fixture::Clean).unwrap();
        let git = |args: &[&str]| assert!(fixture.git(args).unwrap().status.success(), "{args:?}");
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "core.safecrlf", "false"]);
        fs::write(
            fixture.path().join(".gitattributes"),
            "tracked.txt text=auto\n",
        )
        .unwrap();
        git(&["add", ".gitattributes"]);
        fs::write(fixture.path().join("tracked.txt"), "changed\r\n").unwrap();
        let given_out = || {
            let repo = gix::open(fixture.path()).unwrap();
            let index = plain_index(&repo).unwrap();
            let look = Look {
                untracked: false,
                ignore_dirty: false,
                refresh: Some(true),
            };
            let judged = Judged::when_read(&repo);
            compared(&judged, &index, Untracked::No, Compare::Content, look).is_some()
        };
        assert!(given_out());
        git(&["replace", "HEAD:tracked.txt", ":.gitattributes"]);
        assert!(!given_out());
    }
}
