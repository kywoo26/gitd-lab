pub mod ab;
mod ab_repo;
mod ab_report;
mod ab_summary;
mod ab_transport;
pub mod calibrate;
mod exe;
mod files;
mod process;
mod report;

use std::{
    env,
    fs::File,
    io,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub fn run(dir: &Path, out: &Path, quick: bool) -> Result<(), Box<dyn std::error::Error>> {
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let count = if quick { 6 } else { 31 };
    let scratch = tempfile::Builder::new()
        .prefix("gitd-probe-")
        .tempdir_in(dir.canonicalize()?)?;
    let this = env::current_exe()?;
    let mut rows = Vec::new();
    let git_version = process::measure(&this, count, &mut rows)?;
    exe::measure(&this, scratch.path(), count, &mut rows)?;
    files::measure(scratch.path(), quick, &mut rows)?;
    scratch.close()?;

    let report = report::document(started, git_version.as_deref(), &rows);
    serde_json::to_writer_pretty(File::create(out)?, &report)?;
    report::table(&mut io::stdout().lock(), &rows)?;
    Ok(())
}

fn timed<T>(samples: &mut Vec<u128>, operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    let value = operation()?;
    samples.push(start.elapsed().as_nanos());
    Ok(value)
}
