//! Run the daemon's in-process path with optional gix worker spans.

use std::fs::File;
use std::io::{self, BufWriter};
use std::process::ExitCode;
use std::sync::Mutex;

use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::util::SubscriberInitExt;

fn main() -> io::Result<ExitCode> {
    let mut args = std::env::args().skip(1);
    let count = args
        .next()
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| io::Error::other("usage: status-profile <count> <git arguments>..."))?;
    let _trace = if let Some(path) = std::env::var_os("GITD_STATUS_TRACE") {
        Some(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
                .with_span_events(FmtSpan::CLOSE)
                .with_writer(Mutex::new(BufWriter::new(File::create(path)?)))
                .finish()
                .set_default(),
        )
    } else {
        None
    };
    let native = gitd::repeat(
        count,
        args.collect(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )?;
    Ok(if native {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
