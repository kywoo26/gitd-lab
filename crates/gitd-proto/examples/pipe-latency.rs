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
    let mut connection = None;
    let mut samples = Vec::new();
    for i in 0..=40 {
        let start = Instant::now();
        let reader = match &mut connection {
            Some(reader) => reader,
            None => connection.insert(BufReader::new(launch::connect_or_start(&path)?)),
        };
        let mut writer = reader.get_ref();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let outcome = client::exchange(&mut writer, reader, &request, &mut stdout, &mut stderr)?;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if stdout != expected.stdout
            || stderr != expected.stderr
            || !matches!(outcome, Outcome::Exit { code, .. } if Some(code) == expected.status.code())
        {
            return Err(io::Error::other(format!("git mismatch: {outcome:?}")));
        }
        if !reuse {
            connection = None;
        }
        if i > 0 {
            samples.push(ms);
        }
    }
    samples.sort_by(f64::total_cmp);
    writeln!(
        io::stdout().lock(),
        "Rust reuse={reuse}: request p50/p95 {:.3}/{:.3} ms",
        samples[20],
        samples[38],
    )
}
