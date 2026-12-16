//! Integration tests for `gitd --stdio` helper mode.

#![expect(
    clippy::disallowed_methods,
    reason = "Integration tests launch gitd and git for comparison"
)]
#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use gitd_proto::client::{self, Outcome};
use gitd_proto::frame::{Frame, Route, Stream, read_frame};
use gitd_proto::request::Request;
use gitd_proto::socket::{self, Conn};

fn socket_in(dir: &Path, test: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\gitd-{}-{test}", std::process::id()))
    } else {
        dir.join("gitd.sock")
    }
}

fn connect(socket: &Path) -> Conn {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match socket::connect(socket) {
            Ok(conn) => return conn,
            Err(error) => assert!(Instant::now() < deadline, "no daemon: {error}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn request_obj(cwd: &Path, argv: &[&str]) -> Request {
    Request {
        cwd: cwd.to_str().unwrap().to_owned(),
        argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
        env: None,
    }
}

fn request_line(cwd: &Path, argv: &[&str]) -> Vec<u8> {
    request_obj(cwd, argv).to_line().into_bytes()
}

fn wait_exit(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "gitd process did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn collect_exit(reader: &mut impl BufRead) -> (Vec<u8>, Vec<u8>, i32, Route) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    loop {
        match read_frame(reader).unwrap() {
            Frame::Data(Stream::Stdout, bytes) => out.extend_from_slice(&bytes),
            Frame::Data(Stream::Stderr, bytes) => err.extend_from_slice(&bytes),
            Frame::Exit { code, route } => return (out, err, code, route),
            other @ (Frame::Fallback | Frame::Error { .. }) => {
                assert_eq!(
                    other,
                    Frame::Exit {
                        code: 0,
                        route: Route::Git
                    }
                );
            }
        }
    }
}

struct Daemon {
    child: Child,
    socket: PathBuf,
}

impl Daemon {
    fn start(dir: &Path, test: &str, idle_ms: &str) -> Self {
        let socket = socket_in(dir, test);
        let child = Command::new(env!("CARGO_BIN_EXE_gitd"))
            .env("GITD_RUN_GIT", "1")
            .env("GITD_SOCKET", &socket)
            .env("GITD_IDLE_MS", idle_ms)
            .spawn()
            .unwrap();
        Self { child, socket }
    }

    fn connect(&self) -> Conn {
        connect(&self.socket)
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
    stderr: Option<ChildStderr>,
}

impl Helper {
    fn spawn(envs: &[(&str, &Path)]) -> Self {
        // Runs git for what it does not answer in-process, so that these
        // tests can drive the transport with any git output.
        let mut command = Command::new(env!("CARGO_BIN_EXE_gitd"));
        command
            .env("GITD_RUN_GIT", "1")
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in envs {
            command.env(key, value);
        }
        let mut child = command.spawn().unwrap();
        let stdin = Some(child.stdin.take().unwrap());
        let stdout = Some(BufReader::new(child.stdout.take().unwrap()));
        let stderr = Some(child.stderr.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
            stderr,
        }
    }

    fn write_all(&mut self, bytes: &[u8]) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    fn finish(mut self) -> (ExitStatus, Vec<u8>, String) {
        drop(self.stdin.take());
        let mut rest_stdout = Vec::new();
        if let Some(mut stdout) = self.stdout.take() {
            stdout.read_to_end(&mut rest_stdout).unwrap();
        }
        let status = wait_exit(&mut self.child);
        let mut stderr = String::new();
        if let Some(mut err) = self.stderr.take() {
            err.read_to_string(&mut stderr).unwrap();
        }
        (status, rest_stdout, stderr)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn matches_socket_responses_across_multiple_requests() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(dir.path(), "stdio-cmp", "5000");
    let mut helper = Helper::spawn(&[]);

    let version = Command::new("git")
        .arg("--version")
        .output()
        .unwrap()
        .stdout;
    let version = String::from_utf8(version).unwrap();
    let expected_wire = format!(
        "{{\"stream\":\"stdout\",\"len\":{}}}\n{version}{{\"exit\":0,\"route\":\"git\"}}\n",
        version.len()
    );
    helper.write_all(&request_line(dir.path(), &["--version"]));
    let mut wire = vec![0; expected_wire.len()];
    helper
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut wire)
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&wire), expected_wire);

    let conn = daemon.connect();
    let mut sock_reader = BufReader::new(&conn);
    for argv in [
        &["--version"][..],
        &["rev-parse", "--verify", "nope"][..],
        &["--version"][..],
    ] {
        let req = request_obj(dir.path(), argv);
        let (mut sock_out, mut sock_err) = (Vec::new(), Vec::new());
        let sock_outcome = client::exchange(
            &mut &conn,
            &mut sock_reader,
            &req,
            &mut sock_out,
            &mut sock_err,
        )
        .unwrap();

        let (mut stdio_out, mut stdio_err) = (Vec::new(), Vec::new());
        let stdio_outcome = client::exchange(
            helper.stdin.as_mut().unwrap(),
            helper.stdout.as_mut().unwrap(),
            &req,
            &mut stdio_out,
            &mut stdio_err,
        )
        .unwrap();

        assert_eq!(stdio_outcome, sock_outcome, "outcome differed for {argv:?}");
        assert!(matches!(stdio_outcome, Outcome::Exit { .. }));
        assert_eq!(stdio_out, sock_out, "stdout differed for {argv:?}");
        assert_eq!(stdio_err, sock_err, "stderr differed for {argv:?}");
    }

    let (status, rest_stdout, stderr) = helper.finish();
    assert_eq!(rest_stdout, b"");
    assert!(status.success());
    assert_eq!(stderr, "");
}

