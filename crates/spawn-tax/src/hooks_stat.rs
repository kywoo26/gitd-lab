#[cfg(not(test))]
mod imp {
    use core::ffi::{c_char, c_int, c_uint, c_void};
    use core::ptr;
    use core::sync::atomic::AtomicPtr;

    use crate::{agent, config, counts, delay, hooks};

    macro_rules! hook_stat {
        ($name:ident, $sym:expr, $v1_tax:expr, ($($arg:ident : $ty:ty),+)) => {
            /// Intercepts libc `stat*` call, counts and delays it, and forwards to the real symbol.
            ///
            /// # Safety
            /// Path/fd and output buffer pointers must satisfy the intercepted C `stat*` contract.
            // SAFETY: Symbol name matches glibc's exported entry point for LD_PRELOAD interposition.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name($($arg: $ty),+) -> c_int {
                type RealFn = unsafe extern "C" fn($($ty),+) -> c_int;
                static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
                let saved_errno = crate::get_errno();
                let Some(ptr) = hooks::resolve_real(&REAL, $sym) else {
                    crate::set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real C stat* function.
                let real = unsafe { core::mem::transmute::<*mut c_void, RealFn>(ptr) };
                let state = crate::shim_state();
                if $v1_tax && state == crate::STATE_V1 {
                    counts::inc_stat();
                    delay::sleep_jittered_us(config::stat_delay_us(), config::jitter_pct());
                } else if state == crate::STATE_V2
                    && let Some(_guard) = agent::HookGuard::enter()
                {
                    counts::inc_stat();
                    delay::burn_us(config::stat_us());
                }
                crate::set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted C stat* ABI.
                unsafe { real($($arg),+) }
            }
        };
    }

    hook_stat!(stat, c"stat", true, (path: *const c_char, buf: *mut c_void));
    hook_stat!(stat64, c"stat64", true, (path: *const c_char, buf: *mut c_void));
    hook_stat!(lstat, c"lstat", true, (path: *const c_char, buf: *mut c_void));
    hook_stat!(lstat64, c"lstat64", true, (path: *const c_char, buf: *mut c_void));
    hook_stat!(
        fstatat,
        c"fstatat",
        true,
        (dirfd: c_int, path: *const c_char, buf: *mut c_void, flags: c_int)
    );
    hook_stat!(
        fstatat64,
        c"fstatat64",
        true,
        (dirfd: c_int, path: *const c_char, buf: *mut c_void, flags: c_int)
    );
    hook_stat!(
        statx,
        c"statx",
        true,
        (
            dirfd: c_int,
            path: *const c_char,
            flags: c_int,
            mask: c_uint,
            buf: *mut c_void
        )
    );
    hook_stat!(
        __xstat,
        c"__xstat",
        true,
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __xstat64,
        c"__xstat64",
        true,
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __lxstat,
        c"__lxstat",
        true,
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __lxstat64,
        c"__lxstat64",
        true,
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __fxstatat,
        c"__fxstatat",
        true,
        (
            ver: c_int,
            dirfd: c_int,
            path: *const c_char,
            buf: *mut c_void,
            flags: c_int
        )
    );
    hook_stat!(
        __fxstatat64,
        c"__fxstatat64",
        true,
        (
            ver: c_int,
            dirfd: c_int,
            path: *const c_char,
            buf: *mut c_void,
            flags: c_int
        )
    );

    // v2 counts fstat* as well, while keeping v1 behavior untouched when SPAWN_TAX_AGENT is unset.
    hook_stat!(fstat, c"fstat", false, (fd: c_int, buf: *mut c_void));
    hook_stat!(fstat64, c"fstat64", false, (fd: c_int, buf: *mut c_void));
    hook_stat!(
        __fxstat,
        c"__fxstat",
        false,
        (ver: c_int, fd: c_int, buf: *mut c_void)
    );
    hook_stat!(
        __fxstat64,
        c"__fxstat64",
        false,
        (ver: c_int, fd: c_int, buf: *mut c_void)
    );
}

#[cfg(not(test))]
pub use imp::{
    __fxstat, __fxstat64, __fxstatat, __fxstatat64, __lxstat, __lxstat64, __xstat, __xstat64,
    fstat, fstat64, fstatat, fstatat64, lstat, lstat64, stat, stat64, statx,
};
