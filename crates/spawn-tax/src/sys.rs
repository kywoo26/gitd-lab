use core::ffi::{c_char, c_int, c_long};
#[cfg(not(test))]
use core::ffi::{c_uint, c_void};
use core::mem::MaybeUninit;
#[cfg(not(test))]
use core::ptr;

use spawn_tax_wire::Identity;

pub(crate) struct FileStat {
    pub(crate) is_reg: bool,
    pub(crate) id: Identity,
}

#[cfg(not(test))]
pub(crate) fn raw_getpid() -> i32 {
    // SAFETY: SYS_getpid takes no arguments and always succeeds on Linux.
    let rc = unsafe { libc::syscall(libc::SYS_getpid) };
    i32::try_from(rc).unwrap_or(0)
}

#[cfg(not(test))]
pub(crate) fn raw_getppid() -> i32 {
    // SAFETY: SYS_getppid takes no arguments and always succeeds on Linux.
    let rc = unsafe { libc::syscall(libc::SYS_getppid) };
    i32::try_from(rc).unwrap_or(0)
}

#[cfg(not(test))]
pub(crate) fn raw_gettid() -> u32 {
    // SAFETY: SYS_gettid takes no arguments and always succeeds on Linux.
    let rc = unsafe { libc::syscall(libc::SYS_gettid) };
    u32::try_from(rc).unwrap_or(0)
}

/// Opens a file via raw `SYS_openat`.
///
/// # Safety
/// `path` must be a valid NUL-terminated C string pointer.
#[cfg(not(test))]
pub(crate) unsafe fn raw_openat(
    dirfd: c_int,
    path: *const c_char,
    flags: c_int,
    mode: c_uint,
) -> c_int {
    // SAFETY: Caller supplies a valid NUL-terminated path pointer for SYS_openat.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_openat,
            c_long::from(dirfd),
            path,
            c_long::from(flags),
            c_long::from(mode),
        )
    };
    c_int::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_write(fd: c_int, buf: &[u8]) -> isize {
    // SAFETY: buf points to initialized readable memory of buf.len() bytes.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_write,
            c_long::from(fd),
            buf.as_ptr().cast::<c_void>(),
            buf.len(),
        )
    };
    isize::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_close(fd: c_int) -> c_int {
    // SAFETY: SYS_close accepts any integer fd and returns EBADF on invalid fds.
    let rc = unsafe { libc::syscall(libc::SYS_close, c_long::from(fd)) };
    c_int::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_readlinkat(dirfd: c_int, path: *const c_char, buf: &mut [u8]) -> isize {
    // SAFETY: path is NUL-terminated and buf is writable for buf.len() bytes.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_readlinkat,
            c_long::from(dirfd),
            path,
            buf.as_mut_ptr().cast::<c_char>(),
            buf.len(),
        )
    };
    isize::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_socket(domain: c_int, ty: c_int, proto: c_int) -> c_int {
    // SAFETY: SYS_socket takes three integer arguments with no pointer preconditions.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_socket,
            c_long::from(domain),
            c_long::from(ty),
            c_long::from(proto),
        )
    };
    c_int::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_connect(fd: c_int, addr: *const libc::sockaddr, len: libc::socklen_t) -> c_int {
    // SAFETY: Caller guarantees addr is readable for len bytes.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_connect,
            c_long::from(fd),
            addr.cast::<c_void>(),
            c_long::from(len),
        )
    };
    c_int::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_sendto(fd: c_int, buf: &[u8], flags: c_int) -> isize {
    // SAFETY: buf is readable for buf.len() bytes; null dest_addr is valid on connected sockets.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_sendto,
            c_long::from(fd),
            buf.as_ptr().cast::<c_void>(),
            buf.len(),
            c_long::from(flags),
            ptr::null::<libc::sockaddr>(),
            0_i64,
        )
    };
    isize::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_recvfrom(fd: c_int, buf: &mut [u8], flags: c_int) -> isize {
    // SAFETY: buf is writable for buf.len() bytes; null src_addr skips source address output.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_recvfrom,
            c_long::from(fd),
            buf.as_mut_ptr().cast::<c_void>(),
            buf.len(),
            c_long::from(flags),
            ptr::null_mut::<libc::sockaddr>(),
            ptr::null_mut::<libc::socklen_t>(),
        )
    };
    isize::try_from(rc).unwrap_or(-1)
}

