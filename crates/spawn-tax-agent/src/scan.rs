use std::fs::{self, File};
use std::hint::black_box;
use std::io;
use std::os::unix::fs::{FileExt as _, MetadataExt as _};
use std::path::Path;
use std::time::Instant;

use rustix::{
    fs::{Mode, OFlags},
    time::{ClockId, clock_gettime},
};
use sha2::{Digest as _, Sha256};
use spawn_tax_wire::{Identity, Status};

use crate::cache::identity;
use crate::profile::Profile;

const CHUNK: usize = 64 * 1024;

pub(crate) struct Cpu {
    sample_ns: u128,
}

impl Cpu {
    const SAMPLE_ROUNDS: u64 = 1_000_000;

    pub(crate) fn calibrate() -> Self {
        let start = thread_cpu_ns();
        mix(Self::SAMPLE_ROUNDS);
        Self {
            sample_ns: thread_cpu_ns().saturating_sub(start).max(1),
        }
    }

    pub(crate) fn burn(&self, us: u64) {
        if us != 0 {
            let rounds = u128::from(us) * 1_000 * u128::from(Self::SAMPLE_ROUNDS);
            mix(u64::try_from(rounds.div_ceil(self.sample_ns)).unwrap_or(u64::MAX));
        }
    }
}

fn thread_cpu_ns() -> u128 {
    let now = clock_gettime(ClockId::ThreadCPUTime);
    u128::try_from(i128::from(now.tv_sec) * 1_000_000_000 + i128::from(now.tv_nsec)).unwrap_or(0)
}

fn mix(rounds: u64) {
    let mut state = black_box(0x9e37_79b9_7f4a_7c15_u64);
    for _ in 0..rounds {
        state ^= state >> 27;
        state = state.wrapping_mul(0x94d0_49bb_1331_11eb);
    }
    black_box(state);
}

// Decimal MB/s makes bytes / MB/s equal the target time in microseconds.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the profile rate is fractional and a rounded, saturating CPU budget is sufficient"
)]
fn target_us(bytes: u64, mbps: f64) -> u64 {
    if mbps == 0.0 {
        0
    } else {
        (bytes as f64 / mbps).ceil() as u64
    }
}

pub(crate) fn scan(
    path: &Path,
    id: Identity,
    profile: &Profile,
    cpu: &Cpu,
    bytes: &mut u64,
) -> Status {
    match read_and_hash(path, id, profile, cpu, bytes) {
        Ok(true) => Status::Ok,
        Ok(false) => Status::Mismatch,
        Err(_) => Status::Error,
    }
}

fn read_and_hash(
    path: &Path,
    id: Identity,
    profile: &Profile,
    cpu: &Cpu,
    bytes: &mut u64,
) -> io::Result<bool> {
    // If the pathname races with a FIFO replacement, opening must not block a worker.
    let file = File::from(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let before = file.metadata()?;
    if !before.is_file() || identity(&before) != id {
        return Ok(false);
    }
    if profile.scan_mbps == 0.0 || id.size == 0 {
        return Ok(true);
    }
    let limit = if profile.scan_max_bytes == 0 {
        id.size
    } else {
        id.size.min(profile.scan_max_bytes)
    };
    let mut buf = vec![0; CHUNK];
    let mut hash = Sha256::new();
    let start = Instant::now();
    while *bytes < limit {
        let count = usize::try_from(limit - *bytes).unwrap_or(CHUNK).min(CHUNK);
        match file.read_at(&mut buf[..count], *bytes) {
            Ok(0) => return Ok(false),
            Ok(n) => {
                hash.update(&buf[..n]);
                *bytes += u64::try_from(n).map_err(io::Error::other)?;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    black_box(hash.finalize());
    let elapsed = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
    if identity(&file.metadata()?) != id {
        return Ok(false);
    }
    cpu.burn(target_us(*bytes, profile.scan_mbps).saturating_sub(elapsed));
    Ok(true)
}

fn protected(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

pub(crate) fn trusted(path: &Path) -> bool {
    let protected_path = |path: &Path| {
        path.ancestors()
            .all(|part| fs::metadata(part).is_ok_and(|meta| protected(meta.uid(), meta.mode())))
    };
    path.is_absolute()
        && protected_path(path)
        && fs::canonicalize(path).is_ok_and(|real| protected_path(&real))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_rate_and_rounding() {
        assert_eq!(target_us(1_048_576, 50.0), 20_972);
        assert_eq!(target_us(15, 0.5), 30);
        assert_eq!(target_us(100, 0.0), 0);
        assert_eq!(target_us(0, 10.0), 0);
    }

    #[test]
    fn calibrated_burn_consumes_thread_cpu() {
        let cpu = Cpu::calibrate();
        let start = thread_cpu_ns();
        cpu.burn(30_000);
        assert!(thread_cpu_ns() - start >= 10_000_000);
    }

    #[test]
    fn trust_requires_root_ownership_and_no_group_or_other_write() {
        assert!(protected(0, 0o755));
        assert!(!protected(1, 0o755));
        assert!(!protected(0, 0o775));
        assert!(!protected(0, 0o757));
        assert!(!trusted(Path::new("relative")));
        assert!(!trusted(Path::new("/proc/self/fd/4251654")));
    }
}
