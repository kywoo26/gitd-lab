//! Validate loose commit framing that gix's object lookup can skip.

use std::fs::File;
use std::io::{BufRead as _, BufReader, ErrorKind};

use gix::zlib::{Decompress, FlushDecompress, Status, stream::inflate};
use gix::{ObjectId, Repository};

/// No file means the object may come from a pack. Other loose filesystem
/// entries, including symlinks, are left to Git.
pub(super) fn open(repo: &Repository, id: ObjectId) -> std::io::Result<Option<File>> {
    let hex = id.to_hex().to_string();
    let (dir, name) = hex.split_at_checked(2).ok_or(ErrorKind::InvalidData)?;
    let path = repo.common_dir().join("objects").join(dir).join(name);
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => File::open(path).map(Some),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Ok(_) => Err(std::io::Error::from(ErrorKind::InvalidData)),
        Err(error) => Err(error),
    }
}

/// Require the expected header and body and exactly one complete zlib
/// stream. A full decoded body can precede a truncated zlib trailer.
pub(super) fn check(file: File, data: &[u8]) -> Option<()> {
    let mut reader = BufReader::new(file);
    let mut state = Decompress::new();
    let mut buffer = [0; 8192];
    let header = format!("commit {}\0", data.len());
    for expected in std::iter::once(header.as_bytes()).chain(data.chunks(buffer.len())) {
        let actual = &mut buffer[..expected.len()];
        if inflate::read(&mut reader, &mut state, actual).ok()? != expected.len()
            || actual != expected
        {
            return None;
        }
    }
    let mut extra = [0];
    if inflate::read(&mut reader, &mut state, &mut extra).ok()? != 0
        || state
            .decompress(&[], &mut extra, FlushDecompress::Finish)
            .ok()?
            != Status::StreamEnd
        || !reader.fill_buf().ok()?.is_empty()
    {
        return None;
    }
    Some(())
}
