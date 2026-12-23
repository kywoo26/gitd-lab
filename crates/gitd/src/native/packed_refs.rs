//! The shared files backend accepts only packed records that Git and gix
//! interpret alike. In particular, gix strips CRLF and can sort a file whose
//! header makes Git assume it is already sorted.

use std::fs::{File, Metadata};
use std::io::{ErrorKind::NotFound, Read as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gix::bstr::ByteSlice;

/// The file that was found valid and that gix reads refs from. gix keeps what
/// it once read until the file has a later time, which one put in its place
/// need not have. Git looks at more than the time (`stat_validity_check`). So
/// an answer from refs stands only if this is still the file at the end.
pub(super) struct PackedRefs {
    path: PathBuf,
    stamp: Option<Stamp>,
}

/// The size, the time and, where there are any, the inode and its change time.
#[derive(PartialEq)]
struct Stamp(u64, SystemTime, Option<(u64, i64, i64)>);

impl PackedRefs {
    pub(super) fn supported(repo: &gix::Repository) -> Option<Self> {
        let (packed, bytes) = Self::read(repo.common_dir())?;
        // gix read the file for `HEAD` while it opened the repository, so
        // another one may have taken its place before this read.
        let kept = repo.refs.cached_packed_buffer().ok()?;
        let kept = kept.as_ref().map(|buffer| (***buffer).as_ref());
        (kept == bytes.as_deref().map(records)).then_some(packed)
    }

    fn read(dir: &Path) -> Option<(Self, Option<Vec<u8>>)> {
        let path = dir.join("packed-refs");
        let (stamp, bytes) = match File::open(&path) {
            Ok(mut file) => {
                let stamp = Stamp::of(&file.metadata().ok()?)?;
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).ok()?;
                valid(&bytes)?;
                (Some(stamp), Some(bytes))
            }
            Err(error) if error.kind() == NotFound => (None, None),
            Err(_) => return None,
        };
        Some((Self { path, stamp }, bytes))
    }

    pub(super) fn unchanged(&self) -> bool {
        match self.path.metadata() {
            Ok(found) => self.stamp.is_some() && Stamp::of(&found) == self.stamp,
            Err(error) => self.stamp.is_none() && error.kind() == NotFound,
        }
    }
}

