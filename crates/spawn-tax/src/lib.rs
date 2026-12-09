//! Linux `LD_PRELOAD` shim that injects configurable process-start and `open*` delays.
//!
//! Builds as an empty crate on non-Linux targets so the workspace checks everywhere.

#[cfg(target_os = "linux")]
mod logic {
    use core::ffi::c_int;

    pub(super) const DEFAULT_JITTER_PCT: u64 = 20;

    pub(super) fn parse_u64(bytes: &[u8], default: u64) -> u64 {
        if bytes.is_empty() {
            return default;
        }
        let mut acc: u64 = 0;
        for &b in bytes {
            if !b.is_ascii_digit() {
                return default;
            }
            let Some(next) = acc
                .checked_mul(10)
                .and_then(|v| v.checked_add(u64::from(b - b'0')))
            else {
                return default;
            };
            acc = next;
        }
        acc
    }

    pub(super) fn splitmix64(mut z: u64) -> u64 {
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub(super) fn apply_jitter(mean_ns: u64, jitter_pct: u64, rand: u64) -> u64 {
        let pct = jitter_pct.min(100);
        if mean_ns == 0 || pct == 0 {
            return mean_ns;
        }
        let mean = u128::from(mean_ns);
        let spread = mean.saturating_mul(u128::from(pct)) / 100;
        if spread == 0 {
            return mean_ns;
        }
        let result = (mean - spread) + (u128::from(rand) % (spread * 2 + 1));
        u64::try_from(result).unwrap_or(u64::MAX)
    }

    pub(super) fn open_needs_mode(oflag: c_int) -> bool {
        (oflag & libc::O_CREAT) != 0 || (oflag & libc::O_TMPFILE) == libc::O_TMPFILE
    }

    pub(super) fn write_bytes(buf: &mut [u8], pos: &mut usize, src: &[u8]) {
        let n = buf.len().saturating_sub(*pos).min(src.len());
        if let (Some(dst), Some(s)) = (buf.get_mut(*pos..(*pos + n)), src.get(..n)) {
            dst.copy_from_slice(s);
            *pos += n;
        }
    }

    fn write_u64(buf: &mut [u8], pos: &mut usize, mut val: u64) {
        let mut tmp = [0_u8; 20];
        let mut idx = tmp.len();
        loop {
            idx -= 1;
            if let Some(slot) = tmp.get_mut(idx) {
                *slot = b'0' + u8::try_from(val % 10).unwrap_or(0);
            }
            val /= 10;
            if val == 0 {
                break;
            }
        }
        if let Some(slice) = tmp.get(idx..) {
            write_bytes(buf, pos, slice);
        }
    }

    pub(super) fn format_proc_line(buf: &mut [u8], pid: u64, exe: &[u8]) -> usize {
        let mut pos = 0;
        if let Some(head) = buf.get_mut(..buf.len().saturating_sub(1)) {
            write_bytes(head, &mut pos, b"P ");
            write_u64(head, &mut pos, pid);
            write_bytes(head, &mut pos, b" ");
            for &b in exe {
                let Some(slot) = head.get_mut(pos) else { break };
                *slot = if b == b'\n' || b == b'\r' { b'?' } else { b };
                pos += 1;
            }
        }
        if let Some(slot) = buf.get_mut(pos) {
            *slot = b'\n';
            pos += 1;
        }
        pos
    }

    pub(super) fn format_open_line(buf: &mut [u8], pid: u64, count: u64) -> usize {
        let mut pos = 0;
        write_bytes(buf, &mut pos, b"O ");
        write_u64(buf, &mut pos, pid);
        write_bytes(buf, &mut pos, b" ");
        write_u64(buf, &mut pos, count);
        write_bytes(buf, &mut pos, b"\n");
        pos
    }
}

#[cfg(all(target_os = "linux", not(test)))]
mod hooks {
    use core::cell::UnsafeCell;
    use core::ffi::{CStr, c_char, c_int, c_long, c_uint, c_void};
    use core::ptr;
    use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU64, AtomicUsize, Ordering};

    use super::logic;

    const PATH_MAX: usize = 4096;
    struct PathBufCell(UnsafeCell<[u8; PATH_MAX]>);

    // SAFETY: LOG_PATH is written once in init_shim before LOG_PATH_LEN is published with Release.
    unsafe impl Sync for PathBufCell {}

