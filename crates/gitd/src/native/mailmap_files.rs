//! The mailmap files git opens for `log` and `show`.
//!
//! Both read the mailmap unless `log.mailmap` is off, even when what they
//! print has no name or address in it, and say on stderr (`error: unable to
//! open mailmap at ...`) of a file they cannot open.

/// Whether git opens every mailmap file without an error: `.mailmap` at the
/// top of the work tree (not followed if a symbolic link) and
/// `mailmap.file` (followed) each missing or a regular file that opens.
/// `mailmap.blob` is left to git.
pub(super) fn opens(repo: &gix::Repository) -> Option<()> {
    let config = repo.config_snapshot();
    let set = |key: &str| config.plumbing().string_implicit(key).is_some();
    if set("mailmap.blob") {
        return None;
    }
    let top = repo.workdir()?;
    let path = top.join(".mailmap");
    match path.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(meta) if meta.is_file() && std::fs::File::open(&path).is_ok() => {}
        _ => return None,
    }
    if set("mailmap.file") {
        let value = config.string("mailmap.file")?;
        let value = gix::path::from_bstring(value).ok()?;
        // git runs in the top of the work tree and expands `~/`.
        let path = match value.strip_prefix("~") {
            Ok(rest) => std::path::PathBuf::from(std::env::var_os("HOME")?).join(rest),
            Err(_) => top.join(value),
        };
        super::config_files::readable_or_missing(&path).then_some(())?;
    }
    Some(())
}

/// Whether `log.mailmap` leaves the mailmap on, as it is by default.
pub(super) fn on(repo: &gix::Repository) -> bool {
    repo.config_snapshot()
        .boolean("log.mailmap")
        .unwrap_or(true)
}
