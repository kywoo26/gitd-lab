//! The `UNTR` extension (the untracked cache) as git reads it
//! (`read_untracked_extension`).
//!
//! git drops a body it cannot make of it, and says on stderr that a bitmap
//! in it is corrupt. A body is let through when every step of reading it
//! succeeds and it ends where git's reading does.

use super::ewah;
use super::extensions::varint;

/// How deep the directories may go; git goes as deep as the body does.
const DEPTH: usize = 512;
/// The size of a `stat_data` on disk, of the part of the header before the
/// names, and the two ids that follow it.
const STAT: usize = 36;
const HEADER: usize = 2 * STAT + 4;
const IDS: usize = 2 * 20;

pub(super) fn check(data: &[u8]) -> Option<()> {
    // The body ends with a NUL that is not part of what is read.
    let (&0, body) = data.split_last()? else {
        return None;
    };
    let mut at = 0;
    let ident = varint(body, &mut at)?;
    at = at
        .checked_add(usize::try_from(ident).ok()?)
        .filter(|&at| at <= body.len())?;
    let fixed = at.checked_add(HEADER + IDS)?;
    // The name of the per-directory excludes file, and its NUL.
    let name = data.get(fixed..)?.iter().position(|&byte| byte == 0)?;
    at = fixed + name + 1;
    if at == body.len() {
        return Some(());
    }
    let directories = varint(body, &mut at)?;
    if at > body.len() || directories == 0 {
        return None;
    }
    let mut seen = 0;
    directory(body, &mut at, &mut seen, 0)?;
    if seen != directories {
        return None;
    }
    let rest = body.get(at..)?;
    let valid = ewah::read(rest)?;
    let check_only = ewah::read(rest.get(valid.len..)?)?;
    let skipped = valid.len + check_only.len;
    let hashed = ewah::read(rest.get(skipped..)?)?;
    check_only.ones(directories)?;
    let stats = valid.ones(directories)?;
    let ids = hashed.ones(directories)?;
    let used = stats
        .checked_mul(u64::try_from(STAT).ok()?)?
        .checked_add(ids.checked_mul(20)?)?;
    let after = skipped + hashed.len;
    (u64::try_from(rest.len() - after).ok()? == used).then_some(())
}

/// One directory: how many untracked names and subdirectories it has, its
/// name, the untracked names, and the subdirectories.
fn directory(body: &[u8], at: &mut usize, seen: &mut u64, depth: usize) -> Option<()> {
    if depth > DEPTH {
        return None;
    }
    let untracked = varint(body, at)?;
    let directories = varint(body, at)?;
    let left = u64::try_from(body.len().checked_sub(*at)?).ok()?;
    // Each name takes a byte, and each subdirectory three.
    if untracked > left || directories > left / 3 {
        return None;
    }
    for _ in 0..=untracked {
        let end = body.get(*at..)?.iter().position(|&byte| byte == 0)?;
        *at += end + 1;
    }
    *seen += 1;
    for _ in 0..directories {
        directory(body, at, seen, depth + 1)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(bits: u32, words: &[u64]) -> Vec<u8> {
        let mut bytes = bits.to_be_bytes().to_vec();
        bytes.extend(u32::try_from(words.len()).unwrap().to_be_bytes());
        for word in words {
            bytes.extend(word.to_be_bytes());
        }
        bytes.extend(0u32.to_be_bytes());
        bytes
    }

    /// An untracked cache with a root and one subdirectory, a stat for the
    /// root and an id for the subdirectory.
    fn body() -> Vec<u8> {
        let mut bytes = vec![0];
        bytes.extend([0; HEADER + IDS]);
        bytes.extend(b".gitignore\0");
        // 2 directories; root: 1 untracked name, 1 subdirectory.
        bytes.extend([2, 1, 1]);
        bytes.extend(b"\0new\0");
        bytes.extend([0, 0]);
        bytes.extend(b"sub\0");
        // valid: directory 0; check-only: none; ids: directory 1.
        bytes.extend(bitmap(1, &[1 << 33, 0b01]));
        bytes.extend(bitmap(0, &[]));
        bytes.extend(bitmap(2, &[1 << 33, 0b10]));
        bytes.extend([1; STAT + 20]);
        bytes.push(0);
        bytes
    }

    #[test]
    fn an_untracked_cache_is_let_through_when_git_reads_it_whole() {
        assert!(check(&body()).is_some());
        for cut in [1, 5, 40, 60] {
            let mut bytes = body();
            bytes.truncate(bytes.len() - 1 - cut);
            bytes.push(0);
            assert!(check(&bytes).is_none(), "cut {cut}");
        }
        let mut more = body();
        more.insert(more.len() - 1, 9);
        assert!(check(&more).is_none());
        assert!(check(b"").is_none());
        assert!(check(&[0]).is_none());
    }
}
