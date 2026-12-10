//! Linux `LD_PRELOAD` shim for process-start, file I/O, stat, and local IPC interception.
//!
//! Builds as an empty crate on non-Linux targets so the workspace checks everywhere.

#[cfg(target_os = "linux")]
mod agent;
#[cfg(target_os = "linux")]
mod config;
#[cfg(target_os = "linux")]
mod counts;
#[cfg(target_os = "linux")]
mod delay;
#[cfg(target_os = "linux")]
mod fdtable;
#[cfg(target_os = "linux")]
mod hooks;
#[cfg(target_os = "linux")]
mod hooks_io;
#[cfg(target_os = "linux")]
mod hooks_stat;
#[cfg(target_os = "linux")]
mod images;
#[cfg(target_os = "linux")]
mod log;
#[cfg(target_os = "linux")]
mod sys;

#[cfg(all(target_os = "linux", not(test)))]
use core::sync::atomic::{AtomicU8, Ordering};

#[cfg(all(target_os = "linux", not(test)))]
pub(crate) const STATE_UNINIT: u8 = 0;
#[cfg(all(target_os = "linux", not(test)))]
pub(crate) const STATE_INITING: u8 = 1;
#[cfg(all(target_os = "linux", not(test)))]
pub(crate) const STATE_V1: u8 = 2;
#[cfg(all(target_os = "linux", not(test)))]
pub(crate) const STATE_V2: u8 = 3;
#[cfg(all(target_os = "linux", not(test)))]
pub(crate) const STATE_FINI: u8 = 4;

#[cfg(all(target_os = "linux", not(test)))]
pub(crate) static SHIM_STATE: AtomicU8 = AtomicU8::new(STATE_UNINIT);

#[cfg(all(target_os = "linux", not(test)))]
pub(crate) fn shim_state() -> u8 {
    SHIM_STATE.load(Ordering::Acquire)
}

#[cfg(all(target_os = "linux", not(test)))]
pub(crate) fn get_errno() -> core::ffi::c_int {
    // SAFETY: __errno_location always returns a valid thread-local pointer to errno.
    unsafe { *libc::__errno_location() }
}

#[cfg(all(target_os = "linux", not(test)))]
pub(crate) fn set_errno(val: core::ffi::c_int) {
    // SAFETY: __errno_location always returns a valid thread-local pointer to errno.
    unsafe { *libc::__errno_location() = val };
}

#[cfg(all(target_os = "linux", not(test)))]
pub use hooks::{connect, dlopen, link, rename, renameat, renameat2, unlink, unlinkat};
#[cfg(all(target_os = "linux", not(test)))]
pub use hooks_io::{
    __open_2, __open64_2, __openat_2, __openat64_2, close, creat, creat64, fclose, fopen, fopen64,
    open, open64, openat, openat64,
};
#[cfg(all(target_os = "linux", not(test)))]
pub use hooks_stat::{
    __fxstat, __fxstat64, __fxstatat, __fxstatat64, __lxstat, __lxstat64, __xstat, __xstat64,
    fstat, fstat64, fstatat, fstatat64, lstat, lstat64, stat, stat64, statx,
};
