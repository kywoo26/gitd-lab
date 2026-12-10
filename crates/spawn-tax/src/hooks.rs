use core::ffi::c_int;

pub(crate) fn open_needs_mode(oflag: c_int) -> bool {
    (oflag & libc::O_CREAT) != 0 || (oflag & libc::O_TMPFILE) == libc::O_TMPFILE
}

#[cfg(not(test))]
mod imp {
    use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
    use core::ptr;
    use core::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

    use crate::{agent, config, counts, delay, images, log, sys};

    static INIT_PID: AtomicI32 = AtomicI32::new(0);

    type OpenFn = unsafe extern "C" fn(*const c_char, c_int, ...) -> c_int;
    type OpenAtFn = unsafe extern "C" fn(c_int, *const c_char, c_int, ...) -> c_int;
    type Open2Fn = unsafe extern "C" fn(*const c_char, c_int) -> c_int;
    type OpenAt2Fn = unsafe extern "C" fn(c_int, *const c_char, c_int) -> c_int;
    type DlopenFn = unsafe extern "C" fn(*const c_char, c_int) -> *mut c_void;

    #[used]
    // SAFETY: ELF .init_array runs init_shim once when the dynamic linker loads this library.
    #[unsafe(link_section = ".init_array")]
    static INIT_ARRAY: extern "C" fn() = init_shim;

    #[used]
    // SAFETY: ELF .fini_array runs fini_shim when the process unloads this library on normal exit.
    #[unsafe(link_section = ".fini_array")]
    static FINI_ARRAY: extern "C" fn() = fini_shim;

    extern "C" fn handle_sigusr1(_sig: c_int) {
        let saved_errno = crate::get_errno();
        if log::has_log() {
            let pid = sys::raw_getpid();
            let state = crate::shim_state();
            if state == crate::STATE_V2 {
                log::write_v2_count_line(pid, counts::snapshot());
            } else if state == crate::STATE_V1 {
                log::write_count_line(pid, counts::open(), counts::stat());
            }
        }
        crate::set_errno(saved_errno);
    }

    fn install_sigusr1() {
        // SAFETY: All-zero bit pattern is valid initialization for libc::sigaction before setting fields.
        let mut sa: libc::sigaction = unsafe { core::mem::zeroed() };
        sa.sa_sigaction = (handle_sigusr1 as extern "C" fn(c_int) as *const ()).addr();
        sa.sa_flags = libc::SA_RESTART;
        // SAFETY: sa.sa_mask points to a valid stack sigset_t.
        unsafe { libc::sigemptyset(&raw mut sa.sa_mask) };
        // SAFETY: sa is initialized with an async-signal-safe handler and oldact is null.
        unsafe { libc::sigaction(libc::SIGUSR1, &raw const sa, ptr::null_mut()) };
    }

    fn init_v2(pid: i32, sock_path: &[u8]) {
        agent::init(sock_path);
        if log::init_log_path() {
            install_sigusr1();
            log::write_proc_line(pid);
        }
        let mut exe_buf = [0_u8; 4096];
        let n = sys::raw_readlinkat(libc::AT_FDCWD, c"/proc/self/exe".as_ptr(), &mut exe_buf);
        let exe = usize::try_from(n)
            .ok()
            .and_then(|l| exe_buf.get(..l))
            .unwrap_or(b"");
        // SAFETY: "/proc/self/exe" is a static NUL-terminated string.
        let st = unsafe { sys::statx_path(libc::AT_FDCWD, c"/proc/self/exe".as_ptr(), 0) };
        if let Some(st) = st
            && st.is_reg
            && !exe.is_empty()
        {
            let parent_pid = u32::try_from(sys::raw_getppid()).unwrap_or(0);
            if let Some(resp) = agent::send_proc_start(parent_pid, st.id, exe)
                && let Some(cfg) = resp.proc_config
            {
                config::set_proc_config(cfg);
            }
        }
        if agent::is_alive() {
            images::send_initial_images((init_shim as *const ()).cast::<c_void>());
        }
        crate::SHIM_STATE.store(crate::STATE_V2, Ordering::Release);
    }

    extern "C" fn init_shim() {
        if crate::SHIM_STATE
            .compare_exchange(
                crate::STATE_UNINIT,
                crate::STATE_INITING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return;
        }
        let saved_errno = crate::get_errno();
        let pid = sys::raw_getpid();
        INIT_PID.store(pid, Ordering::Release);
        if let Some(sock_path) = config::getenv_bytes(c"SPAWN_TAX_AGENT").filter(|b| !b.is_empty())
        {
            init_v2(pid, sock_path);
        } else {
            let startup = config::load_from_env();
            delay::init_rng();
            if log::init_log_path() {
                install_sigusr1();
                log::write_proc_line(pid);
            }
            crate::SHIM_STATE.store(crate::STATE_V1, Ordering::Release);
            delay::sleep_ns(delay::apply_jitter(
                startup.proc_ms.saturating_mul(1_000_000),
                startup.jitter_pct,
                delay::next_rand(),
            ));
        }
        crate::set_errno(saved_errno);
    }

