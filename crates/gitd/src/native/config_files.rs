//! Whether gix read the same configuration files as git, in the same order,
//! and git read them without a word on stderr.
//!
//! Places where they part:
//!
//! - include sections: git takes `[Include]` and `[includeif "…"]` in any
//!   case, gix only `include` and `includeIf` as spelled;
//! - mixed subsection syntax: git reads `[remote.origin "sub"]` as the
//!   subsection `origin.sub` of `remote`; gix keeps `remote.origin` apart;
//! - the system and global files: git reads each it is given, gix skips a
//!   path it has read already (`GIT_CONFIG_SYSTEM=$HOME/.gitconfig`);
//! - files that exist but cannot be read (a directory, no permission, a
//!   loop of symbolic links): git warns or dies, gix passes over them;
//! - `includeIf`: gix compares a condition with other values than git in
//!   places. `include_condition` says what git decides, or that it cannot
//!   tell, and the sections gix read say what gix did. A file only git reads
//!   makes no difference if it is missing or has only comments;
//! - several `path`s in one include section: gix reads the files in reverse;
//! - a file in UTF-16 or the like: git dies at its first bytes, gix skips
//!   the byte order mark.
//!
//! A missing file, or a symbolic link to nothing, is skipped by both, and
//! `config.worktree` is looked at only when `extensions.worktreeConfig` is
//! on. Git does not open the target of an `includeIf` that does not hold,
//! but it must be readable or missing too: a client that sends no `PWD` can
//! hide that it holds, and what gix passes over leaves no section to tell.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use gix::bstr::ByteSlice as _;
use gix::config::Source;
use gix::config::file::SectionRef;
use unicode_bom::Bom;

use super::include_condition::Conditions;

pub(super) fn read_as_git(repo: &gix::Repository, conditions: &Conditions<'_>) -> bool {
    let config = repo.config_snapshot();
    let sections: Vec<SectionRef<'_>> = config.plumbing().sections().collect();
    let worktree_config = config.boolean("extensions.worktreeConfig").unwrap_or(false);
    sections.iter().all(section_spelled_for_gix)
        && base_files_distinct()
        && base_files().iter().all(|path| read_alike(path, true))
        && read_alike(&repo.common_dir().join("config"), true)
        && (!worktree_config || read_alike(&repo.git_dir().join("config.worktree"), true))
        && includes_agree(conditions, &sections)
}

/// gix read the files git reads for every include section. What gix includes
/// comes right after the section, one level deeper.
fn includes_agree(conditions: &Conditions<'_>, sections: &[SectionRef<'_>]) -> bool {
    sections.iter().enumerate().all(|(index, section)| {
        let targets = include_targets(section);
        let target = match targets.as_deref() {
            Some([]) => return true,
            Some([target]) => target,
            _ => return false,
        };
        let below = |next: &SectionRef<'_>| next.meta().level > section.meta().level;
        let included = sections.get(index + 1).is_some_and(below);
        let header = section.header();
        let holds = match (header.name().as_bytes(), header.subsection_name()) {
            (b"include", None) => Some(true),
            (b"includeIf", Some(condition)) => conditions.hold(condition),
            _ => Some(false),
        };
        match holds {
            Some(true) => read_alike(target, included),
            Some(false) => !included && readable_or_missing(target),
            None => false,
        }
    })
}

/// git reads the file at `path`, if there is one, without a word, and gix
/// has all it says: gix has `seen` sections of it, or there are none.
fn read_alike(path: &Path, seen: bool) -> bool {
    let limit = if seen { 4 } else { u64::MAX };
    let alike = |file: File| {
        let mut text = Vec::new();
        file.take(limit).read_to_end(&mut text).is_ok()
            && matches!(Bom::from(&*text), Bom::Null | Bom::Utf8)
            && (seen || only_comments(&text))
    };
    match std::fs::metadata(path) {
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        Ok(meta) => meta.is_file() && File::open(path).is_ok_and(alike),
    }
}

fn only_comments(text: &[u8]) -> bool {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    text.split(|&byte| byte == b'\n').all(|line| {
        let mut rest = line.iter().skip_while(|byte| b" \t\r".contains(byte));
        rest.next().is_none_or(|byte| b"#;".contains(byte))
    })
}

