//! The extensions of an index, each read as git reads it.
//!
//! git reads every extension when it opens the index and says on stderr what
//! it cannot make of one (`Index records invalid resolve-undo information`,
//! `corrupt fsmonitor extension`, `invalid IEOT version`, `corrupt ewah
//! bitmap`), or dies. None of them changes a listing, so an extension is let
//! through when its body is one git reads without a word, and the file is
//! left to git when it is not. Each check is stricter than git's: it may
//! refuse what git would pass over, never the reverse.

use super::cache_tree;
use super::ewah;
use super::untracked;

/// Where the entries of an index lie.
pub(super) struct Layout {
    /// Where each entry starts.
    pub starts: Vec<usize>,
    /// For a version 4 index, how many bytes of the name before each entry
    /// it drops. Empty for the others.
    pub strips: Vec<u64>,
    /// How long each entry's whole name is.
    pub name_lens: Vec<usize>,
    /// Where the entries end and the extensions begin.
    pub end: usize,
}

const EOIE_SIZE: usize = 4 + 20;
const HEADER: usize = 8;

/// `bytes` is what follows the entries up to the checksum.
pub(super) fn check(data: &[u8], layout: &Layout, body: usize) -> Option<()> {
    let mut at = layout.end;
    // The type and size of each extension before the one at hand.
    let mut headers = Vec::new();
    while at < body {
        let header = data.get(at..at.checked_add(HEADER)?)?;
        let length = usize::try_from(u32::from_be_bytes(header[4..].try_into().ok()?)).ok()?;
        let start = at + HEADER;
        let end = start.checked_add(length).filter(|&end| end <= body)?;
        let bytes = &data[start..end];
        match &header[..4] {
            b"TREE" => cache_tree::check(bytes)?,
            b"REUC" => resolve_undo(bytes)?,
            b"UNTR" => untracked::check(bytes)?,
            b"FSMN" => fsmonitor(bytes, layout.starts.len())?,
            b"IEOT" => offsets(bytes, layout)?,
            // Read only as the last, and where it says the extensions begin.
            b"EOIE" => {
                let stored = bytes.get(4..)?;
                let offset = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?);
                let last = end == body;
                let mut hasher = gix::hash::hasher(gix::hash::Kind::Sha1);
                hasher.update(&headers);
                let hash = hasher.try_finalize().ok()?;
                let same = length == EOIE_SIZE && usize::try_from(offset).ok()? == layout.end;
                (last && same && hash.as_slice() == stored).then_some(())?;
            }
            _ => return None,
        }
        headers.extend_from_slice(header);
        at = end;
    }
    Some(())
}

/// `REUC`: for each path, its name, three modes in octal, each ended by a
/// NUL, and the id of each stage whose mode is not 0 (`resolve_undo_read`).
fn resolve_undo(mut data: &[u8]) -> Option<()> {
    while !data.is_empty() {
        let name = data.iter().position(|&byte| byte == 0)? + 1;
        // git reads a name, a mode and the byte after it as at least one
        // more than the length it has taken.
        data = data.get(name..).filter(|rest| !rest.is_empty())?;
        let mut modes = [0u32; 3];
        for mode in &mut modes {
            let end = data.iter().position(|&byte| byte == 0)?;
            let text = std::str::from_utf8(&data[..end]).ok()?;
            if text.is_empty()
                || text.len() > 10
                || !text.bytes().all(|b| (b'0'..=b'7').contains(&b))
            {
                return None;
            }
            *mode = u32::from_str_radix(text, 8).ok()?;
            data = data.get(end + 1..).filter(|rest| !rest.is_empty())?;
        }
        for mode in modes {
            if mode != 0 {
                data = data.get(20..)?;
            }
        }
    }
    Some(())
}

/// `FSMN`: a version, a token (a time in 8 bytes for version 1, a string for
/// version 2), and an EWAH bitmap with its size in front. The bitmap is read
/// and not used: the file system monitor is off, and the bitmap may not have
/// more bits than the index has entries.
fn fsmonitor(data: &[u8], entries: usize) -> Option<()> {
    if data.len() < 4 + 1 + 4 {
        return None;
    }
    let version = u32::from_be_bytes(data[..4].try_into().ok()?);
    let mut at = 4;
    match version {
        1 => at += 8,
        2 => at += data[4..].iter().position(|&byte| byte == 0)? + 1,
        _ => return None,
    }
    let size = usize::try_from(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?)).ok()?;
    at += 4;
    let bitmap = ewah::read(data.get(at..at.checked_add(size)?)?)?;
    (bitmap.len == size && usize::try_from(bitmap.bit_size).ok()? <= entries).then_some(())
}

/// `IEOT`: a version and a table of where blocks of entries start and how
/// many each has, which git reads the entries by when it uses threads. The
/// table has to say where the entries are.
fn offsets(data: &[u8], layout: &Layout) -> Option<()> {
    let version = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
    let table = data
        .get(4..)
        .filter(|table| !table.is_empty() && table.len() % 8 == 0)?;
    if version != 1 {
        return None;
    }
    let mut entry = 0usize;
    for block in table.chunks(8) {
        let offset = usize::try_from(u32::from_be_bytes(block[..4].try_into().ok()?)).ok()?;
        let count = usize::try_from(u32::from_be_bytes(block[4..].try_into().ok()?)).ok()?;
        // A block is a run of entries. git reads the first entry of a block
        // with no name before it, so what it drops of one is not looked at;
        // the entries one after the other, as gix reads them, give the same
        // names only if it drops the whole name before it, which is what git
        // writes (the first entry has none before it).
        let starts_there = layout.starts.get(entry) == Some(&offset);
        let before = entry
            .checked_sub(1)
            .map_or(0, |last| layout.name_lens[last]);
        let drops_part = layout
            .strips
            .get(entry)
            .is_some_and(|&strip| usize::try_from(strip) != Ok(before));
        if count == 0 || !starts_there || drops_part {
            return None;
        }
        entry = entry.checked_add(count)?;
    }
    (entry == layout.starts.len()).then_some(())
}

