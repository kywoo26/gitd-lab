//! A checked-out submodule, as the commands that compare the work tree see
//! it (`diff-lib.c`, `match_stat_with_submodule`; `submodule.c`,
//! `is_submodule_modified`).
//!
//! git compares the submodule's HEAD with the commit the index records and
//! runs `git status --porcelain=2` inside it, reading that for changed and
//! for untracked paths. Here the same status is worked out in-process, by
//! the code that answers the form itself and under every condition of it:
//! what that git would write to stderr or die of is no answer here either,
//! and then the whole request is git's. So is a submodule inside a
//! submodule, which that status looks into the same way.

use std::path::{Path, PathBuf};

use gitd_proto::form::{Form, Format, Status, Untracked};
use gix::bstr::BStr;
use gix::status::plumbing::index_as_worktree::traits::SubmoduleStatus;

/// How a submodule differs from what the index records.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::native::status) struct Dirty {
    /// Its HEAD is another commit.
    pub(in crate::native::status) new_commits: bool,
    /// The status inside lists a change to a tracked path.
    pub(in crate::native::status) modified: bool,
    /// The status inside lists an untracked path.
    pub(in crate::native::status) untracked: bool,
}

/// How the command that compares looks at submodules.
#[derive(Clone, Copy)]
pub(super) struct Look {
    /// The status inside lists untracked files: git runs it with `-uno`
    /// otherwise.
    pub(super) untracked: bool,
    /// Whether that status may write the index it refreshed, `None` if
    /// git would die of `GIT_OPTIONAL_LOCKS`.
    pub(super) refresh: Option<bool>,
}

/// The submodules of the work tree at `workdir`.
#[derive(Clone)]
pub(super) struct Submodules {
    pub(super) workdir: PathBuf,
    pub(super) look: Look,
    pub(super) plain: bool,
}

impl SubmoduleStatus for Submodules {
    /// `None` for a submodule whose state is git's to tell.
    type Output = Option<Dirty>;

    fn status(
        &mut self,
        entry: &gix::index::Entry,
        rela_path: &BStr,
    ) -> gix::Result<Option<Self::Output>> {
        Ok(match self.dirty(entry.id, rela_path) {
            Some(dirty) if dirty == Dirty::default() => None,
            known => Some(known),
        })
    }
}

impl Submodules {
    /// How the submodule at `path` differs from the commit `recorded`, or
    /// `None` if it is checked out and
    ///
    /// - a setting changes how git looks at submodules;
    /// - its repository is not one the forms are answered in (`open`), or
    ///   not the one of that directory;
    /// - its HEAD is not a commit git names without a word;
    /// - the status inside is not one to answer (`status::inside`).
    fn dirty(&self, recorded: gix::ObjectId, path: &BStr) -> Option<Dirty> {
        let dir = self.workdir.join(gix::path::from_bstr(path).ok()?);
        if !holds_repository(&dir)? {
            // Not checked out, and so not modified.
            return Some(Dirty::default());
        }
        self.plain.then_some(()).or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), dir); None })?;
        let untracked = (!self.look.untracked).then_some(Untracked::No);
        let status = Status {
            format: Format::V2,
            branch: false,
            nul: false,
            untracked,
        };
        let repo = crate::native::open(&dir, &Form::Status(status.clone())).or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), dir); None })?;
        (repo.workdir() == Some(dir.as_path())).then_some(()).or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), dir); None })?;
        let mut dirty = Dirty {
            new_commits: crate::native::head(&repo).or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), dir); None })? != recorded,
            ..Default::default()
        };
        // Even when diff already knows the gitlink changed, establish that
        // the checkout satisfies the same repository conditions as its parent.
        crate::native::pack_index::check(&repo).or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), dir); None })?;
        let changes = super::inside(&status, &repo, self.look.refresh?).or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), dir); None })?;
        dirty.untracked = !changes.untracked.is_empty();
        for entry in changes.tracked.values() {
            // As git reads the lines: a submodule inside that has untracked
            // files and nothing else is itself just that.
            let inner = super::v2::submodule(entry);
            dirty.untracked |= inner[0] == b'S' && inner[3] == b'U';
            dirty.modified |= inner != *b"S..U";
        }
        Some(dirty)
    }
}

/// Whether `dir` has a `.git`, which is what makes git look inside.
/// `None` if that cannot be told.
pub(super) fn holds_repository(dir: &Path) -> Option<bool> {
    match dir.join(".git").symlink_metadata() {
        Ok(_) => Some(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Whether git looks at every submodule the way the command says: no
/// `diff.ignoreSubmodules`, and no `ignore` of a submodule in the
/// configuration or in the `.gitmodules` at `workdir`, which was found to
/// be one git reads (`submodule.c`,
/// `set_diffopt_flags_from_submodule_config`).
pub(super) fn plain(repo: &gix::Repository, workdir: &Path) -> Option<bool> {
    let ignore = |file: &gix::config::File| {
        file.sections().any(|section| {
            let body = section.body();
            section.header().name().eq_ignore_ascii_case(b"submodule")
                && body
                    .value_names()
                    .any(|key| key.eq_ignore_ascii_case("ignore"))
        })
    };
    let config = repo.config_snapshot();
    let modules = std::fs::read(workdir.join(".gitmodules")).ok()?;
    let modules = gix::config::File::try_from(std::str::from_utf8(&modules).ok()?).ok()?;
    let set = config.string("diff.ignoreSubmodules").is_some();
    let summary = config.boolean("status.submoduleSummary").unwrap_or(false);
    Some(!summary && !set && !ignore(config.plumbing()) && !ignore(&modules))
}
