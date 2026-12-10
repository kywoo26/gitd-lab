//! Talks to a `gitd` process directly, the way a client without `gitc` would.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::io::{BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use gitd_proto::frame::{Frame, Route, Stream, read_frame};
use gitd_proto::request::Request;
use gitd_proto::socket::{self, Conn};

/// A fresh socket path in `dir`.
fn socket_in(dir: &Path, test: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\gitd-{}-{test}", std::process::id()))
    } else {
        dir.join("gitd.sock")
    }
}

/// A daemon that runs git for what it does not answer in-process, so that
/// these tests can drive the transport with any git output.
fn gitd(socket: &Path, idle_ms: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gitd"));
    command
        .env("GITD_RUN_GIT", "1")
        .env("GITD_SOCKET", socket)
        .env("GITD_IDLE_MS", idle_ms);
    command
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

/// The request line for running git with `argv` in `cwd`.
fn request(cwd: &Path, argv: &[&str]) -> Vec<u8> {
    let request = Request {
        cwd: cwd.to_str().unwrap().to_owned(),
        argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
        env: None,
    };
    request.to_line().into_bytes()
}

/// A daemon on a socket of its own, killed when the test ends.
struct Daemon {
    child: Child,
    socket: PathBuf,
    dir: tempfile::TempDir,
}

impl Daemon {
    fn start(test: &str, idle_ms: &str) -> Self {
        Self::start_with(test, idle_ms, |_| {})
    }

    fn start_with(test: &str, idle_ms: &str, configure: impl FnOnce(&mut Command)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = socket_in(dir.path(), test);
        let mut command = gitd(&socket, idle_ms);
        configure(&mut command);
        let child = command.spawn().unwrap();
        Self { child, socket, dir }
    }

    fn connect(&self) -> Conn {
        connect(&self.socket)
    }

    fn wait_for_idle(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            assert!(Instant::now() < deadline, "the daemon is still running");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            cfg!(windows) || !self.socket.exists(),
            "socket file left behind"
        );
    }

    fn request(&self, argv: &[&str]) -> Vec<u8> {
        request(self.dir.path(), argv)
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
    assert_version_frames(&Daemon::start("wire", "5000"));
}

#[cfg(windows)]
#[test]
fn a_detached_daemon_relays_git_output_on_fresh_and_reused_pipes() {
    use std::os::windows::process::CommandExt as _;

    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let daemon = Daemon::start_with("detached", "5000", |command| {
        command.creation_flags(DETACHED_PROCESS);
    });
    assert_version_frames(&daemon);
    assert_version_frames(&daemon);
}

fn assert_version_frames(daemon: &Daemon) {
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
            b"{\"v\":1,\"cwd\":\"/\",\"argv\":[\"--version\"]}\n",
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

    daemon.wait_for_idle(Duration::from_secs(10));
}

#[test]
fn a_connection_open_at_idle_exit_has_an_unsent_request() {
    use gitd_proto::client::{Outcome, exchange};

    let mut daemon = Daemon::start("idle-before-write", "800");
    let conn = daemon.connect();
    daemon.wait_for_idle(Duration::from_secs(5));

    let request = Request {
        cwd: daemon.dir.path().to_str().unwrap().to_owned(),
        argv: vec!["--version".to_owned()],
        env: None,
    };
    let outcome = exchange(
        &mut &conn,
        &mut BufReader::new(&conn),
        &request,
        &mut std::io::sink(),
        &mut std::io::sink(),
    );
    assert_eq!(outcome.unwrap(), Outcome::Unsent);
}

#[test]
fn a_stalled_or_disconnected_reader_does_not_keep_the_daemon_alive() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "-q"]);
    std::fs::write(dir.path().join("blob"), vec![b'x'; 8 << 20]).unwrap();
    let oid = git(&["hash-object", "-w", "blob"]);
    let request = request(dir.path(), &["cat-file", "blob", oid.trim()]);

    for (name, disconnect) in [("stalled", false), ("disconnected", true)] {
        let mut daemon = Daemon::start(name, "1000");
        let conn = daemon.connect();
        (&conn).write_all(&request).unwrap();
        let mut reader = BufReader::new(conn);
        assert!(matches!(
            read_frame(&mut reader).unwrap(),
            Frame::Data(Stream::Stdout, _)
        ));
        if disconnect {
            drop(reader);
            daemon.wait_for_idle(Duration::from_secs(4));
        } else {
            daemon.wait_for_idle(Duration::from_secs(7));
            drop(reader);
        }
    }
}

