//! Whether gix read the same configuration files as git, in the same order,
//! and git read them without a word on stderr.
//!
//! Three places where they part:
//!
//! - include sections: git takes `[Include]` and `[includeif "…"]` in any
//!   case, gix only `include` and `includeIf` as spelled;
//! - the system and global files: git reads each it is given, gix skips a
//!   path it has read already (`GIT_CONFIG_SYSTEM=$HOME/.gitconfig`);
//! - files that exist but cannot be read (a directory, no permission, a
//!   loop of symbolic links): git warns or dies, gix passes over them.
//!
//! A missing file, or a symbolic link to nothing, is skipped by both.

use std::path::{Path, PathBuf};

use gix::config::Source;
use gix::config::file::SectionRef;

pub(super) fn read_as_git(repo: &gix::Repository) -> bool {
    let config = repo.config_snapshot();
    let sections: Vec<SectionRef<'_>> = config.plumbing().sections().collect();
    sections.iter().all(include_spelled_for_gix)
        && base_files_distinct()
        && base_files().iter().all(|path| readable_or_missing(path))
        && [
            repo.common_dir().join("config"),
            repo.git_dir().join("config.worktree"),
        ]
        .iter()
        .all(|path| readable_or_missing(path))
        && sections.iter().all(|section| {
            include_targets(section)
                .is_some_and(|paths| paths.iter().all(|path| readable_or_missing(path)))
        })
}

/// A section git includes from is one gix includes from too.
fn include_spelled_for_gix(section: &SectionRef<'_>) -> bool {
    let name = section.header().name();
    let differs =
        |spelled: &str| name.eq_ignore_ascii_case(spelled.as_bytes()) && name != spelled.as_bytes();
    !differs("include") && !differs("includeIf")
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
fn readable_or_missing(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        Ok(meta) => meta.is_file() && std::fs::File::open(path).is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_sections_in_another_case_are_not_for_gix() {
        let text = "[include]\n\tpath = a\n[includeIf \"onbranch:x\"]\n\tpath = b\n[o]\n\tk = v\n";
        let file = gix::config::File::try_from(text).unwrap();
        assert!(file.sections().all(|s| include_spelled_for_gix(&s)));
        for text in [
            "[Include]\n",
            "[INCLUDE]\n",
            "[includeif \"onbranch:x\"]\n",
            "[IncludeIf \"x\"]\n",
        ] {
            let file = gix::config::File::try_from(text).unwrap();
            assert!(
                !file.sections().all(|s| include_spelled_for_gix(&s)),
                "{text}"
            );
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
