#[cfg(not(test))]
use core::cell::UnsafeCell;
#[cfg(not(test))]
use core::ffi::{CStr, c_char};
#[cfg(not(test))]
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::counts::V2Counts;
#[cfg(not(test))]
use crate::{config, sys};

fn write_bytes(buf: &mut [u8], pos: &mut usize, src: &[u8]) {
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

pub(crate) fn format_proc_line(buf: &mut [u8], pid: u64, exe: &[u8]) -> usize {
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

pub(crate) fn format_count_line(
    buf: &mut [u8],
    pid: u64,
    open_count: u64,
    stat_count: u64,
) -> usize {
    let mut pos = 0;
    write_bytes(buf, &mut pos, b"O ");
    write_u64(buf, &mut pos, pid);
    write_bytes(buf, &mut pos, b" ");
    write_u64(buf, &mut pos, open_count);
    write_bytes(buf, &mut pos, b" ");
    write_u64(buf, &mut pos, stat_count);
    write_bytes(buf, &mut pos, b"\n");
    pos
}

pub(crate) fn format_v2_count_line(buf: &mut [u8], pid: u64, c: V2Counts) -> usize {
    let mut pos = 0;
    write_bytes(buf, &mut pos, b"O ");
    write_u64(buf, &mut pos, pid);
    for val in [
        c.open,
        c.stat,
        c.close,
        c.rename,
        c.pipe,
        c.wait_us,
        c.service_us,
        c.hits,
        c.agent_unavailable,
    ] {
        write_bytes(buf, &mut pos, b" ");
        write_u64(buf, &mut pos, val);
    }
    write_bytes(buf, &mut pos, b"\n");
    pos
}

#[cfg(not(test))]
const PATH_MAX: usize = 4096;

#[cfg(not(test))]
struct PathBufCell(UnsafeCell<[u8; PATH_MAX]>);

#[cfg(not(test))]
// SAFETY: LOG_PATH is written once in init_log_path before LOG_PATH_LEN is published with Release.
unsafe impl Sync for PathBufCell {}

#[cfg(not(test))]
static LOG_PATH_LEN: AtomicUsize = AtomicUsize::new(0);
#[cfg(not(test))]
static LOG_PATH: PathBufCell = PathBufCell(UnsafeCell::new([0; PATH_MAX]));

#[cfg(not(test))]
pub(crate) fn has_log() -> bool {
    LOG_PATH_LEN.load(Ordering::Acquire) > 0
}

#[cfg(not(test))]
pub(crate) fn init_log_path() -> bool {
    let Some(raw) = config::getenv_bytes(c"SPAWN_TAX_LOG").filter(|b| !b.is_empty()) else {
        return false;
    };
    // SAFETY: Only init_log_path writes LOG_PATH once before LOG_PATH_LEN is published.
    let dst = unsafe { &mut *LOG_PATH.0.get() };
    let mut pos = 0;
    if raw.first() != Some(&b'/') {
        let mut cwd = [0_u8; PATH_MAX];
        // SAFETY: cwd is a writable PATH_MAX buffer for getcwd.
        if unsafe { libc::getcwd(cwd.as_mut_ptr().cast::<c_char>(), cwd.len()) }.is_null() {
            return false;
        }
        // SAFETY: getcwd NUL-terminates cwd on success.
        let cwd_bytes = unsafe { CStr::from_ptr(cwd.as_ptr().cast::<c_char>()) }.to_bytes();
        let need_sep = usize::from(!cwd_bytes.ends_with(b"/"));
        if cwd_bytes.len() + need_sep + raw.len() >= dst.len() {
            return false;
        }
        write_bytes(dst, &mut pos, cwd_bytes);
        if need_sep == 1 {
            write_bytes(dst, &mut pos, b"/");
        }
    } else if raw.len() >= dst.len() {
        return false;
    }
    write_bytes(dst, &mut pos, raw);
    if let Some(nul) = dst.get_mut(pos) {
        *nul = 0;
        LOG_PATH_LEN.store(pos, Ordering::Release);
    }
    has_log()
}

#[cfg(not(test))]
fn append_log_line(line: &[u8]) {
    if !has_log() || line.is_empty() {
        return;
    }
    // SAFETY: LOG_PATH_LEN > 0 was published with Release after writing NUL-terminated bytes.
    let path_ptr = unsafe { (*LOG_PATH.0.get()).as_ptr().cast::<c_char>() };
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND | libc::O_CLOEXEC;
    // SAFETY: path_ptr is NUL-terminated and published before LOG_PATH_LEN; raw_openat bypasses hooks.
    let fd = unsafe { sys::raw_openat(libc::AT_FDCWD, path_ptr, flags, 0o666) };
    if fd < 0 {
        return;
    }
    loop {
        let rc = sys::raw_write(fd, line);
        if rc >= 0 || crate::get_errno() != libc::EINTR {
            break;
        }
    }
    sys::raw_close(fd);
}

#[cfg(not(test))]
pub(crate) fn write_proc_line(pid: i32) {
    if !has_log() {
        return;
    }
    let mut exe_buf = [0_u8; PATH_MAX];
    let n = sys::raw_readlinkat(libc::AT_FDCWD, c"/proc/self/exe".as_ptr(), &mut exe_buf);
    let exe = usize::try_from(n)
        .ok()
        .and_then(|l| exe_buf.get(..l))
        .unwrap_or(b"<unknown>");
    let mut line_buf = [0_u8; PATH_MAX + 64];
    let len = format_proc_line(&mut line_buf, u64::from(pid.unsigned_abs()), exe);
    if let Some(line) = line_buf.get(..len) {
        append_log_line(line);
    }
}

#[cfg(not(test))]
pub(crate) fn write_count_line(pid: i32, open_count: u64, stat_count: u64) {
    if !has_log() {
        return;
    }
    let mut line_buf = [0_u8; 96];
    let len = format_count_line(
        &mut line_buf,
        u64::from(pid.unsigned_abs()),
        open_count,
        stat_count,
    );
    if let Some(line) = line_buf.get(..len) {
        append_log_line(line);
    }
}

#[cfg(not(test))]
pub(crate) fn write_v2_count_line(pid: i32, counts: V2Counts) {
    if !has_log() {
        return;
    }
    let mut line_buf = [0_u8; 256];
    let len = format_v2_count_line(&mut line_buf, u64::from(pid.unsigned_abs()), counts);
    if let Some(line) = line_buf.get(..len) {
        append_log_line(line);
    }
}

#[cfg(test)]
mod tests {
    use super::{V2Counts, format_count_line, format_proc_line, format_v2_count_line};

    #[test]
    fn log_line_formatting_sanitizes_newlines() {
        let mut pbuf = [0_u8; 64];
        let plen = format_proc_line(&mut pbuf, 1234, b"/usr/bin/a\nb\rc");
        assert_eq!(&pbuf[..plen], b"P 1234 /usr/bin/a?b?c\n");
        let mut obuf = [0_u8; 48];
        let olen = format_count_line(&mut obuf, 1234, 987, 456);
        assert_eq!(&obuf[..olen], b"O 1234 987 456\n");
        let mut v2buf = [0_u8; 256];
        let v2len = format_v2_count_line(
            &mut v2buf,
            42,
            V2Counts {
                open: 1,
                stat: 2,
                close: 3,
                rename: 4,
                pipe: 5,
                wait_us: 6,
                service_us: 7,
                hits: 8,
                agent_unavailable: 9,
            },
        );
        assert_eq!(&v2buf[..v2len], b"O 42 1 2 3 4 5 6 7 8 9\n");
    }
}
