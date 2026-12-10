//! The worktree's .git must name the same repository for Git and gix.
//! Follow setup.c's `read_gitfile_gently`, `validate_headref` and `is_git_directory`
//! for the regular-file layouts we support.

use std::fs::{self, File};
use std::io::{ErrorKind, Read as _};
use std::path::Path;

const GITFILE_LIMIT: u64 = 1 << 20;

pub(super) fn supported(repo: &gix::Repository) -> bool {
    validate(repo).is_some()
}

fn validate(repo: &gix::Repository) -> Option<()> {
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
    let common = match common_file.symlink_metadata() {
        Ok(_) => git_dir.join(pointer(&read_regular(&common_file, GITFILE_LIMIT)?)?),
        Err(error) if error.kind() == ErrorKind::NotFound => git_dir,
        Err(_) => return None,
    };
    if !same_directory(&common, repo.common_dir()) {
        return None;
    }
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
    Some(())
}

fn read_regular(path: &Path, max: u64) -> Option<String> {
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > max {
        return None;
    }
    let mut data = String::new();
    let len = File::open(path)
        .ok()?
        .take(max + 1)
        .read_to_string(&mut data)
        .ok()?;
    (len as u64 == metadata.len()).then_some(data)
}

fn trim_eol(text: &str) -> &str {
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
    left == right
        || fs::canonicalize(left)
            .is_ok_and(|path| fs::canonicalize(right).is_ok_and(|other| path == other))
}
