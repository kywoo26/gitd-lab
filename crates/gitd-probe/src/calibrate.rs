use std::{
    env,
    fs::File,
    io::{self, BufReader, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use gitd_proto::{client::Outcome, socket};
use serde_json::json;

use crate::{
    ab::executable,
    ab_transport::{self as transport, Reply},
    files, process,
    report::{self, Row},
    timed,
};

pub fn run(
    dir: &Path,
    out: &Path,
    quick: bool,
    daemon: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let scratch = tempfile::tempdir_in(dir.canonicalize()?)?;
    let count = if quick { 6 } else { 11 };
    let mut rows = Vec::new();
    files::measure_open_sizes(scratch.path(), count, &mut rows)?;
    let this = env::current_exe()?;
    for (width, label) in [
        (1, "self x1 wall/child"),
        (4, "self x4 wall/child"),
        (8, "self x8 wall/child"),
    ] {
        let mut samples = Vec::with_capacity(count);
        for _ in 0..count {
            process::batch(&this, width, &mut samples)?;
        }
        for sample in &mut samples {
            *sample /= u128::try_from(width)?;
        }
        rows.push(Row::new(label, samples));
    }
    let daemon = executable("gitd", daemon)?;
    if let Some(exe) = daemon.as_deref() {
        ipc(exe, scratch.path(), count, &mut rows)?;
    }
    scratch.close()?;

    let mut document = report::document(started, None, &rows);
    document["ipc"] = json!(if daemon.is_some() {
        "measured"
    } else {
        "skipped"
    });
    serde_json::to_writer_pretty(File::create_new(out)?, &document)?;
    let mut table = io::stdout().lock();
    report::table(&mut table, &rows)?;
    if daemon.is_none() {
        writeln!(table, "| IPC | — | — | — | — | — | 건너뜀 |")?;
    }
    Ok(())
}

fn ipc(exe: &Path, dir: &Path, count: usize, rows: &mut Vec<Row>) -> io::Result<()> {
    let (_daemon, path) = transport::daemon(exe, dir)?;
    // A valid unsupported request returns one fallback frame without accessing Git.
    let request = transport::request(dir, vec!["--version".into()])
        .ok_or_else(|| io::Error::other("cannot encode IPC request"))?;
    let round_trip = |mut writer: &socket::Conn, reader: &mut BufReader<&socket::Conn>| {
        let mut reply = Reply(None, Vec::new(), Vec::new());
        match transport::exchange(&mut writer, reader, &request, &mut reply)? {
            Outcome::Fallback => Ok(()),
            _ => Err(io::Error::other("unexpected IPC response")),
        }
    };
    let mut connections = Vec::with_capacity(count);
    let mut fresh = Vec::with_capacity(count);
    let mut reused = Vec::with_capacity(count);
    for _ in 0..count {
        drop(timed(&mut connections, || socket::connect_verified(&path))?);
        timed(&mut fresh, || {
            let conn = socket::connect_verified(&path)?;
            round_trip(&conn, &mut BufReader::new(&conn))
        })?;
    }
    let conn = socket::connect_verified(&path)?;
    let mut reader = BufReader::new(&conn);
    for _ in 0..count {
        timed(&mut reused, || round_trip(&conn, &mut reader))?;
    }
    rows.push(Row::new("IPC connect + verify", connections));
    rows.push(Row::new("IPC new verified round trip", fresh));
    rows.push(Row::new("IPC reused round trip", reused));
    Ok(())
}
