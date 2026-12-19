//! The lifetime and diagnostics of the daemon started by the test harness.

mod common;

use common::{Exchange, Expect, Harness};
use gitd_proto::request::Request;
use testkit::Fixture;

const HEAD: &[&str] = &["rev-parse", "HEAD"];

fn wait_for_idle(h: &mut Harness) -> std::io::Result<()> {
    use std::time::{Duration, Instant};

    let child = h
        .daemon_child()
        .ok_or_else(|| std::io::Error::other("the harness did not start gitd"))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait()? {
            assert!(status.success(), "{status}");
            return Ok(());
        }
        assert!(Instant::now() < deadline, "gitd did not exit when idle");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn idle_exit_between_connect_and_request_still_checks_the_route() {
    let mut h = Harness::new(Fixture::Clean);
    h.assert(HEAD, Expect::Native);
    let conn = h.connect();
    wait_for_idle(&mut h).unwrap();
    h.assert_connected(conn, HEAD, Expect::Native, None);
}

#[test]
fn even_a_partial_or_empty_frame_prevents_retry() {
    let request = Request {
        cwd: "/repo".into(),
        argv: HEAD.iter().map(|arg| (*arg).to_owned()).collect(),
        env: None,
    };
    let disconnected =
        |wire: &[u8]| Exchange::send(std::io::sink(), wire, &request).disconnected_before_reply();
    assert!(disconnected(b""));
    for wire in [
        &b"{\"exit\":0"[..],
        b"{\"stream\":\"stdout\",\"len\":3}\nxy",
        b"{\"stream\":\"stdout\",\"len\":0}\n",
        b"{\"stream\":\"stderr\",\"len\":1}\nx",
        b"invalid\n",
    ] {
        assert!(!disconnected(wire), "{wire:?}");
    }
}

#[test]
fn idle_restart_keeps_the_original_environment_and_uses_the_current_directory() {
    let mut h = Harness::new(Fixture::Clean);
    h.env.push(("TZ".into(), "UTC".into()));
    h.cwd = h.repo.path().join("nested");
    std::fs::create_dir(&h.cwd).unwrap();
    h.assert(HEAD, Expect::Native);
    wait_for_idle(&mut h).unwrap();

    // The original directory can disappear. Only the caller changes time zone.
    std::fs::remove_dir(&h.cwd).unwrap();
    h.cwd = h.repo.path().to_owned();
    h.env.push(("TZ".into(), "UTC0".into()));
    h.assert(HEAD, Expect::Fallback);
    h.env.pop();
    h.assert(HEAD, Expect::Native);
}

#[test]
#[should_panic(expected = "gitd exited before the first connection")]
fn reports_a_failed_start() {
    let mut h = Harness::new(Fixture::Clean);
    // Neither an absolute Unix socket path nor a Windows pipe name.
    h.env.push(("GITD_SOCKET".into(), "invalid".into()));
    drop(h.connect());
}

#[test]
#[should_panic(expected = "gitd exited abnormally")]
fn reports_a_crash_between_connections() {
    let mut h = Harness::new(Fixture::Clean);
    drop(h.connect());
    let child = h.daemon_child().unwrap();
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    drop(h.connect());
}

#[test]
#[should_panic(expected = "gitd exited abnormally")]
fn reports_a_crash_after_connect() {
    let mut h = Harness::new(Fixture::Clean);
    let conn = h.connect();
    let child = h.daemon_child().unwrap();
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    h.assert_connected(conn, HEAD, Expect::Native, None);
}
