//! The files git takes ignore rules and attributes from, as far as reading
//! them makes git write to stderr, and the conversions the attributes ask
//! for. gix reads the same files and says nothing, so a file git would
//! complain about is a state for git.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::index::entry::Mode;

use super::lines;
use crate::native::objects::Judged;

/// git ignores, with a warning, an attributes file of this size
/// (`attr.h`). `dir.c` sets the same limit for an ignore file and reads
/// one of exactly this size, but git 2.56 warns about that one too.
const MAX_FILE: u64 = 100 * 1024 * 1024;

fn ignore_case(repo: &gix::Repository) -> Option<bool> {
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
pub(in crate::native) fn standard_excludes_quiet(repo: &gix::Repository) -> Option<()> {
    let ignore_case = ignore_case(repo)?;
    plain_ignore_file(&repo.common_dir().join("info/exclude"), true, ignore_case)?;
    let named = repo.config_snapshot().trusted_path("core.excludesFile");
    if let Some(file) = named.ok()?.or_else(|| user_file("ignore")) {
        plain_ignore_file(&file, true, ignore_case)?;
    }
    Some(())
}

/// An ignore file git reads as gix does and without a warning, or none:
/// not too large, and of the common shape (`lines::common`). Where a
/// directory can be opened, git opens one of that name and gets nothing
/// out of it, without a word.
fn plain_ignore_file(file: &Path, follow: bool, ignore_case: bool) -> Option<()> {
    if cfg!(unix) && !follow && file.symlink_metadata().is_ok_and(|found| found.is_dir()) {
        return Some(());
    }
    let plain = match readable(file, follow)? {
        Found::File(len) => {
            len < MAX_FILE && lines::common(&std::fs::read(file).ok()?, ignore_case)
        }
        Found::Nothing => true,
    };
    plain.then_some(())
}

/// Whether git reads the attributes of the `read` files without a word
/// (`attr.c`, `read_attr`, `parse_attr_line`): the `.gitattributes` of
/// every directory above them, from the work tree or else from the index,
/// the repository's `info/attributes` and the user's file.
pub(super) fn attribute_files_quiet(
    judged: &Judged<'_>,
    index: &gix::index::State,
    read: &[(BString, Mode)],
) -> Option<()> {
    if read.is_empty() {
        return Some(());
    }
    let repo = judged.repo();
    let workdir = repo.workdir()?;
    let ignore_case = ignore_case(repo)?;
    let mut dirs: BTreeSet<&BStr> = BTreeSet::from([BStr::new("")]);
    for (path, _) in read {
        let mut dir = path.as_bstr();
        while let Some(slash) = dir.rfind_byte(b'/') {
            dir = dir[..slash].as_bstr();
            if !dirs.insert(dir) {
                break;
            }
        }
    }
    for dir in dirs {
        let mut name = BString::from(dir);
        if !name.is_empty() {
            name.push(b'/');
        }
        name.extend_from_slice(b".gitattributes");
        let file = workdir.join(gix::path::from_bstr(name.as_bstr()).ok()?);
        // Only the top of the work tree may define macros.
        let top = dir.is_empty();
        let quiet = match readable(&file, false)? {
            Found::File(len) if len >= MAX_FILE => return None,
            Found::File(_) => lines::quiet(&std::fs::read(&file).ok()?, top, ignore_case),
            // git reads the file from the index when the work tree has none.
            Found::Nothing => match index.entry_by_path(name.as_bstr()) {
                None => continue,
                Some(entry) if entry.mode == Mode::SYMLINK => return None,
                Some(entry) => {
                    judged.judge()?;
                    super::super::pack_index::check(repo)?;
                    let size = repo.find_header(entry.id).ok()?.size();
                    (size < MAX_FILE).then_some(())?;
                    let blob = repo.find_object(entry.id).ok()?;
                    lines::quiet(&blob.data, top, ignore_case)
                }
            },
        };
        quiet.then_some(())?;
    }
    let named = repo.config_snapshot().trusted_path("core.attributesFile");
    let user = named.ok()?.or_else(|| user_file("attributes"));
    let info = repo.common_dir().join("info/attributes");
    for file in [Some(info), user].into_iter().flatten() {
        match readable(&file, true)? {
            Found::File(len) if len >= MAX_FILE => return None,
            Found::File(_) => {
                lines::quiet(&std::fs::read(&file).ok()?, true, ignore_case).then_some(())?;
            }
            Found::Nothing => {}
        }
    }
    Some(())
}

enum Found {
    /// A file of this length.
    File(u64),
    Nothing,
}

/// What is at `path`, or `None` if git would warn that it cannot access
/// it: it is no file (a link, unless links are followed), or cannot be
/// opened.
fn readable(path: &Path, follow: bool) -> Option<Found> {
    let found = if follow {
        path.metadata()
    } else {
        path.symlink_metadata()
    };
    match found {
        Ok(metadata) if metadata.is_file() => {
            std::fs::File::open(path).ok()?;
            Some(Found::File(metadata.len()))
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
fn user_file(name: &str) -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let config = set("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&set("HOME")?).join(".config")))?;
    Some(config.join("git").join(name))
}

/// `repo` as gix converts files with it, and with no filter driver to
/// run: the daemon starts no program. Not the caller's, which would run
/// in the daemon's environment and before the git that the call falls
/// back to runs it again; a filter may do anything, and say something
/// else the second time. With the drivers out of the configuration gix
/// passes a file with a `filter` attribute through, and whether git would
/// have run one for a file that was read is asked afterwards, of the
/// configuration as it is (`converted_as_stored`).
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

/// Whether the `read` files went through no conversion but that of line
/// endings: no `ident`, no `working-tree-encoding`, and no `filter` whose
/// driver the configuration has anything about. git passes a file through
/// when its filter is not configured (`convert.c`, `convert_attrs`); it
/// runs the command of one that is.
pub(super) fn converted_as_stored(
    repo: &gix::Repository,
    index: &gix::index::State,
    read: &[(BString, Mode)],
) -> bool {
    if read.is_empty() {
        return true;
    }
    let config = repo.config_snapshot();
    // Git converts regular files (including plain-file link checkouts)
    // using attr.tree, which this worktree/index stack cannot see.
    if config.string("attr.tree").is_some()
        && (read.iter().any(|(_, mode)| *mode != Mode::SYMLINK)
            || !repo.filesystem_options().is_ok_and(|fs| fs.symlink))
    {
        return false;
    }
    let drivers: BTreeSet<BString> = config
        .plumbing()
        .sections_by_name("filter")
        .into_iter()
        .flatten()
        .filter_map(|section| section.header().subsection_name().map(BString::from))
        .collect();
    let source = gix::worktree::stack::state::attributes::Source::WorktreeThenIdMapping;
    let Ok(mut stack) = repo.attributes_only(index, source) else {
        return false;
    };
    let mut matches =
        stack.selected_attribute_matches(["filter", "ident", "working-tree-encoding"]);
    read.iter().all(|(path, mode)| {
        let Ok(platform) = stack.at_entry(path.as_bstr(), Some(*mode)) else {
            return false;
        };
        platform.matching_attributes(&mut matches);
        matches.iter_selected().all(|found| {
            use gix::attrs::StateRef::{Unset, Unspecified, Value};
            match found.assignment.state {
                Unset | Unspecified => true,
                Value(driver) if found.assignment.name.as_str() == "filter" => {
                    !drivers.contains(driver.as_bstr())
                }
                _ => false,
            }
        })
    })
}

/// Whether git guesses at the line endings of one of the `read` files. To
/// guess it looks at the blob the index has for the file (`convert.c`,
/// `crlf_to_git` and `has_crlf_in_index`). It guesses with `core.autocrlf`
/// set, and where `text` or the older `crlf` has a value such as `auto`;
/// any value counts here. `None` if the attributes cannot be read.
pub(super) fn line_endings_guessed(
    repo: &gix::Repository,
    index: &gix::index::State,
    read: &[(BString, Mode)],
) -> Option<bool> {
    let mut files = read.iter().filter(|(_, mode)| *mode != Mode::SYMLINK);
    let config = repo.config_snapshot();
    let set = config.string("core.autocrlf").is_some();
    let off = config.boolean("core.autocrlf") == Some(false);
    if set && !off {
        return Some(files.next().is_some());
    }
    let source = gix::worktree::stack::state::attributes::Source::WorktreeThenIdMapping;
    let mut stack = repo.attributes_only(index, source).ok()?;
    let mut matches = stack.selected_attribute_matches(["text", "crlf"]);
    for (path, mode) in files {
        let platform = stack.at_entry(path.as_bstr(), Some(*mode)).ok()?;
        platform.matching_attributes(&mut matches);
        let valued = |found: gix::attrs::search::Match<'_>| {
            matches!(found.assignment.state, gix::attrs::StateRef::Value(_))
        };
        if matches.iter_selected().any(valued) {
            return Some(true);
        }
    }
    Some(false)
}
