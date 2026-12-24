//! Untracked paths as git lists them (`dir.c`, `wt-status.c`), from the
//! untracked files and repositories gix found one by one.
//!
//! git lists a file by itself only below a directory the index has entries
//! in. With `-unormal` anything else is listed as the topmost directory
//! without entries, once; a directory under the name of an index entry,
//! which is what a file that became a directory is, is not listed at all
//! (`index_name_is_other`). gix folds directories by other rules, so it is
//! asked for every file and the folding is done here.

use std::collections::HashSet;
use std::path::Path;

use gix::bstr::{BString, ByteSlice as _};

/// `None` if the git directory is itself among the files, in the work tree
/// under another name than `.git`: git may list the lock it holds there.
pub(in crate::native) fn git_dir_unlisted(repo: &gix::Repository) -> Option<()> {
    let (git_dir, top) = (repo.git_dir(), repo.workdir()?);
    let skipped = |dir: &Path| dir.ends_with(".git") && !top.starts_with(dir);
    let unlisted = git_dir.ancestors().any(skipped)
        || !(git_dir.canonicalize().ok()?).starts_with(top.canonicalize().ok()?);
    unlisted.then_some(())
}

/// The lines for `found`, sorted. `None` if a repository holds index
/// entries, or, with `core.ignoreCase`, if a name differs from one in the
/// index in case only: what git does then depends on the file system.
pub(in crate::native) fn listed(
    index: &gix::index::State,
    found: Vec<BString>,
    fold: bool,
    ignore_case: bool,
) -> Option<Vec<BString>> {
    let folded_names = (ignore_case && !found.is_empty()).then(|| {
        let mut names = HashSet::new();
        for entry in index.entries() {
            let path = entry.path(index).to_str_lossy().to_lowercase();
            let dirs = path
                .match_indices('/')
                .filter_map(|(slash, _)| path.get(..=slash).map(str::to_owned));
            names.extend(dirs);
            names.insert(path);
        }
        names
    });
    lines(found, fold, |name| {
        let exact = match name.strip_suffix(b"/") {
            Some(_) => index.prefixed_entries(name.as_bstr()).is_some(),
            None => index.entry_by_path(name.as_bstr()).is_some(),
        };
        let agree = folded_names
            .as_ref()
            .is_none_or(|names| names.contains(&name.to_str_lossy().to_lowercase()) == exact);
        agree.then_some(exact)
    })
}

/// `has` says whether the index has a path, or entries in a directory
/// given with its slash; `None` from it is `None` here.
fn lines(
    found: Vec<BString>,
    fold: bool,
    has: impl Fn(&[u8]) -> Option<bool>,
) -> Option<Vec<BString>> {
    let mut paths = Vec::with_capacity(found.len());
    for path in found {
        let mut dirs = path.find_iter(b"/").map(|slash| &path[..=slash]);
        let untracked_dir = dirs.find_map(|dir| match has(dir) {
            Some(true) => None,
            Some(false) => Some(Some(dir)),
            None => Some(None),
        });
        let listed = match untracked_dir {
            Some(None) => return None,
            Some(Some(dir)) if fold => dir,
            // A tracked path, or a repository with tracked files in it.
            None if path.ends_with(b"/") || has(&path)? => return None,
            Some(Some(_)) | None => &path[..],
        };
        let shadowed = match listed.strip_suffix(b"/") {
            Some(name) => has(name)?,
            None => false,
        };
        if !shadowed {
            paths.push(BString::from(listed));
        }
    }
    paths.sort_unstable();
    paths.dedup();
    Some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index has these paths.
    const INDEX: &[&str] = &["a.txt", "dir/c.txt", "dir/sub/d.txt", "was-file"];

    fn has(name: &[u8]) -> bool {
        let name = std::str::from_utf8(name).unwrap();
        if name.ends_with('/') {
            INDEX.iter().any(|path| path.starts_with(name))
        } else {
            INDEX.contains(&name)
        }
    }

    fn listed(found: &[&str], fold: bool) -> Option<Vec<String>> {
        let found = found.iter().map(|&path| BString::from(path)).collect();
        let lines = lines(found, fold, |name| Some(has(name)))?;
        Some(lines.into_iter().map(|line| line.to_string()).collect())
    }

    #[test]
    fn files_fold_into_the_topmost_directory_without_tracked_files() {
        let found = [
            "new.txt",
            "dir/new.txt",
            "dir/sub/left.txt",
            "dir/fresh/one.txt",
            "dir/fresh/deep/two.txt",
            "fresh/deep/two.txt",
            "fresh/one.txt",
            "fresh/nested/",
            "dir/nested/",
            "b/x",
            "a/x",
        ];
        let folded = [
            "a/",
            "b/",
            "dir/fresh/",
            "dir/nested/",
            "dir/new.txt",
            "dir/sub/left.txt",
            "fresh/",
            "new.txt",
        ];
        assert_eq!(listed(&found, true).unwrap(), folded);
        let mut every = found.map(str::to_owned);
        every.sort_unstable();
        assert_eq!(listed(&found, false).unwrap(), every);
    }

    #[test]
    fn a_directory_named_like_an_index_entry_is_not_listed() {
        let found = ["was-file/inside.txt", "was-file/deep/in.txt", "new.txt"];
        assert_eq!(listed(&found, true).unwrap(), ["new.txt"]);
        let mut every = found.map(str::to_owned);
        every.sort_unstable();
        assert_eq!(listed(&found, false).unwrap(), every);
    }

    #[test]
    fn what_the_index_also_has_is_left_to_git() {
        assert_eq!(listed(&["a.txt"], true), None);
        assert_eq!(
            listed(&["dir/sub/"], false),
            None,
            "a repository with tracked files"
        );
        let unsure = |name: &[u8]| (name != b"Dir/").then_some(false);
        let found = vec![BString::from("Dir/new.txt")];
        assert_eq!(lines(found, true, unsure), None);
    }
}
