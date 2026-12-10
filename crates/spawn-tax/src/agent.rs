use core::ffi::c_void;

const _: () = assert!(usize::BITS >= 64);

pub(crate) fn pack_conn(pid: i32, fd: i32) -> *mut c_void {
    let pid_bits = u64::from(pid.cast_unsigned());
    // Shift fd by +1 so fd == 0 never encodes to a null pointer when pid == 0.
    let fd_bits = u64::from(fd.cast_unsigned().wrapping_add(1));
    let packed = (pid_bits << 32) | fd_bits;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "assert!(usize::BITS >= 64) above guarantees packed fits without truncation"
    )]
    core::ptr::without_provenance_mut(packed as usize)
}

pub(crate) fn unpack_conn(ptr: *mut c_void) -> Option<(i32, i32)> {
    if ptr.is_null() {
        return None;
    }
    let packed = packed_pid_fd(ptr);
    let pid = u32::try_from(packed >> 32).unwrap_or(0).cast_signed();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "lower 32 bits intentionally hold packed fd+1"
    )]
    let fd = (packed as u32).wrapping_sub(1).cast_signed();
    (fd >= 0).then_some((pid, fd))
}

fn packed_pid_fd(ptr: *mut c_void) -> u64 {
    ptr.addr() as u64
}

pub(crate) fn build_sockaddr_path(
    raw: &[u8],
    cwd: Option<&[u8]>,
    out: &mut [u8; 108],
) -> Option<usize> {
    if raw.is_empty() {
        return None;
    }
    out.fill(0);
    if raw.starts_with(b"/") {
        if raw.len() >= out.len() {
            return None;
        }
        out.get_mut(..raw.len())?.copy_from_slice(raw);
        return Some(raw.len());
    }
    if let Some(cwd) = cwd {
        let sep = usize::from(!cwd.ends_with(b"/"));
        let total = cwd.len().saturating_add(sep).saturating_add(raw.len());
        if total < out.len() {
            out.get_mut(..cwd.len())?.copy_from_slice(cwd);
            if sep == 1 {
                *out.get_mut(cwd.len())? = b'/';
            }
            out.get_mut((cwd.len() + sep)..total)?.copy_from_slice(raw);
            return Some(total);
        }
    }
    if raw.len() < out.len() {
        out.get_mut(..raw.len())?.copy_from_slice(raw);
        return Some(raw.len());
    }
    None
}

#[cfg(not(test))]
mod imp {
    use core::cell::UnsafeCell;
    use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
    use core::ptr;
    use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use spawn_tax_wire::{
        Body, Identity, MAX_RESPONSE, Request, Response, WriteScan, decode_response, encode_request,
    };

    use super::{build_sockaddr_path, pack_conn, unpack_conn};
    use crate::{config, counts, sys};

    struct AddrCell(UnsafeCell<libc::sockaddr_un>);

    // SAFETY: SOCKET_ADDR is written once in agent::init before SOCKET_ADDR_LEN is published.
    unsafe impl Sync for AddrCell {}

    struct KeyCell(UnsafeCell<libc::pthread_key_t>);

    // SAFETY: pthread keys are created once in agent::init before KEYS_READY is published.
    unsafe impl Sync for KeyCell {}

    static SOCKET_ADDR: AddrCell = AddrCell(UnsafeCell::new(libc::sockaddr_un {
        sun_family: 0,
        sun_path: [0; 108],
    }));
    static SOCKET_ADDR_LEN: AtomicU32 = AtomicU32::new(0);
    static KEYS_READY: AtomicBool = AtomicBool::new(false);
    static GUARD_KEY: KeyCell = KeyCell(UnsafeCell::new(0));
    static CONN_KEY: KeyCell = KeyCell(UnsafeCell::new(0));
    static AGENT_DEAD: AtomicBool = AtomicBool::new(false);
    static NEXT_SEQ: AtomicU32 = AtomicU32::new(0);

    pub(crate) fn is_alive() -> bool {
        !AGENT_DEAD.load(Ordering::Acquire)
    }

    pub(crate) struct HookGuard;