    static INITIALIZED: AtomicBool = AtomicBool::new(false);
    static INIT_PID: AtomicI32 = AtomicI32::new(0);
    static OPEN_DELAY_US: AtomicU64 = AtomicU64::new(0);
    static JITTER_PCT: AtomicU64 = AtomicU64::new(logic::DEFAULT_JITTER_PCT);
    static OPEN_COUNT: AtomicU64 = AtomicU64::new(0);
    static RNG_STATE: AtomicU64 = AtomicU64::new(0);
    static LOG_PATH_LEN: AtomicUsize = AtomicUsize::new(0);
    static LOG_PATH: PathBufCell = PathBufCell(UnsafeCell::new([0; PATH_MAX]));

    type OpenFn = unsafe extern "C" fn(*const c_char, c_int, ...) -> c_int;
    type OpenAtFn = unsafe extern "C" fn(c_int, *const c_char, c_int, ...) -> c_int;
    type Open2Fn = unsafe extern "C" fn(*const c_char, c_int) -> c_int;
    type OpenAt2Fn = unsafe extern "C" fn(c_int, *const c_char, c_int) -> c_int;

    #[used]
    // SAFETY: ELF .init_array runs init_shim once when the dynamic linker loads this library.
    #[unsafe(link_section = ".init_array")]
    static INIT_ARRAY: extern "C" fn() = init_shim;

    #[used]
    // SAFETY: ELF .fini_array runs fini_shim when the process unloads this library on normal exit.
    #[unsafe(link_section = ".fini_array")]
    static FINI_ARRAY: extern "C" fn() = fini_shim;

    fn get_errno() -> c_int {
        // SAFETY: __errno_location always returns a valid thread-local pointer to errno.
        unsafe { *libc::__errno_location() }
    }

    fn set_errno(val: c_int) {
        // SAFETY: __errno_location always returns a valid thread-local pointer to errno.
        unsafe { *libc::__errno_location() = val };
    }

    fn getenv_bytes(name: &CStr) -> Option<&'static [u8]> {
        // SAFETY: name is a static NUL-terminated string; getenv is read-only under our usage.
        let ptr = unsafe { libc::getenv(name.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: getenv returns a valid NUL-terminated environment string when non-null.
        Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
    }

    fn getenv_u64(name: &CStr, default: u64) -> u64 {
        getenv_bytes(name).map_or(default, |b| logic::parse_u64(b, default))
    }

    fn store_log_path() {
        let Some(raw) = getenv_bytes(c"SPAWN_TAX_LOG").filter(|b| !b.is_empty()) else {
            return;
        };
        // SAFETY: Only init_shim calls store_log_path once before LOG_PATH_LEN is published.
        let dst = unsafe { &mut *LOG_PATH.0.get() };
        let mut pos = 0;
        if raw.first() != Some(&b'/') {
            let mut cwd = [0_u8; PATH_MAX];
            // SAFETY: cwd is a writable PATH_MAX buffer for getcwd.
            if unsafe { libc::getcwd(cwd.as_mut_ptr().cast::<c_char>(), cwd.len()) }.is_null() {
                return;
            }
            // SAFETY: getcwd NUL-terminates cwd on success.
            let cwd_bytes = unsafe { CStr::from_ptr(cwd.as_ptr().cast::<c_char>()) }.to_bytes();
            let need_sep = usize::from(!cwd_bytes.ends_with(b"/"));
            if cwd_bytes.len() + need_sep + raw.len() >= dst.len() {
                return;
            }
            logic::write_bytes(dst, &mut pos, cwd_bytes);
            if need_sep == 1 {
                logic::write_bytes(dst, &mut pos, b"/");
            }
        } else if raw.len() >= dst.len() {
            return;
        }
        logic::write_bytes(dst, &mut pos, raw);
        if let Some(nul) = dst.get_mut(pos) {
            *nul = 0;
            LOG_PATH_LEN.store(pos, Ordering::Release);
        }
    }

    fn seed_rng() -> u64 {
        let mut seed: u64 = 0;
        let buf = (&raw mut seed).cast::<c_void>();
        // SAFETY: seed is an 8-byte stack u64 and GRND_NONBLOCK never blocks during early init.
        if unsafe { libc::getrandom(buf, core::mem::size_of::<u64>(), libc::GRND_NONBLOCK) } == 8 {
            return logic::splitmix64(seed);
        }
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: ts is a valid stack timespec struct.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
        // SAFETY: getpid has no preconditions.
        let pid = u64::from(unsafe { libc::getpid() }.unsigned_abs());
        let sec = u64::try_from(ts.tv_sec).unwrap_or(0);
        let nsec = u64::try_from(ts.tv_nsec).unwrap_or(0);
        let addr = u64::try_from((&raw const seed).addr()).unwrap_or(0);
        logic::splitmix64(sec ^ nsec.rotate_left(21) ^ pid.rotate_left(37) ^ addr)
    }

    fn next_rand() -> u64 {
        logic::splitmix64(RNG_STATE.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed))
    }

