//! Talks to a `gitd` process directly, the way a client without `gitc` would.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::io::{BufReader, Read as _, Write as _};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use gitd_proto::frame::{Frame, Route, Stream, read_frame};
use gitd_proto::request::Request;
use gitd_proto::socket::{self, Conn};

/// A daemon on a socket of its own, killed when the test ends.
struct Daemon {
    child: Child,
    socket: PathBuf,
    dir: tempfile::TempDir,
}

impl Daemon {
    fn start(test: &str, idle_ms: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = if cfg!(windows) {
            PathBuf::from(format!(r"\\.\pipe\gitd-{}-{test}", std::process::id()))
        } else {
            dir.path().join("gitd.sock")
        };
        let mut command = Command::new(env!("CARGO_BIN_EXE_gitd"));
        command
            .env("GITD_SOCKET", &socket)
            .env("GITD_IDLE_MS", idle_ms);
        let child = command.spawn().unwrap();
        Self { child, socket, dir }
    }

    fn connect(&self) -> Conn {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match socket::connect(&self.socket) {
                Ok(conn) => return conn,
                Err(error) => assert!(Instant::now() < deadline, "no daemon: {error}"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The request line for running git with `argv` in the temp directory.
    fn request(&self, argv: &[&str]) -> Vec<u8> {
        let request = Request {
            cwd: self.dir.path().to_str().unwrap().to_owned(),
            argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
        };
        request.to_line().into_bytes()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Everything the daemon sends until it closes the connection.
fn rest(conn: &Conn) -> String {
    let mut bytes = Vec::new();
    // A closed pipe is an error on Windows and the end of input elsewhere.
    let _ = (&*conn).read_to_end(&mut bytes);
    String::from_utf8(bytes).unwrap()
}

#[test]
fn response_has_the_documented_bytes() {
    let daemon = Daemon::start("wire", "5000");
    let conn = daemon.connect();
    let version = Command::new("git")
        .arg("--version")
        .output()
        .unwrap()
        .stdout;
    let version = String::from_utf8(version).unwrap();
    let expected = format!(
        "{{\"stream\":\"stdout\",\"len\":{}}}\n{version}{{\"exit\":0,\"route\":\"git\"}}\n",
        version.len()
    );

    // One connection carries several requests.
    for _ in 0..2 {
        (&conn).write_all(&daemon.request(&["--version"])).unwrap();
        let mut response = vec![0; expected.len()];
        (&conn).read_exact(&mut response).unwrap();
        assert_eq!(String::from_utf8_lossy(&response), expected);
    }
}

/// A refused request gets one error frame, no output, and the connection ends.
#[test]
fn requests_it_cannot_serve_get_only_an_error_frame() {
    let daemon = Daemon::start("refuse", "5000");
    let cases: [(&[u8], &str); 3] = [
        (
            b"{\"v\":2,\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
            "unsupported-version",
        ),
        (
            b"{\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
            "unsupported-version",
        ),
        (b"not json\n", "bad-request"),
    ];
    for (request, code) in cases {
        let conn = daemon.connect();
        (&conn).write_all(request).unwrap();
        let response = rest(&conn);
        let start = format!("{{\"error\":\"{code}\",\"message\":\"");
        assert!(response.starts_with(&start), "{response}");
        assert_eq!(response.matches('\n').count(), 1, "{response}");
    }
}

#[test]
fn exits_when_idle_but_not_during_a_request() {
    let mut daemon = Daemon::start("idle", "300");
    let conn = daemon.connect();

    // This request runs for longer than the idle time.
    let nap = daemon.request(&["-c", "alias.nap=!sleep 1; echo up", "nap"]);
    (&conn).write_all(&nap).unwrap();
    let mut reader = BufReader::new(&conn);
    let up = Frame::Data(Stream::Stdout, b"up\n".to_vec());
    assert_eq!(read_frame(&mut reader).unwrap(), up);
    let (code, route) = (0, Route::Git);
    assert_eq!(
        read_frame(&mut reader).unwrap(),
        Frame::Exit { code, route }
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = daemon.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the daemon is still running");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    assert!(
        cfg!(windows) || !daemon.socket.exists(),
        "socket file left behind"
    );
}