    impl HookGuard {
        pub(crate) fn enter() -> Option<Self> {
            if !KEYS_READY.load(Ordering::Acquire) {
                return None;
            }
            // SAFETY: KEYS_READY guarantees GUARD_KEY was initialized with pthread_key_create.
            let key = unsafe { *GUARD_KEY.0.get() };
            // SAFETY: key is a valid pthread_key_t created before KEYS_READY was set.
            if !unsafe { libc::pthread_getspecific(key) }.is_null() {
                return None;
            }
            // SAFETY: Setting non-null sentinel marks this thread inside a shim hook without allocation.
            if unsafe { libc::pthread_setspecific(key, ptr::without_provenance_mut(1)) } != 0 {
                return None;
            }
            Some(Self)
        }
    }

    impl Drop for HookGuard {
        fn drop(&mut self) {
            // SAFETY: HookGuard::enter succeeded only after KEYS_READY published GUARD_KEY.
            let key = unsafe { *GUARD_KEY.0.get() };
            // SAFETY: Clearing GUARD_KEY back to null releases the reentrancy guard for this thread.
            unsafe { libc::pthread_setspecific(key, ptr::null_mut()) };
        }
    }

    extern "C" fn close_thread_conn(ptr: *mut c_void) {
        let saved_errno = crate::get_errno();
        if let Some((_, fd)) = unpack_conn(ptr) {
            sys::raw_close(fd);
        }
        crate::set_errno(saved_errno);
    }

