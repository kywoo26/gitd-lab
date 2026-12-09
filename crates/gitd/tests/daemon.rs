//! Talks to a `gitd` process directly, the way a client without `gitc` would.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::io::{BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use gitd::protocol::{Frame, Request, Route, Stream, read_frame};
use gitd::socket::{self, Conn};

fn socket_path(dir: &Path, test: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\gitd-{}-{test}", std::process::id()))
    } else {
        dir.join("gitd.sock")
    }
}

fn start(socket: &Path, idle_ms: &str) -> (Child, Conn) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gitd"));
    command
        .env("GITD_SOCKET", socket)
        .env("GITD_IDLE_MS", idle_ms);
    let child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match socket::connect(socket) {
            Ok(conn) => return (child, conn),
            Err(error) => assert!(Instant::now() < deadline, "no daemon: {error}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn request(dir: &Path, argv: &[&str]) -> Vec<u8> {
    let request = Request {
        cwd: dir.to_str().unwrap().to_owned(),
        argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
    };
    request.to_line().into_bytes()
}

#[test]
fn response_has_the_documented_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut daemon, conn) = start(&socket_path(dir.path(), "wire"), "5000");
    let version = Command::new("git")
        .arg("--version")
        .output()
        .unwrap()
        .stdout;

    (&conn)
        .write_all(&request(dir.path(), &["--version"]))
        .unwrap();
    let mut expected =
        format!("{{\"stream\":\"stdout\",\"len\":{}}}\n", version.len()).into_bytes();
    expected.extend_from_slice(&version);
    expected.extend_from_slice(b"{\"exit\":0,\"route\":\"git\"}\n");
    let mut response = vec![0; expected.len()];
    (&conn).read_exact(&mut response).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&response),
        String::from_utf8_lossy(&expected)
    );

    // The same connection takes a second request. A malformed one is answered
    // with an error and ends the connection.
    (&conn).write_all(b"not json\n").unwrap();
    let mut reader = BufReader::new(&conn);
    let error = read_frame(&mut reader).unwrap();
    let is_error = |bytes: &Vec<u8>| bytes.starts_with(b"gitd: bad request");
    assert!(
        matches!(&error, Frame::Data(Stream::Stderr, bytes) if is_error(bytes)),
        "{error:?}"
    );
    let exit = Frame::Exit {
        code: 255,
        route: Route::Git,
    };
    assert_eq!(read_frame(&mut reader).unwrap(), exit);
    assert!(read_frame(&mut reader).is_err());
    daemon.kill().unwrap();
    daemon.wait().unwrap();
}

#[test]
fn exits_when_idle_but_not_during_a_request() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_path(dir.path(), "idle");
    let (mut daemon, conn) = start(&socket, "300");

    // This request runs for longer than the idle time.
    let nap = request(dir.path(), &["-c", "alias.nap=!sleep 1; echo up", "nap"]);
    (&conn).write_all(&nap).unwrap();
    let mut reader = BufReader::new(&conn);
    let up = Frame::Data(Stream::Stdout, b"up\n".to_vec());
    assert_eq!(read_frame(&mut reader).unwrap(), up);
    let exit = Frame::Exit {
        code: 0,
        route: Route::Git,
    };
    assert_eq!(read_frame(&mut reader).unwrap(), exit);

    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = daemon.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the daemon is still running");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    assert!(cfg!(windows) || !socket.exists(), "socket file left behind");
}
