//! Reading the index as git reads it, or not at all.
//!
//! gix reads the extensions it knows and passes over the others, and it
//! merges a split index and expands a sparse one. git says on stderr that it
//! ignores an optional extension it does not know, and dies on a required
//! one. So the file is read once, its checksum is verified, and every
//! extension in it is looked at before the entries are used.

use gix::index::{State, Version};

use super::extensions::{self, Layout, varint};

/// The size of a SHA-1 and so of the checksum at the end.
const CHECKSUM: usize = 20;

pub(in crate::native) fn read(repo: &gix::Repository) -> Option<State> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(repo.index_path()).ok()?;
    let timestamp = filetime::FileTime::from(file.metadata().ok()?.modified().ok()?);
    let mut data = Vec::new();
    file.read_to_end(&mut data).ok()?;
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
        timestamp,
        gix::hash::Kind::Sha1,
        gix::index::decode::Options::default(),
    )
    .ok()?;
    let layout = layout(&data, &state)?;
    extensions::check(&data, &layout, body)?;
    (state.link().is_none() && !state.is_sparse()).then_some(state)
}

/// Where each entry starts and where the extensions begin: after the header
/// and the entries.
fn layout(data: &[u8], state: &State) -> Option<Layout> {
    const HEADER: usize = 12;
    let version = state.version();
    let mut at = HEADER;
    let mut starts = Vec::with_capacity(state.entries().len());
    let mut strips = Vec::new();
    let mut name_lens = Vec::with_capacity(starts.capacity());
    for entry in state.entries() {
        // gix truncates mode bits that Git can print verbatim.
        let mode = u32::from_be_bytes(data.get(at + 24..at + 28)?.try_into().ok()?);
        if mode != entry.mode.bits() {
            return None;
        }
        starts.push(at);
        name_lens.push(entry.path(state).len());
        let flags = u16::from_be_bytes(data.get(at + 60..at + 62)?.try_into().ok()?);
        let extended = version >= Version::V3 && flags & 0x4000 != 0;
        let fixed = if extended { 64 } else { 62 };
        let name = data.get(at + fixed..)?;
        at += if version == Version::V4 {
            // A varint of how much of the previous name is dropped, then the
            // rest of the name and a NUL.
            let mut varint_end = 0;
            strips.push(varint(name, &mut varint_end)?);
            let rest = name.get(varint_end..)?.iter().position(|&byte| byte == 0)? + 1;
            fixed + varint_end + rest
        } else {
            let length = match usize::from(flags & 0xfff) {
                0xfff => name.iter().position(|&byte| byte == 0)?,
                length => length,
            };
            (fixed + length + 8) & !7
        };
    }
    Some(Layout {
        starts,
        strips,
        name_lens,
        end: at,
    })
}
