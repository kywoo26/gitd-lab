//! Git for Windows records a real link's target length, which Rust's
//! Windows metadata reports as zero. Validate links before gix walks the
//! tree, while falling back cheaply for links whose index stat is stale.

use std::borrow::Cow;
use std::os::windows::fs::MetadataExt as _;
use std::path::{Component, Path};

use gix::index::entry::{Flags, Mode, Stat};
use gix::status::plumbing::SymlinkCheck;

pub(super) fn checked<'a>(
    repo: &gix::Repository,
    index: &'a gix::index::State,
) -> Option<Cow<'a, gix::index::State>> {
    let _span = gix::trace::coarse!("gitd.windows_links");
    if !index
        .entries()
        .iter()
        .any(|entry| entry.mode == Mode::SYMLINK)
    {
        return Some(Cow::Borrowed(index));
    }

    let mut checked = index.clone();
    let stat_options = repo.stat_options().ok()?;
    let symlinks = repo.filesystem_options().ok()?.symlink;
    let mut paths = SymlinkCheck::new(repo.workdir()?.to_owned());
    for (entry, path) in checked.entries_mut_with_paths() {
        if entry.mode != Mode::SYMLINK {
            continue;
        }
        let relative = gix::path::from_bstr(path).ok()?;
        let path = paths.verified_path(&*relative).ok().or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), (&relative,symlinks)); None })?;
        let now = link_stat(path, symlinks).or_else(|| { use std::io::Write as _; let _ = writeln!(std::io::stderr().lock(), "diag {}:{} {:?}", file!(), line!(), (&relative,symlinks)); None })?;
        if !now.matches(&entry.stat, stat_options) || now.is_racy(index.timestamp(), stat_options) {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr().lock(),"diag link {:?} stat {:?} expected {:?} racy {}", path, now, entry.stat, now.is_racy(index.timestamp(), stat_options));
            return None;
        }
        // Only the tracked scan consumes this bit. The request-local copy
        // leaves the on-disk index and dirwalk's classification alone.
        entry.flags.insert(Flags::FSMONITOR_VALID);
    }
    Some(Cow::Owned(checked))
}

fn link_stat(path: &Path, symlinks: bool) -> Option<Stat> {
    const REPARSE_POINT: u32 = 0x400;
    let metadata = path.symlink_metadata().ok()?;
    let size = if metadata.is_symlink() {
        let target = path.read_link().ok()?;
        // mingw's normalize_ntpath() also normalizes NT prefixes. Restrict
        // this comparison to relative targets, where slash conversion
        // preserves the UTF-8 length. Git's reparse decoder uses MAX_PATH.
        if target.has_root() || matches!(target.components().next(), Some(Component::Prefix(_))) {
            return None;
        }
        let target = target.to_str()?;
        if target.is_empty() || target.len() >= 260 || target.contains('\0') {
            return None;
        }
        u32::try_from(target.len()).ok()?
    } else if !symlinks && metadata.is_file() && metadata.file_attributes() & REPARSE_POINT == 0 {
        // entry.c writes the raw target as a regular file in this mode.
        let len = u32::try_from(metadata.len()).ok()?;
        (len > 0).then_some(len)?
    } else {
        return None;
    };
    let mut stat = Stat::from_fs(&metadata.into()).ok()?;
    stat.size = size;
    Some(stat)
}
