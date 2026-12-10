//! `git diff --name-status -z --diff-filter=ADMR --`.
//!
//! 1. arguments: none to tell apart (`form::DiffNameStatus`).
//! 2. repository: settings that change the list (`supported`), a state in
//!    which gix compares the index with the work tree as `git diff` does
//!    (`status::unstaged`), and no file git would warn about
//!    (`refusing_line_endings`).
//! 3. output: a letter and a path per file that differs, each ended by a
//!    NUL, in the order of the index (`diff.c`, `diff_flush_raw`).

/// Between the index and the work tree a file is modified (`M`), deleted
/// (`D`) or of another type (`T`), which the filter drops. Nothing is added
/// or renamed there: that takes an intent-to-add entry, which is git's.
pub(super) fn answer(repo: &gix::Repository) -> Option<Vec<u8>> {
    let config = repo.config_snapshot();
    supported(&config).then_some(())?;
    let repo = refusing_line_endings(repo, &config)?;
    let mut out = Vec::new();
    for (path, letter) in super::status::unstaged(&repo)? {
        if matches!(letter, b'M' | b'D') {
            out.extend_from_slice(&[letter, 0]);
            out.extend_from_slice(&path);
            out.push(0);
        }
    }
    Some(out)
}

/// Not with:
///
/// - `diff.orderFile`, which orders the list, and without which git dies
///   if it is named;
/// - `diff.relative`, which leaves out what is not below the caller's
///   directory;
/// - what `status::worktree_supported` lists.
fn supported(config: &gix::config::Snapshot<'_>) -> bool {
    let ordered = config.string("diff.orderFile").is_some();
    let relative = config.boolean("diff.relative").unwrap_or(false);
    !ordered && !relative && super::status::worktree_supported(config)
}

/// `git diff` converts the files it reads and, unless `core.safecrlf` is
/// off, warns on stderr about one whose line endings a checkout would not
/// give back (`convert.c`, `check_global_conv_flags_eol`). gix makes the
/// same check and fails on it when the setting is `true`, so the handle
/// this returns has it set: such a file ends the comparison, and git runs.
fn refusing_line_endings(
    repo: &gix::Repository,
    config: &gix::config::Snapshot<'_>,
) -> Option<gix::Repository> {
    let mut repo = repo.clone();
    if config.boolean("core.safecrlf") != Some(false) {
        let mut config = repo.config_snapshot_mut();
        config.set_raw_value("core.safecrlf", "true").ok()?;
        config.commit().ok()?;
    }
    Some(repo)
}