    extern "C" fn fini_shim() {
        let saved_errno = crate::get_errno();
        let prev = crate::SHIM_STATE.swap(crate::STATE_FINI, Ordering::AcqRel);
        let pid = sys::raw_getpid();
        let is_init_pid = pid == INIT_PID.load(Ordering::Acquire);
        if prev == crate::STATE_V1 {
            if log::has_log() && is_init_pid {
                log::write_count_line(pid, counts::open(), counts::stat());
            }
        } else if prev == crate::STATE_V2 {
            if is_init_pid {
                agent::send_bye();
                if log::has_log() {
                    log::write_v2_count_line(pid, counts::snapshot());
                }
            } else {
                agent::close_current_thread_conn();
            }
        }
        crate::set_errno(saved_errno);
    }

    fn resolve_real(slot: &AtomicPtr<c_void>, symbol: &CStr) -> Option<*mut c_void> {
        let cached = slot.load(Ordering::Acquire);
        if !cached.is_null() {
            return Some(cached);
        }
        // SAFETY: RTLD_NEXT and a static NUL-terminated CStr symbol are valid inputs to dlsym.
        let ptr = unsafe { libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        slot.store(ptr, Ordering::Release);
        Some(ptr)
    }

    fn resolve_and_tax(
        slot: &AtomicPtr<c_void>,
        symbol: &CStr,
        inc: fn(),
        delay_us: u64,
    ) -> Option<*mut c_void> {
        if crate::shim_state() == crate::STATE_V1 {
            inc();
            delay::sleep_jittered_us(delay_us, config::jitter_pct());
        }
        resolve_real(slot, symbol)
    }

    /// Intercepts `dlopen` to report newly loaded shared objects in v2 mode.
    ///
    /// # Safety
    /// `filename` must be null or a valid NUL-terminated C string pointer.
    // SAFETY: Symbol name matches glibc's exported dlopen entry point for LD_PRELOAD interposition.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void {
        static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
        let saved_errno = crate::get_errno();
        let Some(ptr) = resolve_real(&REAL, c"dlopen") else {
            crate::set_errno(libc::ENOSYS);
            return ptr::null_mut();
        };
        // SAFETY: dlsym(RTLD_NEXT, c"dlopen") returned the address of the real dlopen function.
        let real = unsafe { core::mem::transmute::<*mut c_void, DlopenFn>(ptr) };
        crate::set_errno(saved_errno);
        // SAFETY: Arguments match the intercepted C dlopen ABI.
        let handle = unsafe { real(filename, flags) };
        if crate::shim_state() == crate::STATE_V2 && !handle.is_null() && !filename.is_null() {
            let real_errno = crate::get_errno();
            if let Some(_guard) = agent::HookGuard::enter() {
                // SAFETY: handle is non-null from real dlopen and filename is non-null.
                unsafe { images::on_dlopen(handle, filename) };
            }
            crate::set_errno(real_errno);
        }
        handle
    }

    macro_rules! hook_variadic {
        ($name:ident, $sym:expr, $fn_ty:ty $(, $dirfd:ident : $dirfd_ty:ty)?) => {
            /// Intercepts libc `open*` variadic call and forwards optional `mode_t`.
            ///
            /// # Safety
            /// `path` must be a valid NUL-terminated C string, and callers passing `O_CREAT` or
            /// `O_TMPFILE` must supply a `mode_t` variadic argument.
            // SAFETY: Symbol name matches glibc's exported entry point for LD_PRELOAD interposition.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name($($dirfd: $dirfd_ty,)? path: *const c_char, oflag: c_int, mut args: ...) -> c_int {
                static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
                let saved_errno = crate::get_errno();
                // SAFETY: Caller passes a mode_t whenever open_needs_mode(oflag) is true.
                let mode = super::open_needs_mode(oflag).then(|| unsafe { args.next_arg::<c_uint>() });
                let Some(ptr) =
                    resolve_and_tax(&REAL, $sym, counts::inc_open, config::open_delay_us())
                else {
                    crate::set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real C open* function.
                let real = unsafe { core::mem::transmute::<*mut c_void, $fn_ty>(ptr) };
                crate::set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted C open* ABI.
                unsafe {
                    match mode {
                        Some(m) => real($($dirfd,)? path, oflag, m),
                        None => real($($dirfd,)? path, oflag),
                    }
                }
            }
        };
    }

