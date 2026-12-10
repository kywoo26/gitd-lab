//! The files git takes ignore rules and attributes from, as far as reading
//! them makes git write to stderr, and the conversions the attributes ask
//! for. gix reads the same files and says nothing, so a file git would
//! complain about is a state for git.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::index::entry::Mode;

/// `attr.h`: git ignores, with a warning, a longer line and a larger file.
const MAX_LINE: usize = 2048;
const MAX_FILE: u64 = 100 * 1024 * 1024;

/// Whether git opens every ignore file of a walk without a warning
/// (`dir.c`, `add_patterns`): each `.gitignore` among `walked`, the paths of
/// the index and what the walk found beside them, has to be a file that can
/// be read, or be gone. git does not follow a link there, and whether it
/// can open a directory of that name depends on the system.
pub(super) fn ignore_files_quiet(
    repo: &gix::Repository,
    walked: impl Iterator<Item = impl AsRef<[u8]>>,
) -> Option<()> {
    let workdir = repo.workdir()?;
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
                readable(&file, false)?;
            }
            from = end;
        }
    }
    Some(())
}

/// Git initializes the repository and user excludes for status even with -uno.
pub(super) fn standard_excludes_quiet(repo: &gix::Repository) -> Option<()> {
    readable(&repo.common_dir().join("info/exclude"), true)?;
    let named = repo.config_snapshot().trusted_path("core.excludesFile");
    if let Some(file) = named.ok()?.or_else(|| user_file("ignore")) {
        readable(&file, true)?;
    }
    Some(())
}

/// Whether git reads the attributes of the `read` files without a word
/// (`attr.c`, `read_attr`, `parse_attr_line`): the `.gitattributes` of
/// every directory above them, from the work tree or else from the index,
/// the repository's `info/attributes` and the user's file.
pub(super) fn attribute_files_quiet(
    repo: &gix::Repository,
    index: &gix::index::State,
    read: &[(BString, Mode)],
) -> Option<()> {
    if read.is_empty() {
        return Some(());
    }
    let workdir = repo.workdir()?;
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
        let lines = match readable(&file, false)? {
            Found::File(len) if len >= MAX_FILE => return None,
            Found::File(_) => std::fs::read(&file).ok()?,
            // git reads the file from the index when the work tree has none.
            Found::Nothing => match index.entry_by_path(name.as_bstr()) {
                None => continue,
                Some(entry) if entry.mode == Mode::SYMLINK => return None,
                Some(entry) => {
                    super::super::pack_index::check(repo)?;
                    repo.find_object(entry.id).ok()?.detach().data
                }
            },
        };
        // Only the top of the work tree may define macros.
        lines_quiet(&lines, dir.is_empty()).then_some(())?;
    }
    let named = repo.config_snapshot().trusted_path("core.attributesFile");
    let user = named.ok()?.or_else(|| user_file("attributes"));
    let info = repo.common_dir().join("info/attributes");
    for file in [Some(info), user].into_iter().flatten() {
        match readable(&file, true)? {
            Found::File(len) if len >= MAX_FILE => return None,
            Found::File(_) => lines_quiet(&std::fs::read(&file).ok()?, true).then_some(())?,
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

/// Whether git reads these attribute lines without a diagnostic: none is
/// too long, names an attribute outside `[-._0-9A-Za-z]` or in git's own
/// `builtin_` namespace, starts with `!`, or defines a macro where it may
/// not. A quoted pattern and a NUL are not followed here.
fn lines_quiet(lines: &[u8], macros: bool) -> bool {
    let blank = |byte: &u8| b" \t\r\n".contains(byte);
    let named = |name: &[u8]| {
        let plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._".contains(byte);
        !name.is_empty()
            && name[0] != b'-'
            && name.iter().all(plain)
            && !name.starts_with(b"builtin_")
    };
    let lines = lines.strip_prefix(b"\xef\xbb\xbf").unwrap_or(lines);
    !lines.contains(&0)
        && lines.split(|&byte| byte == b'\n').all(|line| {
            let mut words = line.split(blank).filter(|word| !word.is_empty());
            let Some(pattern) = words.next() else {
                return true;
            };
            if pattern[0] == b'#' {
                return true;
            }
            let pattern_quiet = match pattern.strip_prefix(b"[attr]") {
                Some(name) if !name.is_empty() => macros && named(name),
                _ => !matches!(pattern[0], b'!' | b'"'),
            };
            let attribute = |word: &[u8]| {
                let name = word.split(|&byte| byte == b'=').next().unwrap_or(word);
                named(
                    name.strip_prefix(b"-")
                        .or(name.strip_prefix(b"!"))
                        .unwrap_or(name),
                )
            };
            line.len() < MAX_LINE && pattern_quiet && words.all(attribute)
        })
}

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

#[cfg(test)]
mod tests {
    use super::lines_quiet;

    #[test]
    fn lines_git_reads_without_a_word() {
        let quiet: &[&str] = &[
            "",
            "\n\n",
            "# comment\n  # indented\n",
            "*.txt text eol=lf -diff !merge\n",
            "\u{feff}*.c diff=cpp\n",
            "a\\ b.txt binary\r\n",
            "\\!bang text\n",
            "[attr] text\n",
            "*.bin filter=lfs diff=lfs merge=lfs -text",
            "pattern-only\n",
            "*.x a.b_c-d=1=2\n",
        ];
        for lines in quiet {
            assert!(lines_quiet(lines.as_bytes(), false), "{lines:?}");
        }
        assert!(lines_quiet(b"[attr]binary -diff -merge -text\n", true));
        assert!(lines_quiet(&[b"a ", &[b'x'; 2045][..]].concat(), false));
    }

    #[test]
    fn lines_git_complains_about() {
        let loud: &[&str] = &[
            "* [\n",
            "!f text\n",
            "  !f text\n",
            "* -\n",
            "* --text\n",
            "* !\n",
            "* =lf\n",
            "* te/xt\n",
            "* builtin_objectmode=100644\n",
            "* \u{d55c}\n",
            "[attr]binary -diff\n",
            "\"quoted name\" text\n",
            "ok text\n* bad^name\n",
            "* text\0\n",
        ];
        for lines in loud {
            assert!(!lines_quiet(lines.as_bytes(), false), "{lines:?}");
        }
        assert!(!lines_quiet(b"[attr]-bad text\n", true));
        assert!(!lines_quiet(b"[attr]builtin_x text\n", true));
        assert!(!lines_quiet(&[b"a ", &[b'x'; 2046][..]].concat(), false));
    }
}