    pub(crate) fn init(raw_socket_path: &[u8]) {
        // SAFETY: GUARD_KEY is only written during single-threaded init_shim.
        let rc1 = unsafe { libc::pthread_key_create(GUARD_KEY.0.get(), None) };
        // SAFETY: CONN_KEY is only written during single-threaded init_shim.
        let rc2 = unsafe { libc::pthread_key_create(CONN_KEY.0.get(), Some(close_thread_conn)) };
        if rc1 != 0 || rc2 != 0 {
            AGENT_DEAD.store(true, Ordering::Release);
            counts::inc_agent_unavailable();
            return;
        }
        KEYS_READY.store(true, Ordering::Release);

        let mut cwd_buf = [0_u8; 4096];
        let cwd = if raw_socket_path.starts_with(b"/") {
            None
        } else {
            // SAFETY: cwd_buf is writable for 4096 bytes.
            let p = unsafe { libc::getcwd(cwd_buf.as_mut_ptr().cast::<c_char>(), cwd_buf.len()) };
            if p.is_null() {
                None
            } else {
                // SAFETY: getcwd NUL-terminates cwd_buf on success.
                Some(unsafe { CStr::from_ptr(p) }.to_bytes())
            }
        };

        let mut sun_path = [0_u8; 108];
        let Some(path_len) = build_sockaddr_path(raw_socket_path, cwd, &mut sun_path) else {
            AGENT_DEAD.store(true, Ordering::Release);
            counts::inc_agent_unavailable();
            return;
        };

        // SAFETY: SOCKET_ADDR is only written here before SOCKET_ADDR_LEN is published.
        let addr = unsafe { &mut *SOCKET_ADDR.0.get() };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "AF_UNIX always fits in sa_family_t (u16)"
        )]
        {
            addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        }
        for (dst, &src) in addr.sun_path.iter_mut().zip(sun_path.iter()) {
            *dst = src.cast_signed();
        }
        let total_len = u32::try_from(core::mem::offset_of!(libc::sockaddr_un, sun_path))
            .unwrap_or(2)
            .saturating_add(u32::try_from(path_len).unwrap_or(0))
            .saturating_add(1);
        SOCKET_ADDR_LEN.store(total_len, Ordering::Release);
    }

    pub(crate) fn on_app_closing_fd(fd: c_int) {
        if fd < 0 || !KEYS_READY.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: KEYS_READY guarantees CONN_KEY was initialized.
        let key = unsafe { *CONN_KEY.0.get() };
        // SAFETY: key is a valid pthread_key_t.
        let ptr = unsafe { libc::pthread_getspecific(key) };
        if let Some((_, conn_fd)) = unpack_conn(ptr)
            && conn_fd == fd
        {
            // App is closing the agent fd; clear TLS without marking the agent dead.
            // SAFETY: key is a valid pthread_key_t.
            unsafe { libc::pthread_setspecific(key, ptr::null_mut()) };
        }
    }

    pub(crate) fn close_current_thread_conn() {
        if !KEYS_READY.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: KEYS_READY guarantees CONN_KEY was initialized.
        let key = unsafe { *CONN_KEY.0.get() };
        // SAFETY: key is a valid pthread_key_t.
        let ptr = unsafe { libc::pthread_getspecific(key) };
        if let Some((_, fd)) = unpack_conn(ptr) {
            // SAFETY: Clearing CONN_KEY before closing avoids double-close on thread exit.
            unsafe { libc::pthread_setspecific(key, ptr::null_mut()) };
            sys::raw_close(fd);
        }
    }

    fn mark_dead() {
        close_current_thread_conn();
        AGENT_DEAD.store(true, Ordering::Release);
        counts::inc_agent_unavailable();
    }

    fn connect_socket() -> Option<c_int> {
        let addr_len = SOCKET_ADDR_LEN.load(Ordering::Acquire);
        if addr_len == 0 || AGENT_DEAD.load(Ordering::Acquire) {
            return None;
        }
        let fd = sys::raw_socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return None;
        }
        // SOCKET_ADDR_LEN > 0 was published with Release after SOCKET_ADDR initialization.
        let addr_ptr = SOCKET_ADDR.0.get().cast::<libc::sockaddr>();
        let socklen = addr_len as libc::socklen_t;
        loop {
            let rc = sys::raw_connect(fd, addr_ptr, socklen);
            if rc == 0 {
                break;
            }
            if crate::get_errno() != libc::EINTR {
                sys::raw_close(fd);
                return None;
            }
        }
        // Keep the shim's agent socket fd above typical stdio/application low fds.
        let high = match sys::raw_fcntl_dupfd_cloexec(fd, 512) {
            h if h >= 0 => h,
            _ => sys::raw_fcntl_dupfd_cloexec(fd, 128),
        };
        if high >= 0 {
            sys::raw_close(fd);
            return Some(high);
        }
        Some(fd)
    }

    fn get_or_connect() -> Option<c_int> {
        if AGENT_DEAD.load(Ordering::Acquire) {
            counts::inc_agent_unavailable();
            return None;
        }
        if !KEYS_READY.load(Ordering::Acquire) {
            return None;
        }
        let pid = sys::raw_getpid();
        // SAFETY: KEYS_READY guarantees CONN_KEY is valid.
        let key = unsafe { *CONN_KEY.0.get() };
        // SAFETY: key is a valid pthread_key_t.
        let existing = unsafe { libc::pthread_getspecific(key) };
        if let Some((conn_pid, fd)) = unpack_conn(existing) {
            if conn_pid == pid {
                return Some(fd);
            }
            // Forked child inherited parent's thread-local fd; close it and reconnect as child.
            // SAFETY: key is a valid pthread_key_t.
            unsafe { libc::pthread_setspecific(key, ptr::null_mut()) };
            sys::raw_close(fd);
        }
        let Some(fd) = connect_socket() else {
            mark_dead();
            return None;
        };
        // SAFETY: pack_conn encodes non-null (pid, fd) for CONN_KEY cleanup at thread exit.
        if unsafe { libc::pthread_setspecific(key, pack_conn(pid, fd)) } != 0 {
            sys::raw_close(fd);
            mark_dead();
            return None;
        }
        Some(fd)
    }

    fn send_packet(fd: c_int, packet: &[u8]) -> bool {
        loop {
            let sent = sys::raw_sendto(fd, packet, libc::MSG_NOSIGNAL);
            if sent >= 0 {
                return sent.cast_unsigned() == packet.len();
            }
            if crate::get_errno() != libc::EINTR {
                return false;
            }
        }
    }

    fn send_request(body: Body<'_>, buf: &mut [u8]) -> Option<(c_int, u32)> {
        let fd = get_or_connect()?;
        let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let tid = sys::raw_gettid();
        let Ok(len) = encode_request(Request { seq, tid, body }, buf) else {
            return None;
        };
        let packet = buf.get(..len)?;
        if !send_packet(fd, packet) {
            mark_dead();
            return None;
        }
        Some((fd, seq))
    }

    pub(crate) fn exchange(body: Body<'_>, buf: &mut [u8]) -> Option<Response> {
        let (fd, seq) = send_request(body, buf)?;
        let mut resp_buf = [0_u8; MAX_RESPONSE];
        let n = loop {
            let rc = sys::raw_recvfrom(fd, &mut resp_buf, libc::MSG_TRUNC);
            if rc > 0 {
                break rc.cast_unsigned();
            }
            if rc == 0 || crate::get_errno() != libc::EINTR {
                mark_dead();
                return None;
            }
        };
        let Some(resp_slice) = resp_buf.get(..n) else {
            mark_dead();
            return None;
        };
        let Ok(resp) = decode_response(resp_slice) else {
            mark_dead();
            return None;
        };
        if resp.seq != seq {
            mark_dead();
            return None;
        }
        counts::record_response(resp.queue_wait_us, resp.service_us, resp.hit);
        Some(resp)
    }

    pub(crate) fn send_only(body: Body<'_>, buf: &mut [u8]) {
        let _ = send_request(body, buf);
    }

    pub(crate) fn send_proc_start(ppid: c_uint, id: Identity, path: &[u8]) -> Option<Response> {
        let mut buf = [0_u8; 4200];
        exchange(Body::ProcStart { ppid, id, path }, &mut buf)
    }

    pub(crate) fn send_image(id: Identity, path: &[u8]) -> Option<Response> {
        let mut buf = [0_u8; 4200];
        exchange(Body::Image { id, path }, &mut buf)
    }

    pub(crate) fn send_open(fd: c_int, flags: u32, id: Identity) {
        let mut buf = [0_u8; 128];
        let _ = exchange(Body::Open { fd, flags, id }, &mut buf);
    }

    pub(crate) fn send_close_written(fd: c_int, id: Identity) {
        let mut buf = [0_u8; 128];
        let body = Body::CloseWritten { fd, id };
        if config::write_scan() == WriteScan::OnClose {
            let _ = exchange(body, &mut buf);
        } else {
            send_only(body, &mut buf);
        }
    }

    pub(crate) fn send_pipe(path: &[u8]) {
        let mut buf = [0_u8; 192];
        let _ = exchange(Body::Pipe { path }, &mut buf);
    }

    pub(crate) fn send_bye() {
        if !is_alive() {
            return;
        }
        let mut buf = [0_u8; 128];
        send_only(
            Body::Bye {
                counts: counts::bye_counts(),
            },
            &mut buf,
        );
        close_current_thread_conn();
    }
}

