//! Check Git's load-time conditions before a command can look up objects.
//! Ref-only and index-only reads such as `ls-files --stage` skip this.
//! `cat-file -s` and `show` look up trees and blobs. A log walk can stay entirely
//! in the commit graph, but formatting commit text needs object data.
//! Diff can read attributes from the index, and submodule describe uses
//! the child's object database. Only the pack trailer is read to match it to its
//! index. Git does not verify the index's own checksum at open time.

use std::fs::{self, File};
use std::io::{ErrorKind, Read as _, Seek as _, SeekFrom};
use std::path::Path;

use gix::Repository;
use gix::odb::pack::multi_index;

const FANOUT_BYTES: usize = 256 * 4;
const SHA1_BYTES: u64 = 20;

pub(super) fn check(repo: &Repository) -> Option<()> {
    let dir = repo.common_dir().join("objects/pack");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Some(()),
        Err(_) => return None,
    };
    if repo
        .config_snapshot()
        .boolean("core.multiPackIndex")
        .unwrap_or(true)
    {
        check_midx(&dir)?;
    }
    for entry in entries {
        let path = entry.ok()?.path();
        if path.extension().is_some_and(|ext| ext == "idx") && path.with_extension("pack").is_file()
        {
            check_idx(&path)?;
        }
    }
    Some(())
}

/// `load_multi_pack_index_one` checks the chunk table, pack names and
/// required chunk sizes. gix checks those while opening its mapped view.
/// Git 2.44 accepts v1, the format written by both versions by default.
fn check_midx(dir: &Path) -> Option<()> {
    let path = dir.join("multi-pack-index");
    let metadata = match path.metadata() {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            // Git 2.56 also loads incremental indexes. gix ignores chains.
            let chain = dir.join("multi-pack-index.d/multi-pack-index-chain");
            return match chain.metadata() {
                Ok(meta) if meta.is_file() && meta.len() == 0 => Some(()),
                Err(err) if err.kind() == ErrorKind::NotFound => Some(()),
                _ => None,
            };
        }
        Err(_) => return None,
    };
    if !metadata.is_file() {
        return None;
    }
    let mut file = File::open(&path).ok()?;
    let header = read::<12>(&mut file)?;
    for _ in 0..header[6] {
        let entry = read::<12>(&mut file)?;
        // Git requires 4-byte chunk alignment.
        if entry[11] % 4 != 0 {
            return None;
        }
    }
    let index = multi_index::File::at(path, Some(1 << 20)).ok()?;
    if index.object_hash() != gix::hash::Kind::Sha1 {
        return None;
    }
    for name in index.index_names() {
        if name.file_name()? != name.as_os_str() || name.extension()? != "idx" {
            return None;
        }
        let idx = dir.join(name);
        if !idx.is_file() || !idx.with_extension("pack").is_file() {
            return None;
        }
    }
    Some(())
}

/// `open_pack_index` and `load_idx` check the signature, fanout and
/// length. A file without the v2 magic is parsed as a v1 index.
fn check_idx(path: &Path) -> Option<()> {
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let prefix = read::<8>(&mut file)?;
    let mut fanout = [0; FANOUT_BYTES];
    let version_two = prefix[..4] == [0xff, b't', b'O', b'c'];
    let remaining = if version_two {
        if prefix[4..] != 2_u32.to_be_bytes() {
            return None;
        }
        &mut fanout[..]
    } else {
        fanout[..8].copy_from_slice(&prefix);
        &mut fanout[8..]
    };
    file.read_exact(remaining).ok()?;
    let mut count = 0;
    for &word in fanout.as_chunks::<4>().0 {
        let next = u64::from(u32::from_be_bytes(word));
        if next < count {
            return None;
        }
        count = next;
    }
    let base = u64::try_from(FANOUT_BYTES).ok()? + 2 * SHA1_BYTES;
    let len = metadata.len();
    if version_two {
        let min = base + 8 + count * (SHA1_BYTES + 8);
        (min..=min + count.saturating_sub(1) * 8).contains(&len)
    } else {
        len == base + count * (SHA1_BYTES + 4)
    }
    .then_some(())?;
    // open_packed_git_1 compares the pack trailer to the first of the
    // two hashes at the end of either index format.
    file.seek(SeekFrom::End(-40)).ok()?;
    let expected = read::<20>(&mut file)?;
    let mut pack = File::open(path.with_extension("pack")).ok()?;
    pack.seek(SeekFrom::End(-20)).ok()?;
    (read::<20>(&mut pack)? == expected).then_some(())
}

fn read<const N: usize>(file: &mut File) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}
