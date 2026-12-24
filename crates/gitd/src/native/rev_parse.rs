//! Resolve the permitted rev-parse pieces before returning any output.

use std::path::Path;

use gitd_proto::form::{Rev, RevParsePart};

use super::revision::{absent, resolve};

pub(super) fn revision(rev: &Rev, repo: &gix::Repository) -> Option<Vec<u8>> {
    let id = resolve(repo, rev)?;
    Some(format!("{id}\n").into_bytes())
}

pub(super) fn answer(
    parts: &[RevParsePart],
    repo: &gix::Repository,
    cwd: &Path,
) -> Option<Vec<u8>> {
    let top = repo.workdir()?;
    if !canonical_spelling(cwd)? || super::in_git_directory(cwd, top) {
        return None;
    }
    // git goes to the top of the work tree and calls the repository `.git`
    // there, unless a `.git` file or `commondir` names it by a path. Asked
    // from below, it writes the whole path of the git directory, but the way
    // up to the common one.
    let dot_git = top.join(".git");
    let below = cwd.strip_prefix(top).ok()?;
    let up = "../".repeat(below.iter().count());
    let mut stdout = Vec::new();
    for part in parts {
        let line = match part {
            RevParsePart::Rev(rev) => resolve(repo, rev)?.to_string().into(),
            RevParsePart::ShowToplevel => absolute(top)?,
            RevParsePart::GitDir if up.is_empty() && repo.git_dir() == dot_git => ".git".into(),
            RevParsePart::GitDir | RevParsePart::AbsoluteGitDir => absolute(repo.git_dir())?,
            RevParsePart::GitCommonDir if repo.common_dir() == dot_git => {
                // git writes the whole path where a `commondir` names even
                // `.git` itself, and below the top under `core.worktree`.
                let named = repo.refs.common_dir().is_some();
                let moved = repo.config_snapshot().string("core.worktree").is_some();
                (!named && (up.is_empty() || !moved))
                    .then(|| format!("{up}.git"))?
                    .into()
            }
            RevParsePart::GitCommonDir | RevParsePart::AbsoluteGitCommonDir => {
                absolute(repo.common_dir())?
            }
            RevParsePart::ShowCdup => up.clone().into(),
            RevParsePart::ShowPrefix => {
                let names = below
                    .iter()
                    .map(|name| Some(format!("{}/", name.to_str()?)));
                names.collect::<Option<String>>()?.into()
            }
            RevParsePart::ShowSuperprojectWorkingTree => {
                // git asks the repository around this one, if there is any,
                // and prints nothing if there is none.
                let outside = |dir: &Path| absent(&dir.join(".git")) && !super::is_repository(dir);
                top.ancestors().skip(1).all(outside).then_some(())?;
                continue;
            }
            RevParsePart::IsInsideWorkTree => "true".into(),
            RevParsePart::IsBareRepository => "false".into(),
        };
        stdout.extend::<Vec<u8>>(line);
        stdout.push(b'\n');
    }
    Some(stdout)
}

/// The path as git prints it when it writes a whole one.
fn absolute(path: &Path) -> Option<Vec<u8>> {
    #[cfg(unix)]
    let path = std::fs::canonicalize(path).ok()?;
    // gix leaves the `.` and `..` of `commondir` in the path.
    #[cfg(windows)]
    let path = gix::path::normalize_and_clean(path.into(), Path::new(""))?;
    // Git for Windows preserves the components of an already absolute
    // path. Leave aliases, UNC and device paths to Git.
    #[cfg(windows)]
    if !canonical_spelling(&path)? {
        return None;
    }
    let bytes = gix::path::into_bstr(path).ok()?;
    Some(
        gix::path::to_unix_separators_on_windows(bytes)
            .into_owned()
            .into(),
    )
}

/// Aliases can change Git discovery or the path printed by getcwd.
fn canonical_spelling(path: &Path) -> Option<bool> {
    let canonical = std::fs::canonicalize(path).ok()?;
    #[cfg(windows)]
    {
        let path = path.to_str()?;
        let canonical = canonical.to_str()?.strip_prefix(r"\\?\")?;
        if path.as_bytes().get(1) != Some(&b':') || path.encode_utf16().count() >= 260 {
            return None;
        }
        Some(
            canonical.get(..2)?.eq_ignore_ascii_case(path.get(..2)?)
                && Path::new(canonical.get(2..)?) == Path::new(path.get(2..)?),
        )
    }
    #[cfg(unix)]
    Some(canonical.as_os_str() == path.as_os_str())
}
