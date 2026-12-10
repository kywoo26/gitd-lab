use core::ffi::c_int;

pub(crate) fn open_needs_mode(oflag: c_int) -> bool {
    (oflag & libc::O_CREAT) != 0 || (oflag & libc::O_TMPFILE) == libc::O_TMPFILE
}

#[cfg(not(test))]
mod imp {
    use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
    use core::ptr;
    use core::sync::atomic::AtomicPtr;

    use crate::{agent, config, counts, delay, fdtable, hooks, sys};

    type OpenFn = unsafe extern "C" fn(*const c_char, c_int, ...) -> c_int;
    type OpenAtFn = unsafe extern "C" fn(c_int, *const c_char, c_int, ...) -> c_int;
    type Open2Fn = unsafe extern "C" fn(*const c_char, c_int) -> c_int;
    type OpenAt2Fn = unsafe extern "C" fn(c_int, *const c_char, c_int) -> c_int;
    type CreatFn = unsafe extern "C" fn(*const c_char, libc::mode_t) -> c_int;
    type FopenFn = unsafe extern "C" fn(*const c_char, *const c_char) -> *mut libc::FILE;
    type CloseFn = unsafe extern "C" fn(c_int) -> c_int;
    type FcloseFn = unsafe extern "C" fn(*mut libc::FILE) -> c_int;

    fn after_open_fd(fd: c_int, oflag: c_int, flags_u32: u32, write_intent: bool) {
        if (oflag & libc::O_PATH) != 0 {
            fdtable::clear(fd);
            return;
        }
        if let Some(st) = sys::statx_fd(fd)
            && st.is_reg
        {
            if write_intent {
                fdtable::mark(fd);
            } else {
                fdtable::clear(fd);
            }
            agent::send_open(fd, flags_u32, st.id);
        } else {
            fdtable::clear(fd);
        }
    }

    fn finish_open_v2(fd: c_int, oflag: c_int) -> c_int {
        if fd >= 0 {
            let real_errno = crate::get_errno();
            after_open_fd(
                fd,
                oflag,
                oflag.cast_unsigned(),
                fdtable::is_write_open_flags(oflag),
            );
            crate::set_errno(real_errno);
        }
        fd
    }

    fn before_close_fd(fd: c_int) {
        agent::on_app_closing_fd(fd);
        if fd >= 0
            && fdtable::take(fd)
            && let Some(st) = sys::statx_fd(fd)
            && st.is_reg
        {
            agent::send_close_written(fd, st.id);
        }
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
                let Some(ptr) = hooks::resolve_real(&REAL, $sym) else {
                    crate::set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real C open* function.
                let real = unsafe { core::mem::transmute::<*mut c_void, $fn_ty>(ptr) };
                let state = crate::shim_state();
                if state == crate::STATE_V2
                    && let Some(_guard) = agent::HookGuard::enter()
                {
                    counts::inc_open();
                    crate::set_errno(saved_errno);
                    // SAFETY: Arguments match the intercepted C open* ABI.
                    let fd = unsafe {
                        match mode {
                            Some(m) => real($($dirfd,)? path, oflag, m),
                            None => real($($dirfd,)? path, oflag),
                        }
                    };
                    return finish_open_v2(fd, oflag);
                }
                if state == crate::STATE_V1 {
                    counts::inc_open();
                    delay::sleep_jittered_us(config::open_delay_us(), config::jitter_pct());
                }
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
                let Some(ptr) = hooks::resolve_real(&REAL, $sym) else {
                    crate::set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real fortified function.
                let real = unsafe { core::mem::transmute::<*mut c_void, $fn_ty>(ptr) };
                let state = crate::shim_state();
                if state == crate::STATE_V2
                    && let Some(_guard) = agent::HookGuard::enter()
                {
                    counts::inc_open();
                    crate::set_errno(saved_errno);
                    // SAFETY: Arguments match the intercepted fortified C ABI.
                    let fd = unsafe { real($($dirfd,)? path, oflag) };
                    return finish_open_v2(fd, oflag);
                }
                if state == crate::STATE_V1 {
                    counts::inc_open();
                    delay::sleep_jittered_us(config::open_delay_us(), config::jitter_pct());
                }
                crate::set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted fortified C ABI.
                unsafe { real($($dirfd,)? path, oflag) }
            }
        };
    }

    macro_rules! hook_creat {
        ($name:ident, $sym:expr) => {
            /// Intercepts `creat*` calls in v2 mode.
            ///
            /// # Safety
            /// `path` must be a valid NUL-terminated C string pointer.
            // SAFETY: Symbol name matches glibc's exported entry point for LD_PRELOAD interposition.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name(path: *const c_char, mode: libc::mode_t) -> c_int {
                static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
                let saved_errno = crate::get_errno();
                let Some(ptr) = hooks::resolve_real(&REAL, $sym) else {
                    crate::set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real creat* function.
                let real = unsafe { core::mem::transmute::<*mut c_void, CreatFn>(ptr) };
                if crate::shim_state() == crate::STATE_V2
                    && let Some(_guard) = agent::HookGuard::enter()
                {
                    counts::inc_open();
                    crate::set_errno(saved_errno);
                    // SAFETY: Arguments match the intercepted C creat* ABI.
                    let fd = unsafe { real(path, mode) };
                    return finish_open_v2(fd, libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC);
                }
                crate::set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted C creat* ABI.
                unsafe { real(path, mode) }
            }
        };
    }

