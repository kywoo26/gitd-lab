//! Exercise gitc's normal fallback policy against a same-logon pipe server.

#![cfg(windows)]
#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "test failures panic with context"
)]

use std::fs;
use std::io::BufReader;
use std::path::Path;
use std::process::{Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use gitd_proto::{frame, request};
use interprocess::os::windows::named_pipe::{PipeListenerOptions, pipe_mode};
use testkit::{Fixture, Repo, assert_git_eq};

const ARGS: &[&str] = &["rev-parse", "HEAD"];
const PARTIAL: &[u8] = b"partial\n";

fn git_starts(trace: &Path) -> usize {
    fs::read_to_string(trace)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| event["event"] == "start")
        .count()
}

fn lost_response(repo: &Repo, trace: &Path, name: &str, send_stdout: bool) -> Output {
    let endpoint = format!(r"\\.\pipe\gitc-eof-{}-{name}", std::process::id());
    let listener = PipeListenerOptions::new()
        .path(Path::new(&endpoint))
        .create_duplex::<pipe_mode::Bytes>()
        .unwrap();

    let mut child = repo
        .command(env!("CARGO_BIN_EXE_gitc"))
        .args(ARGS)
        .env("GITD_SOCKET", &endpoint)
        .env_remove("GITD_DISABLE")
        .env_remove("GITC_FORCE_DAEMON")
        .env_remove("GITC_PROBE_ROUTE")
        .env("GITD_IDLE_MS", "1000")
        .env("GIT_TRACE2_EVENT", trace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let (done, served) = mpsc::channel();
    thread::spawn(move || {
        let mut pipe = listener.accept().unwrap();
        drop(listener);
        // A valid request proves gitc passed the server identity check.
        let request = request::read(&mut BufReader::new(&pipe))
            .unwrap()
            .unwrap()
            .unwrap();
        if send_stdout {
            frame::write_data(&mut pipe, frame::Stream::Stdout, PARTIAL).unwrap();
            // Disconnect would discard unread bytes on Windows.
            pipe.flush().unwrap();
        }
        drop(pipe);
        done.send(request).unwrap();
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("{name}: gitc stalled while exchanging the response");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let request = served
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|error| panic!("{name}: no complete request: {error}; {output:?}"));
    assert_eq!(request.argv, ARGS, "{name}");
    assert_eq!(
        fs::canonicalize(&request.cwd).unwrap(),
        fs::canonicalize(repo.path()).unwrap(),
        "{name}"
    );
    output
}

#[test]
fn falls_back_only_before_delivering_output() {
    // With no HEAD commit, Git produces both stdout and stderr and exits 128.
    let repo = Repo::new(Fixture::Unborn).unwrap();
    let trace = repo.path().join("git-trace.jsonl");
    let direct = repo
        .command("git")
        .args(ARGS)
        .env("GIT_TRACE2_EVENT", &trace)
        .output()
        .unwrap();
    assert_eq!(direct.status.code(), Some(128), "{direct:?}");
    assert!(!direct.stdout.is_empty() && !direct.stderr.is_empty());
    assert_eq!(git_starts(&trace), 1, "direct Git control");

    for (name, send_stdout, starts) in [("empty", false, 1), ("partial", true, 0)] {
        fs::write(&trace, "").unwrap();
        let actual = lost_response(&repo, &trace, name, send_stdout);
        if send_stdout {
            assert_eq!(actual.status.code(), Some(255), "{actual:?}");
            assert_eq!(actual.stdout, PARTIAL);
            assert_eq!(
                actual.stderr,
                b"gitc: the daemon closed the connection before the response was complete\n"
            );
        } else {
            assert_git_eq("gitc", name, ARGS, &direct, &actual);
        }
        assert_eq!(git_starts(&trace), starts, "{name}: local Git starts");
    }
}