/// git's variable-length integers: seven bits at a time, the high bit says
/// there are more, and each byte after the first adds one.
pub(super) fn varint(data: &[u8], at: &mut usize) -> Option<u64> {
    let mut byte = *data.get(*at)?;
    *at += 1;
    let mut value = u64::from(byte & 127);
    while byte & 128 != 0 {
        value += 1;
        if value >> 57 != 0 {
            return None;
        }
        byte = *data.get(*at)?;
        *at += 1;
        value = (value << 7) + u64::from(byte & 127);
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_add_one_per_byte_as_git_does() {
        let mut at = 0;
        assert_eq!(varint(&[0x7f], &mut at), Some(127));
        at = 0;
        assert_eq!(varint(&[0x80, 0x00], &mut at), Some(128));
        at = 0;
        assert_eq!(varint(&[0x80], &mut at), None);
    }

    #[test]
    fn resolve_undo_is_read_as_git_reads_it() {
        let mut good = b"a.txt\x00100644\x00100644\x00000000\0".to_vec();
        good.extend([1; 40]);
        assert!(resolve_undo(&good).is_some());
        assert!(resolve_undo(b"").is_some());
        let mut two = good.clone();
        two.extend_from_slice(&good);
        assert!(resolve_undo(&two).is_some());
        for bad in [
            &good[..good.len() - 1],
            &good[..6],
            b"a.txt",
            b"a.txt\0",
            b"a.txt\x00100644\0",
            b"a.txt\x00100644\x00100644\x00000000\0",
            b"a.txt\x00100644\x00100644\x00x\0",
            b"a.txt\x008\0\0\0xxxx",
            b"a.txt\x00100644 \x00100644\x00000000\0",
        ] {
            assert!(resolve_undo(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_offset_table_has_to_say_where_the_entries_are() {
        let layout = |strips: Vec<u64>| Layout {
            starts: vec![12, 100, 200, 300],
            strips,
            name_lens: vec![5, 7, 9, 11],
            end: 400,
        };
        let table = |blocks: &[(u32, u32)]| {
            let mut bytes = 1u32.to_be_bytes().to_vec();
            for (offset, count) in blocks {
                bytes.extend(offset.to_be_bytes());
                bytes.extend(count.to_be_bytes());
            }
            bytes
        };
        let plain = layout(Vec::new());
        assert!(offsets(&table(&[(12, 2), (200, 2)]), &plain).is_some());
        assert!(offsets(&table(&[(12, 4)]), &plain).is_some());
        for bad in [
            table(&[]),
            table(&[(12, 2)]),
            table(&[(12, 2), (201, 2)]),
            table(&[(12, 2), (200, 3)]),
            table(&[(12, 0), (12, 4)]),
            [2u32.to_be_bytes().to_vec(), table(&[(12, 4)])[4..].to_vec()].concat(),
            table(&[(12, 4)])[..11].to_vec(),
        ] {
            assert!(offsets(&bad, &plain).is_none(), "{bad:?}");
        }
        // A block starts with a name that drops the whole name before it
        // (7, the length of the second entry's, for the third), none for the first.
        let git_wrote = layout(vec![0, 2, 7, 1]);
        assert!(offsets(&table(&[(12, 2), (200, 2)]), &git_wrote).is_some());
        assert!(offsets(&table(&[(12, 4)]), &git_wrote).is_some());
        for strips in [vec![0, 2, 0, 1], vec![0, 2, 3, 1], vec![1, 2, 7, 1]] {
            let version_4 = layout(strips);
            assert!(offsets(&table(&[(12, 2), (200, 2)]), &version_4).is_none());
        }
    }

    #[test]
    fn the_file_system_monitor_extension_is_read_as_git_reads_it() {
        let bitmap = |bits: u32| {
            let mut bytes = bits.to_be_bytes().to_vec();
            bytes.extend(0u32.to_be_bytes());
            bytes.extend(0u32.to_be_bytes());
            bytes
        };
        let with = |version: u32, token: &[u8], bitmap: &[u8]| {
            let mut bytes = version.to_be_bytes().to_vec();
            bytes.extend_from_slice(token);
            bytes.extend(u32::try_from(bitmap.len()).unwrap().to_be_bytes());
            bytes.extend_from_slice(bitmap);
            bytes
        };
        assert!(fsmonitor(&with(1, &[0; 8], &bitmap(3)), 3).is_some());
        assert!(fsmonitor(&with(2, b"token\0", &bitmap(0)), 3).is_some());
        assert!(fsmonitor(&with(2, b"token\0", &bitmap(4)), 3).is_none());
        assert!(fsmonitor(&with(99, &[0; 8], &bitmap(3)), 3).is_none());
        assert!(fsmonitor(&with(2, b"no end", &bitmap(0)), 3).is_none());
        assert!(fsmonitor(&with(1, &[0; 8], &bitmap(3))[..10], 3).is_none());
        assert!(fsmonitor(&with(1, &[0; 8], &bitmap(3))[..23], 3).is_none());
        assert!(fsmonitor(b"", 3).is_none());
    }
}