/// A section has the same name and include behavior in git and gix.
fn section_spelled_for_gix(section: &SectionRef<'_>) -> bool {
    let name = section.header().name();
    let differs =
        |spelled: &str| name.eq_ignore_ascii_case(spelled.as_bytes()) && name != spelled.as_bytes();
    // For legacy [section.subsection], gix already splits off the dot.
    !name.contains(&b'.') && !differs("include") && !differs("includeIf")
}

fn env(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name)
}

/// The system and global files, as gix finds them (the daemon's
/// environment is the request's).
fn base_files() -> Vec<PathBuf> {
    [
        Source::GitInstallation,
        Source::System,
        Source::Git,
        Source::User,
    ]
    .into_iter()
    .filter_map(|source| source.storage_location(&mut env))
    .collect()
}

/// git reads the system file, then the global ones: the one
/// `GIT_CONFIG_GLOBAL` names, or the XDG file and `~/.gitconfig`. None of
/// those may be a path gix has read before.
fn base_files_distinct() -> bool {
    let system = [Source::System, Source::GitInstallation]
        .into_iter()
        .filter_map(|source| source.storage_location(&mut env));
    let mut paths: Vec<PathBuf> = Vec::new();
    for path in system {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let global: Vec<PathBuf> = match env("GIT_CONFIG_GLOBAL") {
        Some(path) => vec![path.into()],
        None => [Source::Git, Source::User]
            .into_iter()
            .filter_map(|source| source.storage_location(&mut env))
            .collect(),
    };
    for path in global {
        if paths.contains(&path) {
            return false;
        }
        paths.push(path);
    }
    true
}

/// The files the `path` values of an include section name, resolved as
/// git resolves them: `~/` from the home directory, a relative path from
/// the including file's directory. `None` if one cannot be resolved.
fn include_targets(section: &SectionRef<'_>) -> Option<Vec<PathBuf>> {
    let name = section.header().name();
    if name != "include" && name != "includeIf" {
        return Some(Vec::new());
    }
    let mut targets = Vec::new();
    for value in section.values("path") {
        let value = gix::path::from_bstring(value).ok()?;
        let target = if let Ok(rest) = value.strip_prefix("~") {
            env("HOME").map(PathBuf::from)?.join(rest)
        } else if value.is_absolute() {
            value
        } else {
            section.meta().path.as_deref()?.parent()?.join(value)
        };
        targets.push(target);
    }
    Some(targets)
}

/// A regular file that opens, or nothing at all.
pub(super) fn readable_or_missing(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        Ok(meta) => meta.is_file() && File::open(path).is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_names_and_includes_must_agree() {
        let text = "[include]\n\tpath = a\n[includeIf \"onbranch:x\"]\n\tpath = b\n[remote.origin.sub]\n[remote \"origin.sub\"]\n";
        let file = gix::config::File::try_from(text).unwrap();
        assert!(file.sections().all(|s| section_spelled_for_gix(&s)));
        for text in [
            "[Include]\n",
            "[INCLUDE]\n",
            "[includeif \"onbranch:x\"]\n",
            "[IncludeIf \"x\"]\n",
            "[remote.origin \"sub\"]\n",
        ] {
            let file = gix::config::File::try_from(text).unwrap();
            assert!(
                !file.sections().all(|s| section_spelled_for_gix(&s)),
                "{text}"
            );
        }
    }

    #[test]
    fn files_read_by_git_and_gix_alike() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        for (text, unseen, seen) in [
            (&b""[..], true, true),
            (b" # a\n\t; b\r\n\n#", true, true),
            (b"[a]\nk = v\n", false, true),
            (b"[a\n", false, true),
            (b"\x0c\n", false, true),
            (b"\xef\xbb\xbf[a]\n", false, true),
            (b"\xef\xbb\xbf# a\n", true, true),
            (b"\xff\xfe", false, false),
            (b"\xfe\xff[a]\n", false, false),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(read_alike(&file, false), unseen, "{text:?}");
            assert_eq!(read_alike(&file, true), seen, "{text:?}");
        }
    }

    #[test]
    fn only_regular_files_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(readable_or_missing(&file));
        assert!(readable_or_missing(&dir.path().join("missing")));
        assert!(!readable_or_missing(dir.path()));
        #[cfg(unix)]
        {
            let dangling = dir.path().join("dangling");
            std::os::unix::fs::symlink("nowhere", &dangling).unwrap();
            assert!(readable_or_missing(&dangling));
            let looped = dir.path().join("loop");
            std::os::unix::fs::symlink("loop", &looped).unwrap();
            assert!(!readable_or_missing(&looped));
        }
    }
}