    macro_rules! hook_fortified {
        ($name:ident, $sym:expr, $fn_ty:ty $(, $dirfd:ident : $dirfd_ty:ty)?) => {
            /// Intercepts fortified glibc `__open*_2` call.
            ///
            /// # Safety
            /// `path` must be a valid NUL-terminated C string and `oflag` must satisfy glibc rules.
            // SAFETY: Symbol name matches glibc's fortified entry point.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name($($dirfd: $dirfd_ty,)? path: *const c_char, oflag: c_int) -> c_int {
                static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
                let saved_errno = crate::get_errno();
                let Some(ptr) =
                    resolve_and_tax(&REAL, $sym, counts::inc_open, config::open_delay_us())
                else {
                    crate::set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real fortified function.
                let real = unsafe { core::mem::transmute::<*mut c_void, $fn_ty>(ptr) };
                crate::set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted fortified C ABI.
                unsafe { real($($dirfd,)? path, oflag) }
            }
        };
    }

    macro_rules! hook_stat {
        ($name:ident, $sym:expr, ($($arg:ident : $ty:ty),+)) => {
            /// Intercepts libc `stat*` call, counts and delays it, and forwards to the real symbol.
            ///
            /// # Safety
            /// Path and output buffer pointers must satisfy the intercepted C `stat*` contract.
            // SAFETY: Symbol name matches glibc's exported entry point for LD_PRELOAD interposition.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name($($arg: $ty),+) -> c_int {
                type RealFn = unsafe extern "C" fn($($ty),+) -> c_int;
                static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
                let saved_errno = crate::get_errno();
                let Some(ptr) =
                    resolve_and_tax(&REAL, $sym, counts::inc_stat, config::stat_delay_us())
                else {
                    crate::set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real C stat* function.
                let real = unsafe { core::mem::transmute::<*mut c_void, RealFn>(ptr) };
                crate::set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted C stat* ABI.
                unsafe { real($($arg),+) }
            }
        };
    }

    hook_variadic!(open, c"open", OpenFn);
    hook_variadic!(open64, c"open64", OpenFn);
    hook_variadic!(openat, c"openat", OpenAtFn, dirfd: c_int);
    hook_variadic!(openat64, c"openat64", OpenAtFn, dirfd: c_int);
    hook_fortified!(__open_2, c"__open_2", Open2Fn);
    hook_fortified!(__open64_2, c"__open64_2", Open2Fn);
    hook_fortified!(__openat_2, c"__openat_2", OpenAt2Fn, dirfd: c_int);
    hook_fortified!(__openat64_2, c"__openat64_2", OpenAt2Fn, dirfd: c_int);

    hook_stat!(stat, c"stat", (path: *const c_char, buf: *mut c_void));
    hook_stat!(stat64, c"stat64", (path: *const c_char, buf: *mut c_void));
    hook_stat!(lstat, c"lstat", (path: *const c_char, buf: *mut c_void));
    hook_stat!(lstat64, c"lstat64", (path: *const c_char, buf: *mut c_void));
    hook_stat!(
        fstatat,
        c"fstatat",
        (dirfd: c_int, path: *const c_char, buf: *mut c_void, flags: c_int)
    );
    hook_stat!(
        fstatat64,
        c"fstatat64",
        (dirfd: c_int, path: *const c_char, buf: *mut c_void, flags: c_int)
    );
    hook_stat!(
        statx,
        c"statx",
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
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __xstat64,
        c"__xstat64",
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __lxstat,
        c"__lxstat",
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __lxstat64,
        c"__lxstat64",
        (ver: c_int, path: *const c_char, buf: *mut c_void)
    );
    hook_stat!(
        __fxstatat,
        c"__fxstatat",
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
        (
            ver: c_int,
            dirfd: c_int,
            path: *const c_char,
            buf: *mut c_void,
            flags: c_int
        )
    );
}

#[cfg(not(test))]
pub use imp::{
    __fxstatat, __fxstatat64, __lxstat, __lxstat64, __open_2, __open64_2, __openat_2, __openat64_2,
    __xstat, __xstat64, dlopen, fstatat, fstatat64, lstat, lstat64, open, open64, openat, openat64,
    stat, stat64, statx,
};

#[cfg(test)]
mod tests {
    use super::open_needs_mode;

    #[test]
    fn open_needs_mode_checks_creat_and_tmpfile_bits() {
        assert!(!open_needs_mode(libc::O_RDONLY));
        assert!(!open_needs_mode(libc::O_DIRECTORY));
        assert!(open_needs_mode(libc::O_WRONLY | libc::O_CREAT));
        assert!(open_needs_mode(libc::O_RDWR | libc::O_TMPFILE));
    }
}