    fn sleep_ns(ns: u64) {
        if ns == 0 {
            return;
        }
        let Ok(secs) = libc::time_t::try_from(ns / 1_000_000_000) else {
            return;
        };
        let Ok(nanos) = c_long::try_from(ns % 1_000_000_000) else {
            return;
        };
        let mut req = libc::timespec {
            tv_sec: secs,
            tv_nsec: nanos,
        };
        let mut rem = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        loop {
            // SAFETY: req and rem point to valid stack timespec structs.
            if unsafe { libc::nanosleep(&raw const req, &raw mut rem) } == 0
                || get_errno() != libc::EINTR
            {
                break;
            }
            req = rem;
        }
    }

    fn append_log_line(line: &[u8]) {
        if LOG_PATH_LEN.load(Ordering::Acquire) == 0 || line.is_empty() {
            return;
        }
        // SAFETY: LOG_PATH_LEN > 0 was published with Release after writing NUL-terminated bytes.
        let path_ptr = unsafe { (*LOG_PATH.0.get()).as_ptr().cast::<c_char>() };
        let flags = c_long::from(libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND | libc::O_CLOEXEC);
        // SAFETY: Raw SYS_openat bypasses PLT open* hooks so shim logging never recurses or counts.
        let raw_fd = unsafe {
            libc::syscall(
                libc::SYS_openat,
                c_long::from(libc::AT_FDCWD),
                path_ptr,
                flags,
                0o666_i64,
            )
        };
        let Some(fd) = c_int::try_from(raw_fd).ok().filter(|&f| f >= 0) else {
            return;
        };
        loop {
            // SAFETY: fd is an open file descriptor and line points to initialized bytes.
            let rc = unsafe { libc::write(fd, line.as_ptr().cast::<c_void>(), line.len()) };
            if rc >= 0 || get_errno() != libc::EINTR {
                break;
            }
        }
        // SAFETY: fd was opened above and is not referenced again.
        unsafe { libc::close(fd) };
    }

    extern "C" fn init_shim() {
        if INITIALIZED.swap(true, Ordering::AcqRel) {
            return;
        }
        let saved_errno = get_errno();
        // SAFETY: getpid has no preconditions.
        let pid = unsafe { libc::getpid() };
        INIT_PID.store(pid, Ordering::Release);
        let proc_ms = getenv_u64(c"SPAWN_TAX_PROC_MS", 0);
        let jitter_pct = getenv_u64(c"SPAWN_TAX_JITTER_PCT", logic::DEFAULT_JITTER_PCT).min(100);
        JITTER_PCT.store(jitter_pct, Ordering::Relaxed);
        OPEN_DELAY_US.store(getenv_u64(c"SPAWN_TAX_OPEN_US", 0), Ordering::Relaxed);
        RNG_STATE.store(seed_rng(), Ordering::Relaxed);
        store_log_path();
        if LOG_PATH_LEN.load(Ordering::Acquire) > 0 {
            let mut exe_buf = [0_u8; PATH_MAX];
            // SAFETY: /proc/self/exe is NUL-terminated and exe_buf is writable up to PATH_MAX bytes.
            let n = unsafe {
                libc::readlink(
                    c"/proc/self/exe".as_ptr(),
                    exe_buf.as_mut_ptr().cast::<c_char>(),
                    exe_buf.len(),
                )
            };
            let exe = usize::try_from(n)
                .ok()
                .and_then(|l| exe_buf.get(..l))
                .unwrap_or(b"<unknown>");
            let mut line_buf = [0_u8; PATH_MAX + 64];
            let len = logic::format_proc_line(&mut line_buf, u64::from(pid.unsigned_abs()), exe);
            if let Some(line) = line_buf.get(..len) {
                append_log_line(line);
            }
        }
        sleep_ns(logic::apply_jitter(
            proc_ms.saturating_mul(1_000_000),
            jitter_pct,
            next_rand(),
        ));
        set_errno(saved_errno);
    }

