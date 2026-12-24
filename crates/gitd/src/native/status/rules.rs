//! The files git takes ignore rules and attributes from, as far as reading
//! them makes git write to stderr. gix, which reads the ignore files, and
//! `attributes` say nothing, so one git would complain about is left to git.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use gix::bstr::ByteSlice as _;
use gix::glob::pattern::Case;
use gix::ignore::{Search, search::Ignore};

use super::lines;

/// git ignores, with a warning, an attributes file of this size
/// (`attr.h`). `dir.c` sets the same limit for an ignore file and reads
/// one of exactly this size, but git 2.56 warns about that one too.
pub(super) const MAX_FILE: u64 = 100 * 1024 * 1024;

pub(super) fn ignore_case(repo: &gix::Repository) -> Option<bool> {
    Some(
        repo.config_snapshot()
            .try_boolean("core.ignoreCase")
            .ok()?
            .unwrap_or(false),
    )
}

/// Whether git opens every ignore file of a walk without a warning
/// (`dir.c`, `add_patterns`): each `.gitignore` among `walked`, the paths of
/// the index and what the walk found beside them, has to be a file that can
/// be read, is not too large and has lines of the common shape, or be
/// gone. git does not follow a link there, and whether it can open a
/// directory of that name depends on the system (`plain_ignore_file`).
pub(in crate::native) fn ignore_files_quiet(
    repo: &gix::Repository,
    walked: impl Iterator<Item = impl AsRef<[u8]>>,
) -> Option<()> {
    let workdir = repo.workdir()?;
    let ignore_case = ignore_case(repo)?;
    for path in walked {
        // The name may be that of a directory above what was found.
        let path = path.as_ref().as_bstr();
        let mut from = 0;
        while let Some(at) = path[from..].find(b".gitignore") {
            let (start, end) = (from + at, from + at + b".gitignore".len());
            let whole = (start == 0 || path[start - 1] == b'/')
                && matches!(path.get(end), None | Some(b'/'));
            if whole {
                let file = workdir.join(gix::path::from_bstr(path[..end].as_bstr()).ok()?);
                plain_ignore_file(&file, false, ignore_case)?;
            }
            from = end;
        }
    }
    Some(())
}

/// Git initializes the repository and user excludes for status even with -uno.
///
/// gix matches these, unlike a `.gitignore`, against the root of the work
/// tree too, as a directory without a name. Where `*` or `*/` excludes it,
/// nothing below is untracked to gix, whatever git makes of the other rules.
pub(in crate::native) fn standard_excludes_quiet(repo: &gix::Repository) -> Option<()> {
    let ignore_case = ignore_case(repo)?;
    let named = repo.config_snapshot().trusted_path("core.excludesFile");
    let user = named.ok()?.or_else(|| user_file("ignore"));
    let mut excludes = Search::default();
    // The last rule that matches decides, as in `Search::from_git_dir`.
    for file in user
        .into_iter()
        .chain([repo.common_dir().join("info/exclude")])
    {
        let text = plain_ignore_file(&file, true, ignore_case)?;
        excludes
            .add_patterns_buffer(&text, file, None, Ignore::default())
            .ok()?;
    }
    let root = excludes.pattern_matching_relative_path("".into(), Some(true), Case::Sensitive);
    root.is_none_or(|rule| rule.pattern.is_negative())
        .then_some(())
}

/// The text of an ignore file git reads as gix does and without a warning,
/// or of none: not too large, and of the common shape (`lines::common`).
/// Where a directory can be opened, git opens one of that name and gets
/// nothing out of it, without a word.
fn plain_ignore_file(file: &Path, follow: bool, ignore_case: bool) -> Option<Vec<u8>> {
    if cfg!(unix) && !follow && file.symlink_metadata().is_ok_and(|found| found.is_dir()) {
        return Some(Vec::new());
    }
    match read(file, follow)? {
        Found::File(text) => lines::common(&text, ignore_case).then_some(text),
        Found::Nothing => Some(Vec::new()),
    }
}

pub(super) enum Found {
    /// A file with this text.
    File(Vec<u8>),
    Nothing,
}

/// The rule file at `path`, or `None` if git would warn about it: it is no
/// file (a link, unless links are followed), cannot be opened, or is too
/// large.
pub(super) fn read(path: &Path, follow: bool) -> Option<Found> {
    let found = if follow {
        path.metadata()
    } else {
        path.symlink_metadata()
    };
    match found {
        Ok(found) if found.is_file() && found.len() < MAX_FILE => {
            Some(Found::File(std::fs::read(path).ok()?))
        }
        Ok(_) => None,
        Err(error) => {
            let absent = matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory);
            absent.then_some(Found::Nothing)
        }
    }
}

/// `git/<name>` in the user's configuration directory, where git looks
/// when no setting names the file.
pub(super) fn user_file(name: &str) -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let config = set("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&set("HOME")?).join(".config")))?;
    Some(config.join("git").join(name))
}

/// `repo` with no filter driver to run: the daemon starts no program. Not
/// the caller's, which would run in the daemon's environment and before the
/// git that the call falls back to runs it again; a filter may do anything,
/// and say something else the second time. gix is given no file to convert
/// (`content`), and without the drivers it could not run one either.
pub(super) fn without_drivers(repo: &gix::Repository) -> Option<gix::Repository> {
    let mut inert = repo.clone();
    let config = repo.config_snapshot();
    let drivers = config.plumbing().sections_and_ids_by_name("filter");
    let drivers: Vec<_> = drivers.into_iter().flatten().map(|(_, id)| id).collect();
    if !drivers.is_empty() {
        let mut config = inert.config_snapshot_mut();
        for id in drivers {
            config.remove_section_by_id(id);
        }
        config.commit().ok()?;
    }
    Some(inert)
}
