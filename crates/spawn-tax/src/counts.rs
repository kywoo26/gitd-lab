#[derive(Clone, Copy, Default)]
pub(crate) struct V2Counts {
    pub(crate) open: u64,
    pub(crate) stat: u64,
    pub(crate) close: u64,
    pub(crate) rename: u64,
    pub(crate) pipe: u64,
    pub(crate) wait_us: u64,
    pub(crate) service_us: u64,
    pub(crate) hits: u64,
    pub(crate) agent_unavailable: u64,
}

#[cfg(not(test))]
mod imp {
    use core::sync::atomic::{AtomicU64, Ordering};

    use super::V2Counts;

    static OPEN: AtomicU64 = AtomicU64::new(0);
    static CLOSE: AtomicU64 = AtomicU64::new(0);
    static STAT: AtomicU64 = AtomicU64::new(0);
    static RENAME: AtomicU64 = AtomicU64::new(0);
    static PIPE: AtomicU64 = AtomicU64::new(0);
    static WAIT_US: AtomicU64 = AtomicU64::new(0);
    static SERVICE_US: AtomicU64 = AtomicU64::new(0);
    static HITS: AtomicU64 = AtomicU64::new(0);
    static AGENT_UNAVAILABLE: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn inc_open() {
        OPEN.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_close() {
        CLOSE.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_stat() {
        STAT.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_rename() {
        RENAME.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_pipe() {
        PIPE.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_agent_unavailable() {
        AGENT_UNAVAILABLE.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_response(wait_us: u32, service_us: u32, hit: bool) {
        WAIT_US.fetch_add(u64::from(wait_us), Ordering::Relaxed);
        SERVICE_US.fetch_add(u64::from(service_us), Ordering::Relaxed);
        if hit {
            HITS.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn open() -> u64 {
        OPEN.load(Ordering::Relaxed)
    }

    pub(crate) fn stat() -> u64 {
        STAT.load(Ordering::Relaxed)
    }

    pub(crate) fn snapshot() -> V2Counts {
        V2Counts {
            open: OPEN.load(Ordering::Relaxed),
            stat: STAT.load(Ordering::Relaxed),
            close: CLOSE.load(Ordering::Relaxed),
            rename: RENAME.load(Ordering::Relaxed),
            pipe: PIPE.load(Ordering::Relaxed),
            wait_us: WAIT_US.load(Ordering::Relaxed),
            service_us: SERVICE_US.load(Ordering::Relaxed),
            hits: HITS.load(Ordering::Relaxed),
            agent_unavailable: AGENT_UNAVAILABLE.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn bye_counts() -> [u64; 8] {
        let c = snapshot();
        [
            c.open,
            c.close,
            c.stat,
            c.rename,
            c.pipe,
            c.wait_us,
            c.service_us,
            c.agent_unavailable,
        ]
    }
}

#[cfg(not(test))]
pub(crate) use imp::{
    bye_counts, inc_agent_unavailable, inc_close, inc_open, inc_pipe, inc_rename, inc_stat, open,
    record_response, snapshot, stat,
};
