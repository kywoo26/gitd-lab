use core::ffi::c_int;
use core::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct FdBitset<const WORDS: usize>([AtomicU64; WORDS]);

impl<const WORDS: usize> FdBitset<WORDS> {
    pub(crate) const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; WORDS])
    }

    fn slot(fd: c_int) -> Option<(usize, u64)> {
        let idx = usize::try_from(fd).ok()?;
        let word = idx / 64;
        let bit = 1_u64 << (idx % 64);
        (word < WORDS).then_some((word, bit))
    }

    pub(crate) fn mark(&self, fd: c_int) {
        if let Some((word, bit)) = Self::slot(fd)
            && let Some(slot) = self.0.get(word)
        {
            slot.fetch_or(bit, Ordering::Release);
        }
    }

    pub(crate) fn clear(&self, fd: c_int) {
        if let Some((word, bit)) = Self::slot(fd)
            && let Some(slot) = self.0.get(word)
        {
            slot.fetch_and(!bit, Ordering::Release);
        }
    }

    pub(crate) fn take(&self, fd: c_int) -> bool {
        let Some((word, bit)) = Self::slot(fd) else {
            return false;
        };
        let Some(slot) = self.0.get(word) else {
            return false;
        };
        (slot.fetch_and(!bit, Ordering::AcqRel) & bit) != 0
    }
}

pub(crate) fn is_write_open_flags(oflag: c_int) -> bool {
    let acc = oflag & libc::O_ACCMODE;
    acc == libc::O_WRONLY || acc == libc::O_RDWR || (oflag & (libc::O_CREAT | libc::O_TRUNC)) != 0
}

pub(crate) fn fopen_mode_info(mode: &[u8]) -> (u32, bool) {
    let prefix = mode.split(|&b| b == b',').next().unwrap_or(b"");
    let Some((&first, rest)) = prefix.split_first() else {
        return (0, false);
    };
    let (mut flags, mut write) = match first {
        b'r' => (libc::O_RDONLY, false),
        b'w' => (libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC, true),
        b'a' => (libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND, true),
        _ => return (0, false),
    };
    if rest.contains(&b'+') {
        flags = (flags & !libc::O_ACCMODE) | libc::O_RDWR;
        write = true;
    }
    if rest.contains(&b'x') {
        flags |= libc::O_EXCL;
    }
    if rest.contains(&b'e') {
        flags |= libc::O_CLOEXEC;
    }
    (flags.cast_unsigned(), write)
}

#[cfg(not(test))]
static WRITTEN_FDS: FdBitset<1024> = FdBitset::new();

#[cfg(not(test))]
pub(crate) fn mark(fd: c_int) {
    WRITTEN_FDS.mark(fd);
}

#[cfg(not(test))]
pub(crate) fn clear(fd: c_int) {
    WRITTEN_FDS.clear(fd);
}

#[cfg(not(test))]
pub(crate) fn take(fd: c_int) -> bool {
    WRITTEN_FDS.take(fd)
}

#[cfg(test)]
mod tests {
    use super::{FdBitset, fopen_mode_info, is_write_open_flags};

    #[test]
    fn fd_bitset_tracks_and_clears_within_capacity() {
        let bits = FdBitset::<4>::new();
        assert!(!bits.take(-1));
        assert!(!bits.take(256));
        assert!(!bits.take(0));

        bits.mark(0);
        bits.mark(63);
        bits.mark(64);
        bits.mark(255);
        bits.mark(256);
        bits.mark(-5);
        assert!(bits.take(0));
        assert!(!bits.take(0));
        assert!(bits.take(63));
        assert!(bits.take(64));
        bits.clear(255);
        assert!(!bits.take(255));
        assert!(!bits.take(256));
    }

    #[test]
    fn write_open_flags_and_fopen_modes_detect_write_intent() {
        assert!(!is_write_open_flags(libc::O_RDONLY));
        assert!(!is_write_open_flags(libc::O_RDONLY | libc::O_DIRECTORY));
        assert!(is_write_open_flags(libc::O_WRONLY));
        assert!(is_write_open_flags(libc::O_RDWR));
        assert!(is_write_open_flags(libc::O_RDONLY | libc::O_CREAT));
        assert!(is_write_open_flags(libc::O_RDONLY | libc::O_TRUNC));

        assert_eq!(
            fopen_mode_info(b"r"),
            (libc::O_RDONLY.cast_unsigned(), false)
        );
        assert_eq!(
            fopen_mode_info(b"r,ccs=UTF-8"),
            (libc::O_RDONLY.cast_unsigned(), false)
        );
        assert_eq!(
            fopen_mode_info(b"re"),
            ((libc::O_RDONLY | libc::O_CLOEXEC).cast_unsigned(), false)
        );
        assert!(fopen_mode_info(b"r+").1);
        assert_eq!(
            fopen_mode_info(b"wb"),
            (
                (libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC).cast_unsigned(),
                true
            )
        );
        assert_eq!(
            fopen_mode_info(b"w+x"),
            (
                (libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC | libc::O_EXCL).cast_unsigned(),
                true
            )
        );
        assert_eq!(
            fopen_mode_info(b"a+e"),
            (
                (libc::O_RDWR | libc::O_CREAT | libc::O_APPEND | libc::O_CLOEXEC).cast_unsigned(),
                true
            )
        );
        assert_eq!(fopen_mode_info(b""), (0, false));
    }
}
