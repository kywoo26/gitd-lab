//! Measures sequential requests to a running Windows daemon.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::io::{self, BufReader, Write};
    use std::process::Command;
    use std::time::Instant;

    use gitd_proto::client::{self, Outcome};
    use gitd_proto::request::Request;
    use gitd_proto::{launch, socket};

    let reuse = std::env::args().nth(1).as_deref() == Some("reuse");
    let request = Request {
        cwd: std::env::current_dir()?.display().to_string(),
        argv: vec!["--version".to_owned()],
    };
    let expected = Command::new("git").args(&request.argv).output()?;
    let path = socket::path()?;
    let mut requests = Vec::new();
    let mut closes = Vec::new();
    for connection_index in 0..if reuse { 1 } else { 41 } {
        let conn = launch::connect_or_start(&path)?;
        let mut reader = BufReader::new(&conn);
        for request_index in 0..if reuse { 41 } else { 1 } {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let start = Instant::now();
            let outcome =
                client::exchange(&mut &conn, &mut reader, &request, &mut stdout, &mut stderr)?;
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            if stdout != expected.stdout
                || stderr != expected.stderr
                || !matches!(outcome, Outcome::Exit { code, .. } if Some(code) == expected.status.code())
            {
                return Err(io::Error::other(format!("git mismatch: {outcome:?}")));
            }
            if connection_index + request_index > 0 {
                requests.push(ms);
            }
        }
        let start = Instant::now();
        drop(conn);
        if reuse || connection_index > 0 {
            closes.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let report = |samples: &mut [f64]| {
        samples.sort_by(f64::total_cmp);
        let n = samples.len();
        format!("{:.3}/{:.3}", samples[n / 2], samples[n * 95 / 100])
    };
    writeln!(
        io::stdout().lock(),
        "Rust reuse={reuse}: round trip p50/p95 {} ms, close p50/p95 {} ms",
        report(&mut requests),
        report(&mut closes),
    )
}
