//! Whether a tracked file still has the content the index records, where the
//! stat data does not tell. git compares what the file converts to
//! (`read-cache.c`, `ce_compare_data`), and so does this. gix would convert
//! it by other attributes (`attributes`), so it reads none of these files.

use std::fs::File;
use std::io::{Read as _, Seek as _};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use gix::ObjectId;
use gix::bstr::{BString, ByteSlice as _};
use gix::filter::plumbing::eol::convert_to_git::{Options, RoundTripCheck};
use gix::filter::plumbing::eol::{AttributesDigest, Configuration, convert_to_git};
use gix::index::entry::Mode;
use gix::objs::Kind;

use super::attributes::{Attributes, endings};
use crate::native::objects::{Handle, Judged, Objects};

/// From this size on, the length of a file is looked at before the content.
const LARGE: u64 = 1 << 20;
/// How much of the work tree may be in memory at once, but for one file.
const IN_MEMORY: u64 = 1 << 28;

/// The size of what is in the work tree.
#[derive(Clone, Copy)]
pub(super) struct Size {
    pub(super) bytes: u64,
    /// It alone makes the file a change to git before 2.98.
    pub(super) changed: bool,
}

/// What is at `path` in the work tree: a file, or a link where the index
/// has one.
pub(super) struct Candidate {
    pub(super) path: BString,
    pub(super) mode: Mode,
    pub(super) id: ObjectId,
    size: Size,
    pub(super) executable_bit_changed: bool,
    /// Its stat data is what the index records, but as new as the index.
    pub(super) racy: bool,
    link: bool,
    /// `Binary` for a link, which git does not convert.
    endings: AttributesDigest,
    found: Found,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    /// Not read, or not to be read.
    Unread,
    Other,
    /// Another content, whose line endings a checkout would not give back.
    OneWay,
    Same,
}

impl Candidate {
    pub(super) fn new(
        path: BString,
        entry: &gix::index::Entry,
        size: Size,
        executable_bit_changed: bool,
        racy: bool,
    ) -> Self {
        Self {
            path,
            mode: entry.mode,
            id: entry.id,
            size,
            executable_bit_changed,
            racy,
            link: false,
            endings: AttributesDigest::Binary,
            found: Found::Unread,
        }
    }

    pub(super) fn changed(&self) -> bool {
        self.found != Found::Same || self.executable_bit_changed
    }

    /// Whether git reads the blob of the index to compare the file.
    pub(super) fn blob_read(&self) -> bool {
        self.mode == Mode::SYMLINK || self.endings.is_auto_text()
    }

    /// Whether every git finds a change without reading the file.
    fn settled(&self) -> bool {
        let converted = self.endings != AttributesDigest::Binary && !self.id.is_empty_blob();
        self.executable_bit_changed || self.size.changed && !converted
    }

    /// Finds out what the file is, and with `safe` whether it is `OneWay`.
    /// `None` if it or a blob git needs cannot be read.
    fn compare(
        &mut self,
        workdir: &Path,
        objects: Option<Objects<'_>>,
        safe: Option<Configuration>,
    ) -> Option<()> {
        let name = gix::path::from_bstr(self.path.as_bstr()).ok()?;
        let path = workdir.join(&name);
        let kind = self.id.kind();
        let hash = |bytes: &[u8]| gix::objs::compute_hash(kind, Kind::Blob, bytes).ok();
        let mut one_way = false;
        let id = if self.link {
            let target = gix::path::into_bstr(path.read_link().ok()?).ok()?;
            hash(&gix::path::to_unix_separators_on_windows(target))?
        } else if self.endings == AttributesDigest::Binary {
            let (file, size) = (&mut open(&path, self.size.bytes)?, self.size.bytes);
            let (progress, stop) = (&mut gix::progress::Discard, &AtomicBool::new(false));
            gix::objs::compute_stream_hash(kind, Kind::Blob, file, size, progress, stop).ok()?
        } else {
            let mut file = open(&path, self.size.bytes)?;
            let large = self.size.changed && self.size.bytes >= LARGE;
            if large && self.other_length(&mut file, objects?)? {
                self.found = Found::Other;
                return Some(());
            }
            let (mut bytes, size) = (Vec::new(), self.size.bytes);
            bytes.try_reserve_exact(size.try_into().ok()?).ok()?;
            file.take(size).read_to_end(&mut bytes).ok()?;
            let mut converted = Vec::new();
            let mut convert = |options| {
                // git before 2.98 does not open the blob of a file whose size
                // changed. It matters only if the file is that very blob: one
                // with CRLF has another id than the file without the CRs.
                let blob = &mut |into: &mut Vec<u8>| {
                    if self.size.changed && hash(&bytes) != Some(self.id) {
                        return Ok(None);
                    }
                    let blob = objects.and_then(|objects| objects.bytes(self.id));
                    *into = blob.ok_or(gix::error::message("a blob git reads"))?;
                    Ok(Some(()))
                };
                convert_to_git(&bytes, self.endings, &mut converted, blob, options)
            };
            let checked = safe.map(|config| {
                let round_trip_check = Some(RoundTripCheck::Fail { rela_path: &name });
                convert(Options {
                    round_trip_check,
                    config,
                })
            });
            let done = if let Some(Ok(done)) = checked {
                done
            } else {
                one_way = checked.is_some();
                convert(Options::default()).ok()?
            };
            hash(if done { &converted } else { &bytes })?
        };
        self.found = match id == self.id {
            true => Found::Same,
            false if one_way => Found::OneWay,
            false => Found::Other,
        };
        Some(())
    }