impl Stamp {
    fn of(meta: &Metadata) -> Option<Self> {
        #[cfg(unix)]
        let inode = {
            use std::os::unix::fs::MetadataExt as _;
            Some((meta.ino(), meta.ctime(), meta.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let inode = None;
        Some(Self(meta.len(), meta.modified().ok()?, inode))
    }
}

/// What follows the header, which is all gix keeps of a valid file.
fn records(bytes: &[u8]) -> &[u8] {
    match bytes.split_once_str(b"\n") {
        Some((header, records)) if header.starts_with(b"#") => records,
        _ => bytes,
    }
}

fn valid(bytes: &[u8]) -> Option<()> {
    if bytes.is_empty() {
        return Some(());
    }
    let mut lines = bytes.strip_suffix(b"\n")?.split(|&b| b == b'\n').peekable();
    if lines.peek()?.starts_with(b"#") {
        let traits = lines.next()?.strip_prefix(b"# pack-refs with: ")?;
        if traits
            .split(|&b| b == b' ')
            .any(|t| ![&b""[..], b"peeled", b"fully-peeled", b"sorted"].contains(&t))
        {
            return None;
        }
    }
    let mut previous = &b""[..];
    let mut can_peel = false;
    for line in lines {
        if let Some(id) = line.strip_prefix(b"^") {
            (can_peel && hex_id(id)).then_some(())?;
            can_peel = false;
            continue;
        }
        let (id, name) = line.split_at_checked(40)?;
        let name = name.strip_prefix(b" ")?;
        if !hex_id(id)
            || name <= previous
            || !name.starts_with(b"refs/")
            || gix::validate::reference::name(name.as_bstr()).is_err()
        {
            return None;
        }
        previous = name;
        can_peel = true;
    }
    Some(())
}

fn hex_id(id: &[u8]) -> bool {
    id.len() == 40 && id.iter().all(u8::is_ascii_hexdigit) && id.iter().any(|&b| b != b'0')
}

#[cfg(test)]
mod tests {
    use testkit::{Fixture, Repo};

    use super::*;

    #[test]
    fn only_unambiguous_packed_records_pass() {
        let id = "1234567890abcdef1234567890abcdef12345678";
        let a = format!("{id} refs/heads/a\n");
        let b = format!("{id} refs/tags/b\n");
        let peel = format!("^{id}\n");
        let header = "# pack-refs with: peeled fully-peeled sorted \n";
        for (input, expected) in [
            (String::new(), true),
            (format!("{header}{a}{b}{peel}"), true),
            (format!("{a}{b}"), true),
            (format!("{header}{a}{b}{peel}").replace('\n', "\r\n"), false),
            (format!("{header}{a}{b}^{id}\r\n"), false),
            (format!("# unknown\n{a}"), false),
            (format!("{header}{a}\n{b}"), false),
            (format!("{header}{b}{a}"), false),
            (format!("{b}{a}"), false),
            (format!("{a}{a}"), false),
            (format!("{peel}{a}"), false),
            (format!("{a}{peel}{peel}"), false),
            (format!("{b}^{id} \n"), false),
            (format!("{b}^abcd\n"), false),
            (a.trim_end().to_owned(), false),
        ] {
            assert_eq!(valid(input.as_bytes()).is_some(), expected, "{input:?}");
        }
    }

    #[test]
    fn a_file_put_in_place_is_noticed_whatever_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let [path, next] = ["packed-refs", "next"].map(|name| dir.path().join(name));
        let line = |name| format!("{} refs/heads/{name}\n", "1".repeat(40));
        let read = || PackedRefs::read(dir.path()).unwrap().0;
        let none = read();
        assert!(none.unchanged());
        std::fs::write(&path, line("a")).unwrap();
        assert!(!none.unchanged());
        let time = path.metadata().unwrap().modified().unwrap();
        let earlier = time - std::time::Duration::from_secs(1);
        for (text, time) in [
            (line("a") + &line("b"), time),
            (line("a"), earlier),
            // Only the inode tells this one from the file before.
            #[cfg(unix)]
            (line("c"), earlier),
        ] {
            let packed = read();
            assert!(packed.unchanged());
            std::fs::write(&next, text).unwrap();
            let file = File::options().write(true).open(&next).unwrap();
            file.set_modified(time).unwrap();
            drop(file);
            std::fs::rename(&next, &path).unwrap();
            assert!(!packed.unchanged());
        }
        let packed = read();
        std::fs::remove_file(&path).unwrap();
        assert!(!packed.unchanged());
    }

    /// One put in place after gix has read the file and before this has.
    #[test]
    fn gix_reads_refs_from_the_file_that_was_found_valid() {
        let fixture = Repo::new(Fixture::Clean).unwrap();
        let path = fixture.path().join(".git/packed-refs");
        let open = || gix::open(fixture.path()).unwrap();
        assert!(PackedRefs::supported(&open()).is_some());
        for args in [&["branch", "z"][..], &["pack-refs", "--all"]] {
            assert!(fixture.git(args).unwrap().status.success());
        }
        let repo = open();
        assert!(PackedRefs::supported(&repo).is_some());
        let time = path.metadata().unwrap().modified().unwrap();
        // The old records are the end of the new ones.
        let bytes = std::fs::read(&path).unwrap();
        let (header, old) = bytes.split_once_str(b"\n").unwrap();
        let added = format!("\n{} refs/heads/a\n", "1".repeat(40));
        std::fs::write(&path, [header, added.as_bytes(), old].concat()).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
        assert!(PackedRefs::supported(&repo).is_none());
        assert!(PackedRefs::supported(&open()).is_some());
    }
}