#[test]
fn child_git_does_not_inherit_helper_stdin_or_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let mut helper = Helper::spawn(&[]);

    // Send both requests back-to-back while stdin remains open. If child git
    // inherited stdin, `hash-object --stdin` would block or consume request 2.
    let mut both = request_line(dir.path(), &["hash-object", "--stdin"]);
    both.extend_from_slice(&request_line(
        dir.path(),
        &[
            "-c",
            "test.fake={\"exit\":99,\"route\":\"git\"}",
            "config",
            "--get",
            "test.fake",
        ],
    ));
    helper.write_all(&both);

    let reader = helper.stdout.as_mut().unwrap();
    let (out1, err1, code1, route1) = collect_exit(reader);
    assert_eq!(out1, b"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391\n");
    assert_eq!(err1, b"");
    assert_eq!((code1, route1), (0, Route::Git));

    let (out2, err2, code2, route2) = collect_exit(reader);
    assert_eq!(out2, b"{\"exit\":99,\"route\":\"git\"}\n");
    assert_eq!(err2, b"");
    assert_eq!((code2, route2), (0, Route::Git));

    let (status, rest_stdout, stderr) = helper.finish();
    assert_eq!(rest_stdout, b"");
    assert!(status.success());
    assert_eq!(stderr, "");
}

#[test]
fn stdin_eof_finishes_in_flight_request_and_exits_cleanly() {
    // Immediate EOF with zero requests.
    let helper = Helper::spawn(&[]);
    let (status, stdout, stderr) = helper.finish();
    assert!(status.success());
    assert_eq!(stdout, b"");
    assert_eq!(stderr, "");

    // EOF while a request is in flight: response must finish before exiting.
    let dir = tempfile::tempdir().unwrap();
    let mut helper = Helper::spawn(&[]);
    helper.write_all(&request_line(
        dir.path(),
        &["-c", "alias.nap=!sleep 1; echo up", "nap"],
    ));
    drop(helper.stdin.take());

    let reader = helper.stdout.as_mut().unwrap();
    assert_eq!(
        read_frame(reader).unwrap(),
        Frame::Data(Stream::Stdout, b"up\n".to_vec())
    );
    assert_eq!(
        read_frame(reader).unwrap(),
        Frame::Exit {
            code: 0,
            route: Route::Git,
        }
    );

    let (status, rest_stdout, stderr) = helper.finish();
    assert_eq!(rest_stdout, b"");
    assert!(status.success());
    assert_eq!(stderr, "");
}

#[test]
fn stdin_eof_mid_request_does_not_run_command() {
    let dir = tempfile::tempdir().unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(init.status.success(), "{init:?}");
    let marker = dir.path().join("marker");
    let mut line = request_line(dir.path(), &["-c", "alias.mark=!echo ran >marker", "mark"]);

    line.pop();
    let mut helper = Helper::spawn(&[]);
    helper.write_all(&line);
    let (status, stdout, stderr) = helper.finish();
    assert!(!marker.exists());
    assert_eq!(stdout, b"");
    assert!(!status.success());
    assert_ne!(stderr, "");

    line.push(b'\n');
    let mut helper = Helper::spawn(&[]);
    helper.write_all(&line);
    let (status, stdout, stderr) = helper.finish();
    assert!(marker.exists());
    assert_eq!(stdout, b"{\"exit\":0,\"route\":\"git\"}\n");
    assert!(status.success());
    assert_eq!(stderr, "");
}

#[test]
fn error_frames_and_invalid_arguments_keep_diagnostics_off_stdout() {
    let cases: [(&[u8], &str); 2] = [
        (
            b"{\"v\":1,\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
            "unsupported-version",
        ),
        (b"not json\n", "bad-request"),
    ];
    for (request, code) in cases {
        let mut helper = Helper::spawn(&[]);
        helper.write_all(request);
        // Helper must end on its own after the error frame while stdin stays open.
        let mut stdout = Vec::new();
        helper
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut stdout)
            .unwrap();
        let (status, _, stderr) = helper.finish();
        assert!(status.success());
        assert_eq!(stderr, "");
        let response = String::from_utf8(stdout).unwrap();
        let start = format!("{{\"error\":\"{code}\",\"message\":\"");
        assert!(response.starts_with(&start), "{response}");
        assert_eq!(response.matches('\n').count(), 1, "{response}");
    }

    let bogus = Command::new(env!("CARGO_BIN_EXE_gitd"))
        .arg("--bogus")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!bogus.status.success());
    assert_eq!(bogus.stdout, b"");
    assert_ne!(bogus.stderr, b"");
}

#[test]
fn ignores_idle_timer_and_socket_env() {
    let dir = tempfile::tempdir().unwrap();
    let unused_socket = dir.path().join("unused.sock");
    std::fs::write(&unused_socket, "keep me").unwrap();

    let mut helper = Helper::spawn(&[
        ("GITD_IDLE_MS", Path::new("50")),
        ("GITD_SOCKET", &unused_socket),
    ]);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        helper.child.try_wait().unwrap().is_none(),
        "stdio helper must not exit on idle timer"
    );

    helper.write_all(&request_line(dir.path(), &["--version"]));
    let (out, err, code, route) = collect_exit(helper.stdout.as_mut().unwrap());
    assert_ne!(out, b"");
    assert_eq!(err, b"");
    assert_eq!((code, route), (0, Route::Git));

    let (status, rest_stdout, stderr) = helper.finish();
    assert_eq!(rest_stdout, b"");
    assert!(status.success());
    assert_eq!(stderr, "");
    assert_eq!(std::fs::read(&unused_socket).unwrap(), b"keep me");
}
