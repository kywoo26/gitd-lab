//! Linux `LD_PRELOAD` shim that injects configurable process-start, `open*`, and `stat*` delays.
//!
//! Builds as an empty crate on non-Linux targets so the workspace checks everywhere.

#[cfg(target_os = "linux")]
mod config;
#[cfg(target_os = "linux")]
mod delay;
#[cfg(target_os = "linux")]
mod hooks;
#[cfg(target_os = "linux")]
mod log;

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
pub use hooks::{
    __fxstatat, __fxstatat64, __lxstat, __lxstat64, __open_2, __open64_2, __openat_2, __openat64_2,
    __xstat, __xstat64, fstatat, fstatat64, lstat, lstat64, open, open64, openat, openat64, stat,
    stat64, statx,
};