#[cfg(not(test))]
pub(crate) fn raw_fcntl_dupfd_cloexec(fd: c_int, min_fd: c_int) -> c_int {
    // SAFETY: F_DUPFD_CLOEXEC takes a single integer argument min_fd.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_fcntl,
            c_long::from(fd),
            c_long::from(libc::F_DUPFD_CLOEXEC),
            c_long::from(min_fd),
        )
    };
    c_int::try_from(rc).unwrap_or(-1)
}

pub(crate) fn statx_to_file_stat(stx: &libc::statx) -> FileStat {
    FileStat {
        is_reg: (u32::from(stx.stx_mode) & libc::S_IFMT) == libc::S_IFREG,
        id: Identity {
            dev: libc::makedev(stx.stx_dev_major, stx.stx_dev_minor),
            ino: stx.stx_ino,
            size: stx.stx_size,
            mtime_ns: stx
                .stx_mtime
                .tv_sec
                .saturating_mul(1_000_000_000)
                .saturating_add(i64::from(stx.stx_mtime.tv_nsec)),
        },
    }
}

/// Queries file metadata via raw `SYS_statx` to avoid hooked libc wrappers.
///
/// # Safety
/// `path` must be a valid NUL-terminated C string pointer (or empty string with `AT_EMPTY_PATH`).
pub(crate) unsafe fn statx_path(
    dirfd: c_int,
    path: *const c_char,
    flags: c_int,
) -> Option<FileStat> {
    let mut stx = MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: Caller guarantees path validity; stx points to writable sizeof(statx) stack storage.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_statx,
            c_long::from(dirfd),
            path,
            c_long::from(flags),
            c_long::from(libc::STATX_BASIC_STATS),
            stx.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: SYS_statx returned 0 and fully populated stx for STATX_BASIC_STATS.
    let stx = unsafe { stx.assume_init() };
    Some(statx_to_file_stat(&stx))
}

pub(crate) fn statx_fd(fd: c_int) -> Option<FileStat> {
    // SAFETY: c"" is a static NUL-terminated string and AT_EMPTY_PATH inspects fd directly.
    unsafe { statx_path(fd, c"".as_ptr(), libc::AT_EMPTY_PATH) }
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::fs::{self, File};
    use std::os::fd::AsRawFd as _;
    use std::os::linux::fs::MetadataExt as _;
    use std::os::unix::ffi::OsStrExt as _;

    use super::{statx_fd, statx_path};

    #[test]
    fn statx_path_matches_std_metadata_and_distinguishes_regular_files() {
        let exe = std::env::current_exe().unwrap();
        let meta = fs::metadata(&exe).unwrap();
        let c_exe = CString::new(exe.as_os_str().as_bytes()).unwrap();
        // SAFETY: c_exe is a valid NUL-terminated path.
        let st = unsafe { statx_path(libc::AT_FDCWD, c_exe.as_ptr(), 0) }.unwrap();
        assert!(st.is_reg);
        assert_eq!(st.id.dev, meta.st_dev());
        assert_eq!(st.id.ino, meta.st_ino());
        assert_eq!(st.id.size, meta.st_size());
        assert_eq!(
            st.id.mtime_ns,
            meta.st_mtime()
                .saturating_mul(1_000_000_000)
                .saturating_add(meta.st_mtime_nsec())
        );

        // SAFETY: "/" is a valid static NUL-terminated directory path.
        let root = unsafe { statx_path(libc::AT_FDCWD, c"/".as_ptr(), 0) }.unwrap();
        assert!(!root.is_reg);

        // SAFETY: missing path is a valid static NUL-terminated string.
        assert!(
            unsafe { statx_path(libc::AT_FDCWD, c"/nonexistent-spawn-tax-path".as_ptr(), 0) }
                .is_none()
        );

        let file = File::open(&exe).unwrap();
        let fd_st = statx_fd(file.as_raw_fd()).unwrap();
        assert_eq!(fd_st.is_reg, st.is_reg);
        assert_eq!(fd_st.id, st.id);
    }
}
