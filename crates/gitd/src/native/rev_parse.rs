//! Resolve the permitted rev-parse pieces before returning any output.

use std::path::Path;

use gitd_proto::form::{Rev, RevParsePart};

use super::revision::{Take, resolve};

pub(super) fn head(repo: &gix::Repository) -> Option<Vec<u8>> {
    let id = resolve(repo, &Rev::Head, Take::Direct)?;
    Some(format!("{id}\n").into_bytes())
}

pub(super) fn answer(
    parts: &[RevParsePart],
    repo: &gix::Repository,
    cwd: &Path,
) -> Option<Vec<u8>> {
    if !canonical_spelling(cwd)? || super::in_git_directory(cwd, repo.workdir()?) {
        return None;
    }
    let mut stdout = Vec::new();
    for part in parts {
        let path = match part {
            RevParsePart::Head => {
                stdout.extend(head(repo)?);
                continue;
            }
            RevParsePart::ShowToplevel => repo.workdir()?,
            RevParsePart::AbsoluteGitDir => repo.git_dir(),
        };
        append_path(&mut stdout, path)?;
    }
    Some(stdout)
}

fn append_path(stdout: &mut Vec<u8>, path: &Path) -> Option<()> {
    #[cfg(unix)]
    let canonical = std::fs::canonicalize(path).ok()?;
    #[cfg(unix)]
    let path = canonical.as_path();
    // Git for Windows preserves the components of an already absolute
    // path. Leave aliases, UNC and device paths to Git.
    #[cfg(windows)]
    if !canonical_spelling(path)? {
        return None;
    }
    let bytes = gix::path::into_bstr(path).ok()?;
    stdout.extend_from_slice(&gix::path::to_unix_separators_on_windows(bytes));
    stdout.push(b'\n');
    Some(())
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