    /// Whether a large file has another length than the blob of the index,
    /// converted or not. A file with a NUL is not converted where git guesses,
    /// so the start of a binary file tells. Leaves `file` at its start. `None`
    /// if the file or the blob cannot be read.
    fn other_length(&self, file: &mut File, objects: Objects<'_>) -> Option<bool> {
        let size = self.size.bytes;
        let blob = objects.stat(self.id)?.size();
        let (mut crlf, mut cr) = (0, false);
        let mut part = vec![0; 1 << 16];
        loop {
            let read = file.read(&mut part).ok()?;
            let part = &part[..read];
            if read == 0 {
                break;
            }
            if self.endings.is_auto_text() && part.contains(&0) {
                crlf = 0;
                break;
            }
            crlf += u64::from(cr && part[0] == b'\n');
            crlf += u64::try_from(part.find_iter(b"\r\n").count()).ok()?;
            cr = part.ends_with(b"\r");
        }
        file.rewind().ok()?;
        Some(blob != size && Some(blob) != size.checked_sub(crlf))
    }
}

/// `None` if it is not the file that was looked at, by its length.
fn open(path: &Path, bytes: u64) -> Option<File> {
    let file = File::open(path).ok()?;
    (file.metadata().ok()?.len() == bytes).then_some(file)
}

/// Compares the `candidates`, with `by_content` as `git diff` does. `None` if
/// one of them
///
/// - goes through a conversion other than that of line endings, or has
///   attributes that are git's to read (`attributes`);
/// - cannot be read, or has a blob that git reads and that cannot be;
/// - has another size than the index records, but its content once its line
///   endings are converted. Such a file is modified to git before 2.98, which
///   goes by the size, and not since (`read-cache.c`, `ie_modified`);
/// - is changed and `git diff`, which converts it then, would warn that a
///   checkout does not give its line endings back, as it does unless
///   `core.safecrlf` is off (`convert.c`, `check_global_conv_flags_eol`).
pub(super) fn compare(
    judged: &Judged<'_>,
    index: &gix::index::State,
    candidates: &mut [Candidate],
    by_content: bool,
) -> Option<()> {
    let repo = judged.repo();
    let workdir = repo.workdir()?;
    let links = repo.filesystem_options().ok()?.symlink;
    let mut attributes = None;
    candidates.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    for it in candidates.iter_mut() {
        let path = it.path.as_bstr();
        // Without `core.symlinks` a link may be checked out as a file, and
        // is converted like one, but it can also still be a link.
        let on_disk = || {
            let file = workdir.join(gix::path::from_bstr(path).ok()?);
            Some(file.symlink_metadata().ok()?.is_symlink())
        };
        it.link = it.mode == Mode::SYMLINK && (links || on_disk()?);
        if it.link && !by_content {
            continue;
        }
        if attributes.is_none() {
            attributes = Some(Attributes::new(judged, index)?);
        }
        let attributes = attributes.as_mut()?;
        // `git diff` looks up the attributes of a link too (`diff.c`,
        // `reuse_worktree_file`), if only to complain about their files.
        if it.link {
            attributes.enter(path)?;
        } else {
            it.endings = attributes.line_endings(path)?;
        }
    }
    let config = repo.config_snapshot();
    let safe = by_content && config.boolean("core.safecrlf") != Some(false);
    let safe = if safe { Some(endings(&config)?) } else { None };
    let unread: Vec<_> = candidates.iter_mut().filter(|it| !it.settled()).collect();
    compare_in_threads(judged, unread, workdir, safe)?;
    let refused = |it: &Candidate| match it.found {
        Found::Unread => !it.settled(),
        Found::Other => false,
        Found::OneWay => true,
        Found::Same => it.size.changed,
    };
    (!candidates.iter().any(refused)).then_some(())
}

/// Each thread takes the next file that is left. There is one for every MiB
/// to read, where a small file counts as 32 KiB, up to eight: to ask how many
/// are best would open files.
fn compare_in_threads(
    judged: &Judged<'_>,
    mut unread: Vec<&mut Candidate>,
    workdir: &Path,
    safe: Option<Configuration>,
) -> Option<()> {
    let (mut blobs, mut largest) = (false, 1);
    for it in &unread {
        if it.endings != AttributesDigest::Binary {
            blobs |= it.size.changed || it.endings.is_auto_text();
            largest = largest.max(it.size.bytes);
        }
    }
    let objects = if blobs { Some(judged.judge()?) } else { None };
    let work: u64 = unread.iter().map(|it| it.size.bytes + LARGE / 32).sum();
    let threads = (work / LARGE).min(IN_MEMORY / largest).min(8);
    let threads = usize::try_from(threads).ok()?.min(unread.len());
    let queue = Mutex::new(unread.iter_mut());
    let compare = |objects: Option<Objects<'_>>| {
        let next = || queue.lock().ok()?.next();
        while let Some(it) = next() {
            if it.compare(workdir, objects, safe).is_none() {
                // The call is git's, and nothing that is left matters.
                while next().is_some() {}
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..threads {
            let handle = objects.map(Objects::handle);
            scope.spawn(move || compare(handle.as_ref().map(Handle::objects)));
        }
        compare(objects);
    });
    Some(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_that_was_replaced_since_it_was_looked_at_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, "a\n").unwrap();
        let read = [1, 2, 3].map(|bytes| super::open(&path, bytes).is_some());
        assert_eq!(read, [false, true, false]);
    }
}
