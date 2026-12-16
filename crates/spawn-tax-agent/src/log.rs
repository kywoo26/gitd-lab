use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufWriter, Write as _};
use std::path::Path;
use std::time::Instant;

use crate::profile::Profile;
use serde::Serialize;
use spawn_tax_wire::{Identity, Response, Status};

#[derive(Default)]
pub(crate) struct Observation {
    pub(crate) path: Option<std::path::PathBuf>,
    pub(crate) id: Option<Identity>,
    pub(crate) bytes_read: u64,
    pub(crate) cache_probe: bool,
    pub(crate) trusted: Option<bool>,
    pub(crate) counts: Option<[u64; 8]>,
}

#[derive(Serialize, Default)]
struct Counts {
    requests: u64,
    hits: u64,
    misses: u64,
}

#[derive(Serialize)]
struct Row<'a> {
    t: u128,
    pid: i32,
    tid: u32,
    kind: &'static str,
    seq: u32,
    path: Option<Cow<'a, str>>,
    id: Option<(u64, u64, u64, i64)>,
    status: u8,
    hit: bool,
    queue_wait_us: u32,
    service_us: u32,
    bytes_read: u64,
    trusted: Option<bool>,
    counts: Option<[u64; 8]>,
}

pub(crate) struct Log {
    output: BufWriter<File>,
    start: Instant,
    kinds: BTreeMap<&'static str, Counts>,
    waits: Vec<u32>,
    service_us: u64,
}

impl Log {
    pub(crate) fn new(path: &Path) -> io::Result<Self> {
        Ok(Self {
            output: BufWriter::new(File::create(path)?),
            start: Instant::now(),
            kinds: BTreeMap::new(),
            waits: Vec::new(),
            service_us: 0,
        })
    }

    pub(crate) fn record(
        &mut self,
        pid: i32,
        tid: u32,
        kind: &'static str,
        response: Response,
        obs: &Observation,
    ) -> io::Result<()> {
        let counts = self.kinds.entry(kind).or_default();
        counts.requests += 1;
        if response.hit {
            counts.hits += 1;
        } else if obs.cache_probe && response.status == Status::Ok {
            counts.misses += 1;
        }
        self.waits.push(response.queue_wait_us);
        self.service_us += u64::from(response.service_us);
        self.write(&Row {
            t: self.start.elapsed().as_micros(),
            pid,
            tid,
            kind,
            seq: response.seq,
            path: obs.path.as_ref().map(|path| path.to_string_lossy()),
            id: obs.id.map(|id| (id.dev, id.ino, id.size, id.mtime_ns)),
            status: response.status.byte(),
            hit: response.hit,
            queue_wait_us: response.queue_wait_us,
            service_us: response.service_us,
            bytes_read: obs.bytes_read,
            trusted: obs.trusted,
            counts: obs.counts,
        })
    }

    pub(crate) fn finish(&mut self, profile: &Profile) -> io::Result<()> {
        self.waits.sort_unstable();
        let percentile = |p: usize| {
            let index = (self.waits.len() * p).div_ceil(100).saturating_sub(1);
            self.waits.get(index).copied().unwrap_or(0)
        };
        let hits: u64 = self.kinds.values().map(|counts| counts.hits).sum();
        let misses: u64 = self.kinds.values().map(|counts| counts.misses).sum();
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "summary rates are approximate"
        )]
        let (hit_rate, utilization) = (
            hits as f64 / (hits + misses).max(1) as f64,
            (self.service_us as f64
                / (self.start.elapsed().as_secs_f64() * 1e6 * profile.workers as f64))
                .min(1.0),
        );
        self.write(&serde_json::json!({
            "kind": "summary", "parameters": profile, "counts_by_kind": self.kinds, "hit_rate": hit_rate,
            "queue_wait_p50_us": percentile(50), "queue_wait_p90_us": percentile(90),
            "queue_wait_max_us": percentile(100), "worker_utilization": utilization, "telemetry_lost": 0,
        }))?;
        self.output.flush()
    }

    fn write(&mut self, value: &impl Serialize) -> io::Result<()> {
        serde_json::to_writer(&mut self.output, value)?;
        writeln!(self.output)
    }
}
