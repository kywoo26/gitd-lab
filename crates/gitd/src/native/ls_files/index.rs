//! Reading the index as git reads it, or not at all.
//!
//! gix reads the extensions it knows and passes over the others, and it
//! merges a split index and expands a sparse one. git says on stderr that it
//! ignores an optional extension it does not know, and dies on a required
//! one. So the file is read once, its checksum is verified, and every
//! extension in it is looked at before the entries are used.

use gix::index::State;

/// The extensions that change nothing in a listing and that git reads
/// without a word: the cache tree, resolve-undo, the untracked cache, the
/// file system monitor, and the two tables of offsets. A `link` (split
/// index) or `sdir` (sparse index) one changes the entries, and the others
/// are not known.
const QUIET: [&[u8; 4]; 6] = [b"TREE", b"REUC", b"UNTR", b"FSMN", b"EOIE", b"IEOT"];

/// The size of a SHA-1 and so of the checksum at the end.
const CHECKSUM: usize = 20;

pub(super) fn read(repo: &gix::Repository) -> Option<State> {
    let data = std::fs::read(repo.index_path()).ok()?;
    let body = data.len().checked_sub(CHECKSUM)?;
    let stored = &data[body..];
    // An all-zero checksum is what `index.skipHash` writes, and git and gix
    // take it. Any other must be the hash of everything before it.
    if stored.iter().any(|&byte| byte != 0) {
        let mut hasher = gix::hash::hasher(gix::hash::Kind::Sha1);
        hasher.update(&data[..body]);
        if hasher.try_finalize().ok()?.as_slice() != stored {
            return None;
        }
    }
    let (state, _) = State::from_bytes(
        &data,
        filetime::FileTime::zero(),
        gix::hash::Kind::Sha1,
        gix::index::decode::Options::default(),
    )
    .ok()?;
    let start = extensions_start(&data, &state)?;
    extensions_are_quiet(&data[start..body])?;
    (state.link().is_none() && !state.is_sparse()).then_some(state)
}

/// Where the extensions begin: after the header and the entries.
fn extensions_start(data: &[u8], state: &State) -> Option<usize> {
    const HEADER: usize = 12;
    let version = state.version() as u32;
    let mut at = HEADER;
    for _ in state.entries() {
        let flags = u16::from_be_bytes(data.get(at + 60..at + 62)?.try_into().ok()?);
        let extended = version >= 3 && flags & 0x4000 != 0;
        let fixed = if extended { 64 } else { 62 };
        let name = data.get(at + fixed..)?;
        at += if version == 4 {
            // A varint of how much of the previous name is dropped, then the
            // rest of the name and a NUL.
            let varint = name.iter().position(|byte| byte & 0x80 == 0)? + 1;
            let rest = name.get(varint..)?.iter().position(|&byte| byte == 0)? + 1;
            fixed + varint + rest
        } else {
            let length = match usize::from(flags & 0xfff) {
                0xfff => name.iter().position(|&byte| byte == 0)?,
                length => length,
            };
            (fixed + length + 8) & !7
        };
    }
    Some(at)
}

/// Whether the bytes are a series of extensions, each a signature, a length
/// and that many bytes, and every one of them is in `QUIET`.
fn extensions_are_quiet(mut bytes: &[u8]) -> Option<()> {
    while !bytes.is_empty() {
        let header = bytes.get(..8)?;
        let length = u32::from_be_bytes(header[4..].try_into().ok()?);
        let signature: &[u8; 4] = header[..4].try_into().ok()?;
        if !QUIET.contains(&signature) {
            return None;
        }
        bytes = bytes.get(8usize.checked_add(usize::try_from(length).ok()?)?..)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extension(signature: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut bytes = signature.to_vec();
        bytes.extend(u32::try_from(body.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    #[test]
    fn only_the_quiet_extensions_are_let_through() {
        let mut all = extension(*b"TREE", b"x");
        all.extend(extension(*b"REUC", b""));
        all.extend(extension(*b"EOIE", &[0; 24]));
        assert!(extensions_are_quiet(&all).is_some());
        assert!(extensions_are_quiet(b"").is_some());
        for bad in [
            extension(*b"link", b"x"),
            extension(*b"sdir", b""),
            extension(*b"XXXX", b"x"),
            extension(*b"xxxx", b"x"),
            extension(*b"tree", b"x"),
        ] {
            assert!(extensions_are_quiet(&bad).is_none());
            let mut after = all.clone();
            after.extend(bad);
            assert!(extensions_are_quiet(&after).is_none());
        }
        // A length that runs past the end, and a cut header.
        assert!(extensions_are_quiet(&extension(*b"TREE", b"xyz")[..10]).is_none());
        assert!(extensions_are_quiet(b"TREE").is_none());
    }
}
