//! Git for Windows records a real link's target length, which Rust's
//! Windows metadata reports as zero. Validate links before gix walks the
//! tree, while falling back cheaply for links whose index stat is stale.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Read as _;
use std::os::windows::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};

use gix::index::entry::{Flags, Mode, Stat};
use gix::status::plumbing::SymlinkCheck;

use crate::native::objects::Judged;

pub(super) fn checked<'a>(
    judged: &Judged<'_>,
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

    let repo = judged.repo();
    let mut checked = index.clone();
    let stat_options = repo.stat_options().ok()?;
    let symlinks = repo.filesystem_options().ok()?.symlink;
    let mut paths = SymlinkCheck::new(repo.workdir()?.to_owned());
    let mut checked_packs = false;
    for (entry, name) in checked.entries_mut_with_paths() {
        if entry.mode != Mode::SYMLINK {
            continue;
        }
        let relative = gix::path::from_bstr(name).ok()?;
        let path = paths.verified_path(&*relative).ok()?;
        let (now, target) = link_stat(path, symlinks)?;
        if !now.matches(&entry.stat, stat_options) {
            return None;
        }
        if now.is_racy(index.timestamp(), stat_options) {
            #[cfg(feature = "status-profile")]
            gix::trace::info!({ ?path }, "compare racy Windows link");
            // ce_modified_check_fs reads the target of a real link, or
            // converts the file as a blob for a core.symlinks=false checkout.
            let bytes = match target {
                Some(target) => {
                    gix::path::to_unix_separators_on_windows(gix::path::into_bstr(target).ok()?)
                        .into_owned()
                }
                None => plain_target(judged, index, name, path, now.size)?,
            };
            let objects = judged.judge()?;
            if !checked_packs {
                crate::native::pack_index::check(repo)?;
                checked_packs = true;
            }
            if objects.stat(entry.id)?.size() != u64::try_from(bytes.len()).ok()?
                || objects.blob(entry.id)?.data.as_slice() != bytes.as_slice()
            {
                return None;
            }
        }
        // Only the tracked scan consumes this bit. The request-local copy
        // leaves the on-disk index and dirwalk's classification alone.
        entry.flags.insert(Flags::FSMONITOR_VALID);
    }
    Some(Cow::Owned(checked))
}

/// Under core.symlinks=false Git treats a racy checkout as a regular file.
fn plain_target(
    judged: &Judged<'_>,
    index: &gix::index::State,
    name: &gix::bstr::BStr,
    path: &Path,
    size: u32,
) -> Option<gix::bstr::BString> {
    if size >= 260 {
        return None;
    }
    let read = [(name.to_owned(), Mode::SYMLINK)];
    super::rules::attribute_files_quiet(judged, index, &read)?;
    super::conversions::settled(judged, index, &read, &BTreeMap::new())?;
    // The only remaining conversion, CRLF, preserves a path with no newline.
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(260)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() == usize::try_from(size).ok()?
        && !bytes.iter().any(|b| matches!(b, b'\r' | b'\n')))
    .then(|| bytes.into())
}

fn link_stat(path: &Path, symlinks: bool) -> Option<(Stat, Option<PathBuf>)> {
    const REPARSE_POINT: u32 = 0x400;
    let metadata = path.symlink_metadata().ok()?;
    let (size, target) = if metadata.is_symlink() {
        let target = path.read_link().ok()?;
        // mingw's normalize_ntpath() also normalizes NT prefixes. Restrict
        // this comparison to relative targets, where slash conversion
        // preserves the UTF-8 length. Git's reparse decoder uses MAX_PATH.
        if target.has_root() || matches!(target.components().next(), Some(Component::Prefix(_))) {
            return None;
        }
        let text = target.to_str()?;
        if text.is_empty() || text.len() >= 260 || text.contains('\0') {
            return None;
        }
        (u32::try_from(text.len()).ok()?, Some(target))
    } else if !symlinks && metadata.is_file() && metadata.file_attributes() & REPARSE_POINT == 0 {
        // entry.c writes the raw target as a regular file in this mode.
        let len = u32::try_from(metadata.len()).ok()?;
        ((len > 0).then_some(len)?, None)
    } else {
        return None;
    };
    let mut stat = Stat::from_fs(&metadata.into()).ok()?;
    stat.size = size;
    Some((stat, target))
}
