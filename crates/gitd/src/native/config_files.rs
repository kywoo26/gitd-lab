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
//! - `includeIf "gitdir:…"`: git matches the real path of the git dir
//!   (and one from the physical working directory), gix the path it found
//!   from the request's directory; they differ through a symbolic link or,
//!   on Windows, a short name such as `RUNNER~1`.
//!
//! A missing file, or a symbolic link to nothing, is skipped by both, and
//! only the files git opens are looked at: `config.worktree` when
//! `extensions.worktreeConfig` is on, and the targets of an `includeIf`
//! whose condition holds.

use std::path::{Path, PathBuf};

use gix::config::Source;
use gix::config::file::SectionRef;

pub(super) fn read_as_git(repo: &gix::Repository) -> bool {
    let config = repo.config_snapshot();
    let sections: Vec<SectionRef<'_>> = config.plumbing().sections().collect();
    let worktree_config = config.boolean("extensions.worktreeConfig").unwrap_or(false);
    sections.iter().all(section_spelled_for_gix)
        && gitdir_conditions_agree(repo, &sections)
        && base_files_distinct()
        && base_files().iter().all(|path| readable_or_missing(path))
        && readable_or_missing(&repo.common_dir().join("config"))
        && (!worktree_config || readable_or_missing(&repo.git_dir().join("config.worktree")))
        && includes_readable(repo, &sections)
}

/// Without `includeIf "gitdir…"` nothing to agree on; with one, the git dir
/// gix found must be its own real path, so both match the same text.
fn gitdir_conditions_agree(repo: &gix::Repository, sections: &[SectionRef<'_>]) -> bool {
    let conditional = sections.iter().any(|section| {
        let header = section.header();
        header.name() == "includeIf"
            && header
                .subsection_name()
                .is_some_and(|condition| condition.starts_with(b"gitdir"))
    });
    !conditional || is_real_path(repo.git_dir())
}

/// `path` is absolute and is what resolving its links and short names
/// gives, apart from Windows' `\\?\` prefix.
fn is_real_path(path: &Path) -> bool {
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    let real = real.to_string_lossy();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
    path.is_absolute() && path == Path::new(real)
}

/// Every include target git opens is readable or missing. Cheaply first:
/// every target any include section names. Only if one of those is neither
/// are the conditions of `includeIf` evaluated, as gix evaluated them for
/// the snapshot, to leave out the targets git does not open.
fn includes_readable(repo: &gix::Repository, sections: &[SectionRef<'_>]) -> bool {
    let mut all_readable = true;
    for section in sections {
        let Some(targets) = include_targets(section) else {
            return false;
        };
        all_readable &= targets.iter().all(|path| readable_or_missing(path));
    }
    all_readable
        || active_includes(repo).is_some_and(|paths| paths.iter().all(|p| readable_or_missing(p)))
}

/// The files the include sections of the configuration name, of
/// `includeIf` only those whose condition holds: gix resolves the includes
/// once more and reports each path it would read.
fn active_includes(repo: &gix::Repository) -> Option<Vec<PathBuf>> {
    use gix::config::file::includes;
    let home = env("HOME").map(PathBuf::from);
    let branch = repo.head_name().ok()?;
    let interpolate = gix::config::path::interpolate::Context {
        home_dir: home.as_deref(),
        ..Default::default()
    };
    let conditional = includes::conditional::Context {
        git_dir: Some(repo.git_dir()),
        branch_name: branch.as_ref().map(AsRef::as_ref),
    };
    let options = gix::config::file::init::Options {
        includes: includes::Options::follow(interpolate, conditional),
        ..Default::default()
    };
    let mut file = repo.config_snapshot().plumbing().clone();
    let mut paths = Vec::new();
    file.resolve_includes_with_observer(options, |path| paths.push(path.to_owned()))
        .ok()?;
    Some(paths)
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
