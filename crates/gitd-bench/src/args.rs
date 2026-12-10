use std::{num::NonZeroUsize, path::PathBuf};

use clap::Parser;

#[derive(Parser)]
#[command(about = "Benchmark Git commands using the bench/*.toml files in the current directory.")]
pub struct Args {
    #[arg(long)]
    pub repo: PathBuf,
    #[arg(long)]
    pub out: PathBuf,
    #[arg(long, value_delimiter = ',', default_value = "a0,b")]
    pub variants: Vec<String>,
    #[arg(long, default_value = "31")]
    pub runs: NonZeroUsize,
    /// Read 4688 counts as a JSON object keyed by scenario, then variant.
    #[arg(long)]
    pub proc_counts: Option<PathBuf>,
    #[arg(long, default_value = "bench/scenarios.toml")]
    pub scenarios: PathBuf,
    /// Start a fresh Linux agent per scenario and variant.
    #[arg(long, requires = "preload", conflicts_with_all = ["proc_tax_ms", "open_tax_us", "proc_counts"])]
    pub profile: Option<PathBuf>,
    #[arg(long)]
    pub preload: Option<PathBuf>,
    /// Record the actual gitc route and invocation PID for the experiment matrix.
    #[arg(long)]
    pub route_audit: bool,
    /// Inject the counting shim in the separate process-count pass only.
    #[arg(long)]
    pub count_preload: Option<PathBuf>,
    #[arg(long, requires = "preload")]
    pub proc_tax_ms: Option<u64>,
    #[arg(long, requires = "preload")]
    pub open_tax_us: Option<u64>,
}
