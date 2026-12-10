#[cfg(not(test))]
use core::ffi::{c_long, c_void};
#[cfg(not(test))]
use core::sync::atomic::{AtomicU64, Ordering};

pub(crate) fn splitmix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

pub(crate) fn apply_jitter(mean_ns: u64, jitter_pct: u64, rand: u64) -> u64 {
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

#[cfg(not(test))]
static RNG_STATE: AtomicU64 = AtomicU64::new(0);

#[cfg(not(test))]
pub(crate) fn init_rng() {
    let mut seed: u64 = 0;
    let buf = (&raw mut seed).cast::<c_void>();
    // SAFETY: seed is an 8-byte stack u64 and GRND_NONBLOCK never blocks during early init.
    let rc = unsafe { libc::getrandom(buf, core::mem::size_of::<u64>(), libc::GRND_NONBLOCK) };
    let seeded = if rc == 8 {
        splitmix64(seed)
    } else {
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
        splitmix64(sec ^ nsec.rotate_left(21) ^ pid.rotate_left(37) ^ addr)
    };
    RNG_STATE.store(seeded, Ordering::Relaxed);
}

#[cfg(not(test))]
pub(crate) fn next_rand() -> u64 {
    splitmix64(RNG_STATE.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed))
}

#[cfg(not(test))]
pub(crate) fn sleep_ns(ns: u64) {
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
            || crate::get_errno() != libc::EINTR
        {
            break;
        }
        req = rem;
    }
}

#[cfg(not(test))]
pub(crate) fn sleep_jittered_us(mean_us: u64, jitter_pct: u64) {
    if mean_us > 0 {
        let nanos = apply_jitter(mean_us.saturating_mul(1_000), jitter_pct, next_rand());
        sleep_ns(nanos);
    }
}

#[cfg(not(test))]
static BURN_SAMPLE_NS: AtomicU64 = AtomicU64::new(0);

#[cfg(not(test))]
const BURN_SAMPLE_ROUNDS: u64 = 1_000_000;

#[cfg(not(test))]
fn thread_cpu_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid stack timespec struct.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut ts) } != 0 {
        return 0;
    }
    let ns = i128::from(ts.tv_sec) * 1_000_000_000 + i128::from(ts.tv_nsec);
    u64::try_from(ns).unwrap_or(0)
}

#[cfg(not(test))]
fn mix_rounds(rounds: u64) {
    let mut state = core::hint::black_box(0x9e37_79b9_7f4a_7c15_u64);
    for _ in 0..rounds {
        state ^= state >> 27;
        state = state.wrapping_mul(0x94d0_49bb_1331_11eb);
    }
    core::hint::black_box(state);
}

#[cfg(not(test))]
pub(crate) fn calibrate_cpu() {
    let start = thread_cpu_ns();
    mix_rounds(BURN_SAMPLE_ROUNDS);
    let elapsed = thread_cpu_ns().saturating_sub(start).max(1);
    BURN_SAMPLE_NS.store(elapsed, Ordering::Release);
}

#[cfg(not(test))]
pub(crate) fn burn_us(us: u64) {
    if us == 0 {
        return;
    }
    let sample_ns = BURN_SAMPLE_NS.load(Ordering::Acquire);
    if sample_ns == 0 {
        return;
    }
    let rounds = u128::from(us) * 1_000 * u128::from(BURN_SAMPLE_ROUNDS);
    mix_rounds(u64::try_from(rounds.div_ceil(u128::from(sample_ns))).unwrap_or(u64::MAX));
}

#[cfg(test)]
mod tests {
    use super::{apply_jitter, splitmix64};
    use crate::config::DEFAULT_JITTER_PCT;

    #[test]
    fn apply_jitter_respects_bounds() {
        assert_eq!(DEFAULT_JITTER_PCT, 20);
        assert_ne!(splitmix64(0), splitmix64(1));
        assert_eq!(apply_jitter(0, 20, 12345), 0);
        assert_eq!(apply_jitter(5_000_000, 0, 12345), 5_000_000);
        for r in [0, 1, 99, 1_000_000, u64::MAX] {
            assert!((8_000..=12_000).contains(&apply_jitter(10_000, 20, r)));
            assert!(apply_jitter(1_000, 500, r) <= 2_000);
        }
    }
}
