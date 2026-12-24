//! Whether a tracked file still has the content the index records, where the
//! stat data does not tell. git compares what the file converts to
//! (`read-cache.c`, `ce_compare_data`), and so does this. gix would convert
//! it by other attributes (`attributes`), so it reads none of these files.

use std::fs::File;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use gix::ObjectId;
use gix::bstr::{BString, ByteSlice as _};
use gix::filter::plumbing::eol::convert_to_git::{Options, RoundTripCheck};
use gix::filter::plumbing::eol::{AttributesDigest, convert_to_git};
use gix::index::entry::Mode;
use gix::objs::Kind;

use super::attributes::Attributes;
use crate::native::objects::Judged;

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
    Other,
    Same,
    /// The same if git finds the blob of the index: it leaves a file whose
    /// line endings it guesses at alone when that blob has CRLF.
    SameWithBlob,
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
            found: Found::Other,
        }
    }

    pub(super) fn changed(&self) -> bool {
        self.found == Found::Other || self.executable_bit_changed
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

    fn compare(&mut self, workdir: &Path) -> Option<()> {
        let path = workdir.join(gix::path::from_bstr(self.path.as_bstr()).ok()?);
        let kind = self.id.kind();
        let hash = |bytes: &[u8]| gix::objs::compute_hash(kind, Kind::Blob, bytes).ok();
        let found = if self.link {
            let target = gix::path::into_bstr(path.read_link().ok()?).ok()?;
            hash(&gix::path::to_unix_separators_on_windows(target))?
        } else if self.endings == AttributesDigest::Binary {
            let (mut file, size) = (File::open(path).ok()?, self.size.bytes);
            let (progress, stop) = (&mut gix::progress::Discard, &AtomicBool::new(false));
            gix::objs::compute_stream_hash(kind, Kind::Blob, &mut file, size, progress, stop)
                .ok()?
        } else {
            let file = std::fs::read(path).ok()?;
            let mut converted = Vec::new();
            // As if the index had no CRLF. Where it matters that it has, the
            // blob there is this very file, or has another id than either.
            let no_blob = &mut |_: &mut Vec<u8>| Ok(None);
            let options = Options::default();
            if convert_to_git(&file, self.endings, &mut converted, no_blob, options).ok()? {
                if self.endings.is_auto_text() && hash(&file)? == self.id {
                    self.found = Found::SameWithBlob;
                    return Some(());
                }
                hash(&converted)?
            } else {
                hash(&file)?
            }
        };
        if found == self.id {
            self.found = Found::Same;
        }
        Some(())
    }
}

/// Compares the `candidates`. `None` if one of them
///
/// - goes through a conversion other than that of line endings, or has
///   attributes that are git's to read (`attributes`);
/// - cannot be read;
/// - has another size than the index records, but its content once its line
///   endings are converted. Such a file is modified to git before 2.98, which
///   goes by the size, and not since (`read-cache.c`, `ie_modified`).
pub(super) fn compare(
    judged: &Judged<'_>,
    index: &gix::index::State,
    candidates: &mut [Candidate],
) -> Option<Attributes> {
    let repo = judged.repo();
    let workdir = repo.workdir()?;
    let links = repo.filesystem_options().ok()?.symlink;
    for it in candidates.iter_mut() {
        // Without `core.symlinks` a link may be checked out as a file, and
        // is converted like one, but it can also still be a link.
        let on_disk = || {
            let path = gix::path::from_bstr(it.path.as_bstr()).ok()?;
            Some(workdir.join(path).symlink_metadata().ok()?.is_symlink())
        };
        it.link = it.mode == Mode::SYMLINK && (links || on_disk()?);
    }
    let files = candidates.iter().filter(|it| !it.link);
    let mut attributes = Attributes::read(judged, index, files.map(|it| it.path.as_bstr()))?;
    for it in candidates.iter_mut().filter(|it| !it.link) {
        it.endings = attributes.line_endings(it.path.as_bstr())?;
    }
    let mut unread: Vec<_> = candidates.iter_mut().filter(|it| !it.settled()).collect();
    // By up to eight threads, since asking for a better number opens files.
    let share = unread.len().div_ceil(8).max(8);
    let read = |them: &mut [&mut Candidate]| them.iter_mut().try_for_each(|it| it.compare(workdir));
    std::thread::scope(|scope| {
        let mut shares = unread.chunks_mut(share);
        let own = shares.next();
        let others: Vec<_> = shares
            .map(|share| scope.spawn(move || read(share)))
            .collect();
        own.map_or(Some(()), read)?;
        others.into_iter().try_for_each(|other| other.join().ok()?)
    })?;
    for it in candidates.iter() {
        if it.found == Found::SameWithBlob {
            judged.judge()?.bytes(it.id)?;
        }
        if it.size.changed && it.found != Found::Other {
            return None;
        }
    }
    Some(attributes)
}

/// `git diff` converts the changed files it reads and, unless
/// `core.safecrlf` is off, warns on stderr about one whose line endings a
/// checkout would not give back (`convert.c`,
/// `check_global_conv_flags_eol`). `None` if git would warn about one of the
/// `candidates`.
pub(super) fn line_endings_kept(
    judged: &Judged<'_>,
    candidates: &[Candidate],
    attributes: &Attributes,
) -> Option<()> {
    let _span = gix::trace::coarse!("gitd.line_endings", paths = candidates.len());
    let repo = judged.repo();
    if repo.config_snapshot().boolean("core.safecrlf") == Some(false) {
        return Some(());
    }
    // git reads a changed file only when its mode is the index's.
    let read = candidates
        .iter()
        .filter(|it| it.found == Found::Other && !it.executable_bit_changed)
        .filter(|it| it.endings != AttributesDigest::Binary);
    for it in read {
        let path = gix::path::from_bstr(it.path.as_bstr()).ok()?;
        let file = std::fs::read(repo.workdir()?.join(&path)).ok()?;
        let guessed = it.endings.is_auto_text() && file.contains_str("\r\n");
        let blob = if guessed {
            Some(judged.judge()?.bytes(it.id)?)
        } else {
            None
        };
        let indexed = &mut |into: &mut Vec<u8>| Ok(blob.as_ref().map(|blob| into.clone_from(blob)));
        let options = Options {
            round_trip_check: Some(RoundTripCheck::Fail { rela_path: &path }),
            config: attributes.config,
        };
        convert_to_git(&file, it.endings, &mut Vec::new(), indexed, options).ok()?;
    }
    Some(())
}