    extern "C" fn fini_shim() {
        let saved_errno = get_errno();
        if LOG_PATH_LEN.load(Ordering::Acquire) > 0 {
            // SAFETY: getpid has no preconditions.
            let pid = unsafe { libc::getpid() };
            if pid == INIT_PID.load(Ordering::Acquire) {
                let mut line_buf = [0_u8; 64];
                let len = logic::format_open_line(
                    &mut line_buf,
                    u64::from(pid.unsigned_abs()),
                    OPEN_COUNT.load(Ordering::Relaxed),
                );
                if let Some(line) = line_buf.get(..len) {
                    append_log_line(line);
                }
            }
        }
        set_errno(saved_errno);
    }

    fn resolve_and_tax(slot: &AtomicPtr<c_void>, symbol: &CStr) -> Option<*mut c_void> {
        OPEN_COUNT.fetch_add(1, Ordering::Relaxed);
        let open_us = OPEN_DELAY_US.load(Ordering::Relaxed);
        if open_us > 0 {
            let nanos = logic::apply_jitter(
                open_us.saturating_mul(1_000),
                JITTER_PCT.load(Ordering::Relaxed),
                next_rand(),
            );
            sleep_ns(nanos);
        }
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
                let saved_errno = get_errno();
                // SAFETY: Caller passes a mode_t whenever open_needs_mode(oflag) is true.
                let mode = logic::open_needs_mode(oflag).then(|| unsafe { args.next_arg::<c_uint>() });
                let Some(ptr) = resolve_and_tax(&REAL, $sym) else {
                    set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real C open* function.
                let real = unsafe { core::mem::transmute::<*mut c_void, $fn_ty>(ptr) };
                set_errno(saved_errno);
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
                let saved_errno = get_errno();
                let Some(ptr) = resolve_and_tax(&REAL, $sym) else {
                    set_errno(libc::ENOSYS);
                    return -1;
                };
                // SAFETY: dlsym(RTLD_NEXT, ...) returned the address of the real fortified function.
                let real = unsafe { core::mem::transmute::<*mut c_void, $fn_ty>(ptr) };
                set_errno(saved_errno);
                // SAFETY: Arguments match the intercepted fortified C ABI.
                unsafe { real($($dirfd,)? path, oflag) }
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
}

#[cfg(all(target_os = "linux", not(test)))]
pub use hooks::{__open_2, __open64_2, __openat_2, __openat64_2, open, open64, openat, openat64};

#[cfg(all(target_os = "linux", test))]
mod tests {
    use super::logic;

    #[test]
    fn parse_u64_handles_valid_and_invalid_inputs() {
        assert_eq!(logic::parse_u64(b"0", 7), 0);
        assert_eq!(logic::parse_u64(b"42", 7), 42);
        for bad in [b"".as_slice(), b"-5", b"12ms", b"99999999999999999999999"] {
            assert_eq!(logic::parse_u64(bad, 7), 7);
        }
    }

    #[test]
    fn apply_jitter_respects_bounds() {
        assert_eq!(logic::DEFAULT_JITTER_PCT, 20);
        assert_ne!(logic::splitmix64(0), logic::splitmix64(1));
        assert_eq!(logic::apply_jitter(0, 20, 12345), 0);
        assert_eq!(logic::apply_jitter(5_000_000, 0, 12345), 5_000_000);
        for r in [0, 1, 99, 1_000_000, u64::MAX] {
            assert!((8_000..=12_000).contains(&logic::apply_jitter(10_000, 20, r)));
            assert!(logic::apply_jitter(1_000, 500, r) <= 2_000);
        }
    }

    #[test]
    fn open_needs_mode_checks_creat_and_tmpfile_bits() {
        assert!(!logic::open_needs_mode(libc::O_RDONLY));
        assert!(!logic::open_needs_mode(libc::O_DIRECTORY));
        assert!(logic::open_needs_mode(libc::O_WRONLY | libc::O_CREAT));
        assert!(logic::open_needs_mode(libc::O_RDWR | libc::O_TMPFILE));
    }

    #[test]
    fn log_line_formatting_sanitizes_newlines() {
        let mut pbuf = [0_u8; 64];
        let plen = logic::format_proc_line(&mut pbuf, 1234, b"/usr/bin/a\nb\rc");
        assert_eq!(&pbuf[..plen], b"P 1234 /usr/bin/a?b?c\n");
        let mut obuf = [0_u8; 32];
        let olen = logic::format_open_line(&mut obuf, 1234, 987);
        assert_eq!(&obuf[..olen], b"O 1234 987\n");
    }
}
