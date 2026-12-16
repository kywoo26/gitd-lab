#[cfg(not(test))]
use core::ffi::CStr;
#[cfg(not(test))]
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};
#[cfg(not(test))]
use spawn_tax_wire::{ProcConfig, WriteScan};

pub(crate) const DEFAULT_JITTER_PCT: u64 = 20;

pub(crate) fn parse_u64(bytes: &[u8], default: u64) -> u64 {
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

#[cfg(not(test))]
static OPEN_DELAY_US: AtomicU64 = AtomicU64::new(0);
#[cfg(not(test))]
static STAT_DELAY_US: AtomicU64 = AtomicU64::new(0);
#[cfg(not(test))]
static JITTER_PCT: AtomicU64 = AtomicU64::new(DEFAULT_JITTER_PCT);
#[cfg(not(test))]
static WRITE_SCAN: AtomicU8 = AtomicU8::new(WriteScan::OnClose.byte());
#[cfg(not(test))]
static STAT_US: AtomicU64 = AtomicU64::new(0);
#[cfg(not(test))]
static RENAME_US: AtomicU64 = AtomicU64::new(0);

#[cfg(not(test))]
pub(crate) fn set_proc_config(cfg: ProcConfig) {
    WRITE_SCAN.store(cfg.write_scan.byte(), Ordering::Release);
    STAT_US.store(cfg.stat_us, Ordering::Release);
    RENAME_US.store(cfg.rename_us, Ordering::Release);
}

#[cfg(not(test))]
pub(crate) fn write_scan() -> WriteScan {
    match WRITE_SCAN.load(Ordering::Acquire) {
        1 => WriteScan::OnNextOpen,
        2 => WriteScan::Off,
        _ => WriteScan::OnClose,
    }
}

#[cfg(not(test))]
pub(crate) fn stat_us() -> u64 {
    STAT_US.load(Ordering::Acquire)
}

#[cfg(not(test))]
pub(crate) fn rename_us() -> u64 {
    RENAME_US.load(Ordering::Acquire)
}

#[cfg(not(test))]
pub(crate) struct StartupConfig {
    pub(crate) proc_ms: u64,
    pub(crate) jitter_pct: u64,
}

#[cfg(not(test))]
pub(crate) fn getenv_bytes(name: &CStr) -> Option<&'static [u8]> {
    // SAFETY: name is a static NUL-terminated string; getenv is read-only under our usage.
    let ptr = unsafe { libc::getenv(name.as_ptr()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: getenv returns a valid NUL-terminated environment string when non-null.
    Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
}

#[cfg(not(test))]
fn getenv_u64(name: &CStr, default: u64) -> u64 {
    getenv_bytes(name).map_or(default, |b| parse_u64(b, default))
}

#[cfg(not(test))]
pub(crate) fn load_from_env() -> StartupConfig {
    let proc_ms = getenv_u64(c"SPAWN_TAX_PROC_MS", 0);
    let jitter_pct = getenv_u64(c"SPAWN_TAX_JITTER_PCT", DEFAULT_JITTER_PCT).min(100);
    JITTER_PCT.store(jitter_pct, Ordering::Relaxed);
    OPEN_DELAY_US.store(getenv_u64(c"SPAWN_TAX_OPEN_US", 0), Ordering::Relaxed);
    STAT_DELAY_US.store(getenv_u64(c"SPAWN_TAX_STAT_US", 0), Ordering::Relaxed);
    StartupConfig {
        proc_ms,
        jitter_pct,
    }
}

#[cfg(not(test))]
pub(crate) fn open_delay_us() -> u64 {
    OPEN_DELAY_US.load(Ordering::Relaxed)
}

#[cfg(not(test))]
pub(crate) fn stat_delay_us() -> u64 {
    STAT_DELAY_US.load(Ordering::Relaxed)
}

#[cfg(not(test))]
pub(crate) fn jitter_pct() -> u64 {
    JITTER_PCT.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::parse_u64;

    #[test]
    fn parse_u64_handles_valid_and_invalid_inputs() {
        assert_eq!(parse_u64(b"0", 7), 0);
        assert_eq!(parse_u64(b"42", 7), 42);
        for bad in [b"".as_slice(), b"-5", b"12ms", b"99999999999999999999999"] {
            assert_eq!(parse_u64(bad, 7), 7);
        }
    }
}
