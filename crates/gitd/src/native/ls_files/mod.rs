//! Stage and untracked listings from the worktree root.
//!
//! 1. arguments: `form::LsFiles`, literal paths from the top of the work
//!    tree, or the untracked listing in `others`.
//! 2. repository: the call runs at the top of the work tree (elsewhere git
//!    prints names relative to the directory), and the index is one git reads
//!    as a plain list (`index`: verified, with extensions that change
//!    nothing, not split or sparse), in order, with entries of the modes a
//!    work tree has. The legacy newline form leaves unmerged entries to git.
//! 3. output: per entry in the index, in its order, `<mode> <id> <stage>`, a
//!    tab, and the raw path with NUL or a quoted path with a newline.

mod cache_tree;
mod ewah;
mod extensions;
pub(super) mod index;
mod others;
pub(super) use others::answer as others;
mod untracked;

use std::path::Path;

use gitd_proto::form::LsFiles;

use super::quote::end_record;

pub(super) fn answer(files: &LsFiles, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    if repo.workdir()? != cwd {
        return None;
    }
    let config = repo.config_snapshot();
    // Reading the index consults the file system monitor.
    if !super::status::unmonitored(&config) {
        return None;
    }
    let quote_high_bytes = match config.string("core.quotePath") {
        None => true,
        Some(_) => config.boolean("core.quotePath")?,
    };
    let index = index::read(repo)?;
    let mut previous: Option<(&[u8], u32)> = None;
    let mut out = Vec::new();
    for entry in index.entries() {
        let path: &[u8] = entry.path(&index).as_ref();
        let stage = entry.stage_raw();
        if previous.is_some_and(|before| before >= (path, stage)) {
            return None;
        }
        previous = Some((path, stage));
        let mode = entry.mode.bits();
        if ![0o100_644, 0o100_755, 0o120_000, 0o160_000].contains(&mode) {
            return None;
        }
        let below = |p: &str| p.len() > path.len() && inside(p.as_bytes(), path);
        if mode == 0o160_000 && files.paths.iter().any(|p| below(p)) {
            // git refuses a path inside a submodule.
            return None;
        }
        if !files.paths.iter().any(|p| inside(path, p.as_bytes())) {
            continue;
        }
        if stage != 0 && !files.nul {
            return None;
        }
        out.extend_from_slice(format!("{mode:06o} {} {stage}\t", entry.id).as_bytes());
        end_record(path, files.nul, quote_high_bytes, &mut out);
    }
    Some(out)
}

/// Whether `name` is `dir` or a path below it.
fn inside(name: &[u8], dir: &[u8]) -> bool {
    name.strip_prefix(dir)
        .is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_inside_itself_and_what_is_below_it() {
        assert!(inside(b"a", b"a"));
        assert!(inside(b"a/b", b"a"));
        assert!(!inside(b"ab", b"a"));
        assert!(!inside(b"a", b"a/b"));
        assert!(!inside(b"a.txt", b"a"));
    }
}