    macro_rules! hook_fopen {
        ($name:ident, $sym:expr) => {
            /// Intercepts `fopen*` calls in v2 mode.
            ///
            /// # Safety
            /// `path` and `mode` must be valid NUL-terminated C string pointers.
            // SAFETY: Symbol name matches glibc's exported entry point for LD_PRELOAD interposition.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name(
                path: *const c_char,
                mode: *const c_char,
            ) -> *mut libc::FILE {
                static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
                let saved_errno = crate::get_errno();
                let Some(ptr) = hooks::resolve_real(&REAL, $sym) else {
                    crate::set_errno(libc::ENOSYS);
                    return ptr::null_mut();
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real fopen* function.
                let real = unsafe { core::mem::transmute::<*mut c_void, FopenFn>(ptr) };
                if crate::shim_state() == crate::STATE_V2
                    && let Some(_guard) = agent::HookGuard::enter()
                {
                    counts::inc_open();
                    crate::set_errno(saved_errno);
                    // SAFETY: Arguments match the intercepted C fopen* ABI.
                    let file = unsafe { real(path, mode) };
                    if !file.is_null() {
                        let real_errno = crate::get_errno();
                        // SAFETY: file is a non-null FILE* returned by real fopen*.
                        let fd = unsafe { libc::fileno(file) };
                        if fd >= 0 {
                            let mode_bytes = if mode.is_null() {
                                b"".as_slice()
                            } else {
                                // SAFETY: Non-null mode is a valid NUL-terminated C string.
                                unsafe { CStr::from_ptr(mode) }.to_bytes()
                            };
                            let (flags, write_intent) = fdtable::fopen_mode_info(mode_bytes);
                            after_open_fd(fd, 0, flags, write_intent);
                        }
                        crate::set_errno(real_errno);
                    }
                    return file;
                }
                crate::set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted C fopen* ABI.
                unsafe { real(path, mode) }
            }
        };
    }

    /// Intercepts `close` in v2 mode to report `CLOSE_WRITTEN` before closing the kernel fd.
    ///
    /// # Safety
    /// `fd` must satisfy the intercepted C `close` contract.
    // SAFETY: Symbol name matches glibc's exported close entry point for LD_PRELOAD interposition.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn close(fd: c_int) -> c_int {
        static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
        let saved_errno = crate::get_errno();
        let Some(ptr) = hooks::resolve_real(&REAL, c"close") else {
            crate::set_errno(libc::ENOSYS);
            return -1;
        };
        // SAFETY: dlsym(RTLD_NEXT, c"close") returned the address of the real close function.
        let real = unsafe { core::mem::transmute::<*mut c_void, CloseFn>(ptr) };
        if crate::shim_state() == crate::STATE_V2
            && let Some(_guard) = agent::HookGuard::enter()
        {
            counts::inc_close();
            before_close_fd(fd);
            crate::set_errno(saved_errno);
            // SAFETY: fd matches the intercepted C close ABI.
            return unsafe { real(fd) };
        }
        crate::set_errno(saved_errno);
        // SAFETY: fd matches the intercepted C close ABI.
        unsafe { real(fd) }
    }

    /// Intercepts `fclose` in v2 mode to flush stdio and report `CLOSE_WRITTEN` before closing.
    ///
    /// # Safety
    /// `stream` must be a valid open `FILE*` pointer.
    // SAFETY: Symbol name matches glibc's exported fclose entry point for LD_PRELOAD interposition.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn fclose(stream: *mut libc::FILE) -> c_int {
        static REAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
        let saved_errno = crate::get_errno();
        let Some(ptr) = hooks::resolve_real(&REAL, c"fclose") else {
            crate::set_errno(libc::ENOSYS);
            return libc::EOF;
        };
        // SAFETY: dlsym(RTLD_NEXT, c"fclose") returned the address of the real fclose function.
        let real = unsafe { core::mem::transmute::<*mut c_void, FcloseFn>(ptr) };
        if crate::shim_state() == crate::STATE_V2
            && let Some(_guard) = agent::HookGuard::enter()
        {
            counts::inc_close();
            if !stream.is_null() {
                // SAFETY: stream is a non-null FILE* passed to fclose.
                let fd = unsafe { libc::fileno(stream) };
                if fd >= 0 {
                    agent::on_app_closing_fd(fd);
                    if fdtable::take(fd) {
                        // SAFETY: Flushing buffered stdio ensures written bytes exist before /proc scan.
                        unsafe { libc::fflush(stream) };
                        if let Some(st) = sys::statx_fd(fd)
                            && st.is_reg
                        {
                            agent::send_close_written(fd, st.id);
                        }
                    }
                }
            }
            crate::set_errno(saved_errno);
            // SAFETY: stream matches the intercepted C fclose ABI.
            return unsafe { real(stream) };
        }
        crate::set_errno(saved_errno);
        // SAFETY: stream matches the intercepted C fclose ABI.
        unsafe { real(stream) }
    }

    hook_variadic!(open, c"open", OpenFn);
    hook_variadic!(open64, c"open64", OpenFn);
    hook_variadic!(openat, c"openat", OpenAtFn, dirfd: c_int);
    hook_variadic!(openat64, c"openat64", OpenAtFn, dirfd: c_int);
    hook_fortified!(__open_2, c"__open_2", Open2Fn);
    hook_fortified!(__open64_2, c"__open64_2", Open2Fn);
    hook_fortified!(__openat_2, c"__openat_2", OpenAt2Fn, dirfd: c_int);
    hook_fortified!(__openat64_2, c"__openat64_2", OpenAt2Fn, dirfd: c_int);
    hook_creat!(creat, c"creat");
    hook_creat!(creat64, c"creat64");
    hook_fopen!(fopen, c"fopen");
    hook_fopen!(fopen64, c"fopen64");
}

#[cfg(not(test))]
pub use imp::{
    __open_2, __open64_2, __openat_2, __openat64_2, close, creat, creat64, fclose, fopen, fopen64,
    open, open64, openat, openat64,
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
