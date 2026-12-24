//! The worktree's .git must name the same repository for Git and gix.
//! Follow setup.c's `read_gitfile_gently`, `validate_headref` and `is_git_directory`
//! for the regular-file layouts we support.

use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Read as _};
use std::path::Path;

use gix::config::Source;

const GITFILE_LIMIT: u64 = 1 << 20;

/// The text of the `HEAD` of a layout git and gix see alike.
pub(super) fn supported_head(repo: &gix::Repository) -> Option<String> {
    let worktree = repo.workdir()?;
    let dot_git = worktree.join(".git");
    let git_dir = if dot_git.symlink_metadata().ok()?.is_dir() {
        dot_git
    } else {
        let file = read_regular(&dot_git, GITFILE_LIMIT)?;
        worktree.join(pointer(file.strip_prefix("gitdir: ")?)?)
    };
    if !same_directory(&git_dir, repo.git_dir()) {
        return None;
    }
    let head = read_regular(&git_dir.join("HEAD"), 255)?;
    let head = trim_eol(&head);
    let valid = if let Some(name) = head.strip_prefix("ref: ") {
        name.starts_with("refs/") && <&gix::refs::FullNameRef>::try_from(name).is_ok()
    } else {
        head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit())
    };
    if !valid {
        return None;
    }
    let common_file = git_dir.join("commondir");
    let (common, linked) = match common_file.symlink_metadata() {
        Ok(_) => (
            git_dir.join(pointer(&read_regular(&common_file, GITFILE_LIMIT)?)?),
            true,
        ),
        Err(error) if error.kind() == ErrorKind::NotFound => (git_dir, false),
        Err(_) => return None,
    };
    if !same_directory(&common, repo.common_dir()) {
        return None;
    }
    check_worktree(repo, linked)?;
    for name in ["objects", "refs"] {
        let path = common.join(name);
        if !path.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        #[cfg(unix)]
        rustix::fs::access(&path, rustix::fs::Access::EXEC_OK).ok()?;
        #[cfg(windows)]
        fs::read_dir(path).ok()?;
    }
    Some(head.to_owned())
}

fn check_worktree(repo: &gix::Repository, linked: bool) -> Option<()> {
    let config = repo.config_snapshot();
    let file = config.plumbing();
    // The format is read from the common config alone. Only then does
    // setup.c read core.bare and core.worktree from config.worktree.
    let per_worktree = file
        .boolean_filter("extensions.worktreeConfig", |section| {
            section.source == Source::Local && section.level == 0
        })
        .ok()?
        .unwrap_or(false);
    let setup = |section: &gix::config::file::Metadata| {
        section.level == 0
            && match section.source {
                Source::Local => per_worktree || !linked,
                Source::Worktree => per_worktree,
                _ => false,
            }
    };
    // gix determines bareness before loading config.worktree.
    if per_worktree && file.boolean_filter("core.bare", setup).ok()? == Some(true) {
        return None;
    }
    let Ok(raw) = file.raw_value_filter("core.worktree", setup) else {
        return Some(());
    };
    if raw.is_empty() {
        return None;
    }
    // Git enters the git dir before applying a relative core.worktree.
    // Resolve the original spelling, so an invalid intermediate component
    // or a symlink followed by ".." isn't erased by gix's normalization.
    let path = repo.git_dir().join(gix::path::from_bstring(raw).ok()?);
    check_parent_components(&path)?;
    if !fs::metadata(&path).ok()?.is_dir() {
        return None;
    }
    #[cfg(unix)]
    rustix::fs::access(&path, rustix::fs::Access::EXEC_OK).ok()?;
    #[cfg(windows)]
    fs::read_dir(&path).ok()?;
    same_directory(&path, repo.workdir()?).then_some(())
}

fn check_parent_components(path: &Path) -> Option<()> {
    // Win32 can collapse ".." before checking the component it removes.
    // Git also walks components itself when it canonicalizes a path.
    if cfg!(windows) {
        for (prefix, component) in path.ancestors().skip(1).zip(path.components().rev()) {
            if component == std::path::Component::ParentDir && !fs::metadata(prefix).ok()?.is_dir()
            {
                return None;
            }
        }
    }
    Some(())
}

pub(super) fn read_regular(path: &Path, max: u64) -> Option<String> {
    read_known(path, &path.symlink_metadata().ok()?, max)
}

/// `read_regular` where the caller has the `symlink_metadata` of `path`.
pub(super) fn read_known(path: &Path, metadata: &Metadata, max: u64) -> Option<String> {
    if !metadata.is_file() || metadata.len() > max {
        return None;
    }
    let mut data = String::new();
    let len = File::open(path)
        .ok()?
        .take(max + 1)
        .read_to_string(&mut data)
        .ok()?;
    (u64::try_from(len).ok()? == metadata.len()).then_some(data)
}

pub(super) fn trim_eol(text: &str) -> &str {
    text.trim_end_matches(['\r', '\n'])
}

fn pointer(text: &str) -> Option<&Path> {
    let text = trim_eol(text);
    // Git keeps the path's spaces. Leave padded paths to Git, including on
    // Windows where opening a path can discard its trailing spaces.
    (!text.is_empty() && text.trim() == text && !text.chars().any(char::is_control))
        .then(|| Path::new(text))
}

fn same_directory(left: &Path, right: &Path) -> bool {
    check_parent_components(left).is_some()
        && (left == right
            || fs::canonicalize(left)
                .is_ok_and(|path| fs::canonicalize(right).is_ok_and(|other| path == other)))
}
