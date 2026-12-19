//! The lifetime and diagnostics of the daemon started by the test harness.

mod common;

use common::{Expect, Harness};
use testkit::Fixture;

const HEAD: &[&str] = &["rev-parse", "HEAD"];

#[test]
fn idle_restart_keeps_the_original_environment_and_uses_the_current_directory() {
    use std::time::{Duration, Instant};

    let mut h = Harness::new(Fixture::Clean);
    h.env.push(("TZ".into(), "UTC".into()));
    h.cwd = h.repo.path().join("nested");
    std::fs::create_dir(&h.cwd).unwrap();
    h.assert(HEAD, Expect::Native);

    let child = h.daemon_child().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            break;
        }
        assert!(Instant::now() < deadline, "gitd did not exit when idle");
        std::thread::sleep(Duration::from_millis(10));
    }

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