/// Starts eight daemons on one socket at once. Exactly one may stay, and it
/// has to answer.
fn assert_one_daemon_stays(test: &str, prepare: impl FnOnce(&Path)) {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path(), test);
    prepare(&socket);
    let mut daemons: Vec<Child> = Vec::new();
    daemons.resize_with(8, || gitd(&socket, "5000").spawn().unwrap());
    let running = |daemons: &mut Vec<Child>| {
        let exited = daemons
            .iter_mut()
            .filter_map(|daemon| daemon.try_wait().unwrap());
        let exited: Vec<_> = exited.collect();
        assert!(
            exited.iter().all(std::process::ExitStatus::success),
            "{exited:?}"
        );
        daemons.len() - exited.len()
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while running(&mut daemons) > 1 {
        assert!(
            Instant::now() < deadline,
            "several daemons are still running"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let conn = connect(&socket);
    (&conn)
        .write_all(&request(dir.path(), &["--version"]))
        .unwrap();
    let mut reader = BufReader::new(&conn);
    assert!(matches!(
        read_frame(&mut reader).unwrap(),
        Frame::Data(Stream::Stdout, _)
    ));
    let (code, route) = (0, Route::Git);
    assert_eq!(
        read_frame(&mut reader).unwrap(),
        Frame::Exit { code, route }
    );
    assert_eq!(running(&mut daemons), 1, "the daemon that won must stay");
    for daemon in &mut daemons {
        let _ = daemon.kill();
        let _ = daemon.wait();
    }
}

#[test]
fn of_daemons_started_together_one_stays() {
    assert_one_daemon_stays("race", |_| {});
}

/// The socket file of a daemon that was killed is still there. Daemons
/// racing to replace it must not remove each other's new socket.
#[cfg(unix)]
#[test]
fn of_daemons_recovering_a_dead_socket_one_stays() {
    assert_one_daemon_stays("stale", |socket| {
        drop(std::os::unix::net::UnixListener::bind(socket).unwrap());
        assert!(socket.exists());
    });
}

#[cfg(unix)]
#[test]
fn refuses_a_path_that_is_not_its_own() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Stdio;

    let refused = |socket: &Path| {
        let mut daemon = gitd(socket, "5000");
        let status = daemon.stderr(Stdio::null()).status().unwrap();
        assert!(!status.success(), "{}", socket.display());
    };
    // Something that is not a socket stays as it is.
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path(), "file");
    std::fs::write(&socket, "keep me").unwrap();
    refused(&socket);
    assert_eq!(std::fs::read(&socket).unwrap(), b"keep me");

    // In a directory others can write to, the socket could be swapped.
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let socket = socket_in(dir.path(), "shared");
    refused(&socket);
    assert!(!socket.exists());
}

/// A client cut off in the middle of its request line must not have the
/// request run.
#[cfg(unix)]
#[test]
fn a_request_without_its_newline_is_not_run() {
    let daemon = Daemon::start("cut", "5000");
    let marker = daemon.dir.path().join("marker");
    let mut line = daemon.request(&["-c", "alias.mark=!echo ran >marker", "mark"]);
    let send = |line: &[u8]| {
        let conn = daemon.connect();
        (&conn).write_all(line).unwrap();
        conn.shutdown(std::net::Shutdown::Write).unwrap();
        rest(&conn)
    };

    line.pop();
    assert_eq!(send(&line), "");
    assert!(!marker.exists());
    // The same request with its newline does run.
    line.push(b'\n');
    assert_eq!(send(&line), "{\"exit\":0,\"route\":\"git\"}\n");
    assert!(marker.exists());
}

/// Reads back the pipe's access list: one entry for the logon session, one
/// that holds the owner to reading the list, and nothing for anyone else.
#[cfg(windows)]
#[test]
fn the_pipe_admits_the_logon_session_only() {
    // The shell and its first .NET calls can take longer than the pipe
    // connection timeout on a loaded runner. Keep the daemon alive across both.
    let daemon = Daemon::start("acl", "60000");
    drop(daemon.connect());
    let socket = daemon.socket.to_str().unwrap();
    let name = socket.strip_prefix(r"\\.\pipe\").unwrap();
    let script = format!(
        "$pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', '{name}', 'InOut'); \
         $pipe.Connect(10000); \
         $pipe.GetAccessControl().GetSecurityDescriptorSddlForm('Access')"
    );
    // Windows PowerShell cannot load its modules from the module path that
    // a PowerShell 7 parent, such as the CI shell, hands down.
    let shown = Command::new("powershell")
        .env_remove("PSModulePath")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .unwrap();
    let sddl = String::from_utf8_lossy(&shown.stdout);
    let problem = String::from_utf8_lossy(&shown.stderr);
    assert!(shown.status.success() && problem.is_empty(), "{problem}");
    let dacl = sddl.split("D:").nth(1).unwrap_or_default().trim();
    assert!(dacl.starts_with('P'), "{sddl}");
    assert_eq!(dacl.matches('(').count(), 2, "{sddl}");
    assert_eq!(dacl.matches("(A;").count(), 2, "{sddl}");
    assert!(dacl.contains(";;;S-1-5-5-"), "{sddl}");
    let owner = dacl.contains(";;;OW)") || dacl.contains(";;;S-1-3-4)");
    assert!(owner, "{sddl}");
}