#[cfg(not(test))]
pub(crate) use imp::{
    HookGuard, close_current_thread_conn, init, is_alive, on_app_closing_fd, send_bye,
    send_close_written, send_image, send_open, send_pipe, send_proc_start,
};

#[cfg(test)]
mod tests {
    use super::{build_sockaddr_path, pack_conn, unpack_conn};

    #[test]
    fn conn_packing_round_trips_and_avoids_null_for_fd_zero() {
        assert_eq!(unpack_conn(core::ptr::null_mut()), None);
        for (pid, fd) in [(0, 0), (1, 0), (12345, 512), (i32::MAX, 65535)] {
            let p = pack_conn(pid, fd);
            assert!(!p.is_null(), "pid={pid} fd={fd}");
            assert_eq!(unpack_conn(p), Some((pid, fd)));
        }
    }

    #[test]
    fn sockaddr_path_handles_absolute_relative_and_overflow() {
        let mut out = [0_u8; 108];
        assert_eq!(build_sockaddr_path(b"", Some(b"/tmp"), &mut out), None);
        assert_eq!(
            build_sockaddr_path(b"/tmp/a.sock", Some(b"/ignored"), &mut out),
            Some(11)
        );
        assert_eq!(&out[..12], b"/tmp/a.sock\0");

        assert_eq!(
            build_sockaddr_path(b"sub/a.sock", Some(b"/work/dir"), &mut out),
            Some(20)
        );
        assert_eq!(&out[..21], b"/work/dir/sub/a.sock\0");

        let long_cwd = [b'x'; 100];
        assert_eq!(
            build_sockaddr_path(b"a/b.sock", Some(&long_cwd), &mut out),
            Some(8)
        );
        assert_eq!(&out[..9], b"a/b.sock\0");

        let too_long = [b'a'; 108];
        assert_eq!(build_sockaddr_path(&too_long, None, &mut out), None);
    }
}
