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
//!   loop of symbolic links): git warns or dies, gix passes over them.
//!
//! - `includeIf`: gix compares a condition with other values than git in a
//!   linked worktree, on a branch that is a symbolic ref, or through a
//!   symbolic link. `include_condition` says what git decides, and the
//!   sections gix read say what gix did.
//!
//! A missing file, or a symbolic link to nothing, is skipped by both, and
//! only the files git opens are looked at: `config.worktree` when
//! `extensions.worktreeConfig` is on, and the targets of an `includeIf`
//! whose condition holds.

use std::path::{Path, PathBuf};

use gix::bstr::ByteSlice as _;
use gix::config::Source;
use gix::config::file::SectionRef;

use super::include_condition::Conditions;

pub(super) fn read_as_git(repo: &gix::Repository) -> bool {
    let config = repo.config_snapshot();
    let sections: Vec<SectionRef<'_>> = config.plumbing().sections().collect();
    let worktree_config = config.boolean("extensions.worktreeConfig").unwrap_or(false);
    sections.iter().all(section_spelled_for_gix)
        && base_files_distinct()
        && base_files().iter().all(|path| readable_or_missing(path))
        && readable_or_missing(&repo.common_dir().join("config"))
        && (!worktree_config || readable_or_missing(&repo.git_dir().join("config.worktree")))
        && includes_agree(repo, &sections)
}

/// gix read the files git reads for every include section, and each of them
/// is one git can read. What gix includes comes right after the section, one
/// level deeper, so a file git reads and gix has not is either one without
/// sections or one that gix passed over.
fn includes_agree(repo: &gix::Repository, sections: &[SectionRef<'_>]) -> bool {
    let conditions = Conditions::new(repo);
    sections.iter().enumerate().all(|(index, section)| {
        let Some(targets) = include_targets(section) else {
            return false;
        };
        let meta = section.meta();
        let below = |next: &SectionRef<'_>| next.meta().level > meta.level;
        let included = sections.get(index + 1).is_some_and(below);
        let header = section.header();
        let condition = header.subsection_name();
        let holds = match (header.name().as_bytes(), condition) {
            (b"include", None) => Some(true),
            (b"includeIf", Some(condition)) => conditions.hold(condition, meta.path.as_deref()),
            _ => Some(false),
        };
        let as_git = |path: &PathBuf| {
            let seen = included || condition.is_none();
            readable_or_missing(path) && (seen || without_sections(path))
        };
        match holds {
            Some(true) => targets.iter().all(as_git),
            Some(false) => !included,
            None => false,
        }
    })
}

/// A file that adds nothing to the configuration, or none at all.
fn without_sections(path: &Path) -> bool {
    match std::fs::read(path) {
        Ok(text) => gix::config::File::try_from(text.as_bstr())
            .is_ok_and(|file| file.sections().next().is_none()),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Git and gix apply multiple paths from a single include section in opposite order.
pub(super) fn includes_more_than_one(section: &SectionRef<'_>) -> bool {
    let header = section.header();
    let name = header.name();
    let includes = name.eq_ignore_ascii_case(b"include") || name.eq_ignore_ascii_case(b"includeif");
    includes && section.values("path").len() > 1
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
        Ok(meta) => meta.is_file() && std::fs::File::open(path).is_ok(),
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
