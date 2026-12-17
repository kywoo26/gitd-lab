//! `gitc` through the daemon has to be indistinguishable from the real git:
//! same stdout, same stderr, same exit code.
//!
//! Every harness has its own socket, so `gitc` starts a daemon of its own.
//! That daemon is the `gitd` next to `gitc`; `cargo test --workspace` builds
//! both.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gitd_proto::socket;
use testkit::{Fixture, Repo, assert_git_eq};

/// How long the daemons started here linger after their last request.
const IDLE_MS: &str = "5000";

struct Harness {
    name: &'static str,
    repo: Repo,
    socket: PathBuf,
    _socket_dir: tempfile::TempDir,
}

impl Harness {
    /// A clean repository plus a second commit holding a file over 1 MiB.
    fn new(name: &'static str) -> Self {
        let socket_dir = tempfile::tempdir().unwrap();
        let socket = if cfg!(windows) {
            PathBuf::from(format!(r"\\.\pipe\gitc-{}-{name}", std::process::id()))
        } else {
            socket_dir.path().join("gitd.sock")
        };
        let repo = Repo::new(Fixture::Clean).unwrap();
        let mut big = String::new();
        for line in 0..150_000 {
            writeln!(big, "line {line}").unwrap();
        }
        std::fs::write(repo.path().join("big.txt"), big).unwrap();
        for args in [&["add", "big.txt"][..], &["commit", "-qm", "big"]] {
            let done = repo.git(args).unwrap();
            assert!(done.status.success(), "git {args:?}: {done:?}");
        }
        Self {
            name,
            repo,
            socket,
            _socket_dir: socket_dir,
        }
    }

    /// `gitc` with git's test environment, made to use this harness's daemon.
    fn gitc(&self, args: &[&str]) -> Command {
        let gitc = Path::new(env!("CARGO_BIN_EXE_gitc"));
        let daemon = gitc.with_file_name(format!("gitd{}", std::env::consts::EXE_SUFFIX));
        let missing = format!("{} is missing: build the gitd crate", daemon.display());
        assert!(daemon.exists(), "{missing}");
        let mut command = self.repo.command(gitc);
        command.env("GITC_FORCE_DAEMON", "1");
        // The daemon `gitc` starts inherits this: it runs git for what it
        // does not answer in-process, so the transport sees large output.
        command.env("GITD_RUN_GIT", "1");
        command.env("GITD_SOCKET", &self.socket);
        command.env("GITD_IDLE_MS", IDLE_MS);
        // `Repo::git` passes this too.
        command.arg("--no-pager").args(args);
        command
    }

    /// Runs `args` with git and with `gitc`, checks that the results are the
    /// same, and returns git's.
    fn assert_same(&self, args: &[&str]) -> Output {
        let git = self.repo.git(args).unwrap();
        let gitc = self.gitc(args).output().unwrap();
        assert_git_eq("gitc", self.name, args, &git, &gitc);
        git
    }
}

/// Fills stderr before it writes to stdout. A daemon that drained one pipe
/// after the other would never get past this.
const NOISY: &str = "alias.noisy=!cat big.txt >&2; cat big.txt";
const MEBIBYTE: usize = 1 << 20;

/// Arguments, the exit code git must give, and the least stdout and stderr
/// git must produce. To cover another command, add a line.
const CASES: &[(&[&str], i32, usize, usize)] = &[
    (&["log", "--format=%H %s"], 0, 45, 0),
    (&["rev-parse", "--verify", "no-such-ref"], 128, 0, 10),
    (&["show", "HEAD:big.txt"], 0, MEBIBYTE, 0),
    (&["-c", NOISY, "noisy"], 0, MEBIBYTE, MEBIBYTE),
];

#[test]
fn commands_match_git() {
    let harness = Harness::new("cases");
    for &(args, code, stdout, stderr) in CASES {
        let git = harness.assert_same(args);
        assert_eq!(git.status.code(), Some(code), "{args:?}");
        assert!(git.stdout.len() >= stdout, "{args:?}: stdout is too short");
        assert!(git.stderr.len() >= stderr, "{args:?}: stderr is too short");
    }
}

#[cfg(unix)]
#[test]
fn gitc_receives_the_signal_exit_code_of_daemon_git() {
    use std::io::BufReader;
    use std::os::unix::process::ExitStatusExt as _;

    use gitd_proto::client::{Outcome, exchange};
    use gitd_proto::frame::Route;
    use gitd_proto::request::Request;

    const SIGKILL: i32 = 9;
    const EXIT_CODE: i32 = 128 + SIGKILL;

    let harness = Harness::new("signalled");
    // SIGKILL makes the exit independent of Git's shell-alias cleanup handler.
    let args = [
        "-c",
        "alias.terminate=!printf stdout; printf stderr >&2; kill -KILL \"$PPID\"",
        "terminate",
    ];
    let git = harness.repo.git(&args).unwrap();
    assert_eq!(git.status.signal(), Some(SIGKILL), "{git:?}");
    assert_eq!(git.status.code(), None, "{git:?}");
    assert_eq!(git.stdout, b"stdout");
    assert_eq!(git.stderr, b"stderr");

    let local = harness
        .gitc(&args)
        .env("GITD_DISABLE", "1")
        .output()
        .unwrap();
    assert_eq!(local.status, git.status, "{local:?}");
    testkit::record_comparison("gitc disabled", harness.name, &args);
    assert_eq!(local.stdout, git.stdout);
    assert_eq!(local.stderr, git.stderr);

    let gitc = harness.gitc(&args).output().unwrap();
    assert_eq!(gitc.status.code(), Some(EXIT_CODE), "{gitc:?}");
    assert_eq!(gitc.status.signal(), None, "{gitc:?}");
    testkit::record_comparison("gitc", harness.name, &args);
    assert_eq!(gitc.stdout, git.stdout);
    assert_eq!(gitc.stderr, git.stderr);

    let conn = socket::connect(&harness.socket).unwrap();
    let request = Request {
        cwd: harness.repo.path().to_str().unwrap().to_owned(),
        argv: std::iter::once("--no-pager")
            .chain(args)
            .map(str::to_owned)
            .collect(),
        env: None,
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let outcome = exchange(
        &mut &conn,
        &mut BufReader::new(&conn),
        &request,
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    assert_eq!(
        outcome,
        Outcome::Exit {
            code: EXIT_CODE,
            route: Route::Git
        }
    );
    testkit::record_comparison("socket", harness.name, &args);
    assert_eq!(stdout, git.stdout);
    assert_eq!(stderr, git.stderr);
}

#[test]
fn starts_the_daemon_when_none_is_running() {
    let harness = Harness::new("start");
    assert!(socket::connect(&harness.socket).is_err());
    // `output()` reads until every holder of the pipes has closed them, so it
    // returns while the daemon is up only if the daemon did not inherit them.
    harness.assert_same(&["status", "--porcelain=v2", "--branch"]);
    assert!(socket::connect(&harness.socket).is_ok());
}

/// With the off switch nothing may touch the daemon, forced or not.
#[test]
fn disabled_means_real_git_and_no_daemon() {
    let harness = Harness::new("off");
    let args = ["log", "--format=%s"];
    let git = harness.repo.git(&args).unwrap();
    let gitc = harness
        .gitc(&args)
        .env("GITD_DISABLE", "1")
        .output()
        .unwrap();
    assert_git_eq("gitc", harness.name, &args, &git, &gitc);
    assert!(socket::connect(&harness.socket).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn access_denied_does_not_attempt_daemon_startup() {
    use std::io::ErrorKind::PermissionDenied;
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("gitd.sock");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
    let denied = socket::connect(&socket).unwrap_err().kind() == PermissionDenied;
    let result = denied.then(|| gitd_proto::launch::connect_or_start(&socket));
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    if let Some(result) = result {
        // This test executable has no sibling gitd. Attempting a spawn
        // would replace the connection error with a missing binary error.
        assert_eq!(result.unwrap_err().kind(), PermissionDenied);
    } else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must enforce directory permissions"
        );
    }
}

/// Ubuntu CI can start a listener as a separate Unix account.
#[cfg(target_os = "linux")]
#[test]
fn a_socket_of_another_uid_receives_no_request() {
    use std::io::{BufRead as _, BufReader};
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Stdio;

    let sudo = |command: &str| {
        let mut sudo = Command::new("sudo");
        sudo.args(["-n", "-u", "nobody", command]);
        sudo
    };
    if !sudo("true").output().is_ok_and(|out| out.status.success()) {
        assert!(std::env::var_os("CI").is_none(), "CI needs a second UID");
        return;
    }

    let harness = Harness::new("peer-uid");
    std::fs::set_permissions(
        harness.socket.parent().unwrap(),
        std::fs::Permissions::from_mode(0o777),
    )
    .unwrap();
    let script = r#"
import os, selectors, socket, sys
with socket.socket(socket.AF_UNIX) as server:
    server.bind(sys.argv[1])
    os.chmod(sys.argv[1], 0o777)
    server.listen()
    print("ready", flush=True)
    with selectors.DefaultSelector() as wait:
        wait.register(server, selectors.EVENT_READ)
        wait.register(sys.stdin, selectors.EVENT_READ)
        while events := wait.select(15):
            for key, _ in events:
                if key.fileobj is sys.stdin:
                    sys.exit(0)
                client, _ = server.accept()
                with client:
                    client.settimeout(15)
                    if client.recv(1):
                        client.sendall(b'{"exit":23,"route":"git"}\n')
                        sys.exit("gitc sent bytes to a listener owned by another UID")
    sys.exit("timed out waiting for gitc")
"#;
    let mut server = sudo("python3")
        .args(["-c", script])
        .arg(&harness.socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "ready");

    let args = ["rev-parse", "HEAD"];
    let forced = harness.gitc(&args).output().unwrap();
    assert_eq!(forced.status.code(), Some(255), "{forced:?}");
    assert_eq!(forced.stdout, b"");
    assert!(String::from_utf8_lossy(&forced.stderr).contains("peer UID"));

    // Leave the request eligible once the normal daemon route handles rev-parse.
    let command = |program: &str| {
        let mut command = harness.repo.command(program);
        command
            .env("HOME", harness.socket.parent().unwrap())
            .env("XDG_CONFIG_HOME", harness.socket.parent().unwrap())
            .env_remove("GIT_CONFIG_GLOBAL")
            .env_remove("GIT_CONFIG_SYSTEM")
            .env("GITC_FORCE_DAEMON", "0")
            .env("GITD_SOCKET", &harness.socket)
            .args(args);
        command
    };
    let git = command("git").output().unwrap();
    let normal = command(env!("CARGO_BIN_EXE_gitc")).output().unwrap();
    assert_git_eq("gitc", harness.name, &args, &git, &normal);
    assert!(server.wait().unwrap().success());
}

/// A stand-in daemon answers each connection with `response` and hangs up.
/// Returns git's result for `git log`, `gitc`'s, and how many requests the
/// stand-in received.
#[cfg(unix)]
fn gitc_against(name: &'static str, response: &[u8], forced: bool) -> (Output, Output, usize) {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::process::Stdio;

    let harness = Harness::new(name);
    let args = ["log", "-n", "1", "--format=%H"];
    let listener = UnixListener::bind(&harness.socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut gitc = harness.gitc(&args);
    gitc.env("GITC_FORCE_DAEMON", if forced { "1" } else { "0" })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut gitc = gitc.spawn().unwrap();
    let mut requests = 0;
    let mut serve = |conn: UnixStream| {
        conn.set_nonblocking(false).unwrap();
        let mut line = String::new();
        BufReader::new(&conn).read_line(&mut line).unwrap();
        requests += usize::from(line.ends_with('\n'));
        (&conn).write_all(response).unwrap();
    };
    while gitc.try_wait().unwrap().is_none() {
        match listener.accept() {
            Ok((conn, _)) => serve(conn),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(2)),
        }
    }
    let git = harness.repo.git(&args).unwrap();
    (git, gitc.wait_with_output().unwrap(), requests)
}

#[cfg(unix)]
#[test]
fn a_lost_response_falls_back_only_before_output_and_outside_forced_mode() {
    let partial = b"{\"stream\":\"stdout\",\"len\":8}\npartial\n{\"exit\":";
    let cut_body = b"{\"stream\":\"stdout\",\"len\":8}\npart";
    let cut_exit = b"{\"exit\":0,\"route\":\"native\"}";
    let cases = [
        ("no-answer", &b""[..], false, None),
        ("cut-data", cut_body, false, None),
        ("cut-exit", cut_exit, false, None),
        ("partial", partial, false, Some(&b"partial\n"[..])),
        ("forced", b"", true, Some(&b""[..])),
    ];
    for (name, response, forced, failed_output) in cases {
        let (git, gitc, requests) = gitc_against(name, response, forced);
        assert_eq!(requests, 1, "{name}");
        if let Some(stdout) = failed_output {
            assert_eq!(gitc.status.code(), Some(255), "{name}");
            assert_eq!(gitc.stdout, stdout, "{name}");
        } else {
            assert_git_eq(
                "gitc",
                name,
                &["log", "-n", "1", "--format=%H"],
                &git,
                &gitc,
            );
        }
    }
}

/// A daemon of another protocol version refuses before it runs anything, so
/// `gitc` runs git itself. `{"fallback":true}` is handled the same way.
#[cfg(unix)]
#[test]
fn a_refusal_hands_the_command_to_real_git() {
    let refusal = b"{\"error\":\"unsupported-version\",\"message\":\"\"}\n";
    for (name, response) in [
        ("refuse", &refusal[..]),
        ("fallback", b"{\"fallback\":true}\n"),
    ] {
        let (git, gitc, requests) = gitc_against(name, response, true);
        assert_git_eq(
            "gitc",
            name,
            &["log", "-n", "1", "--format=%H"],
            &git,
            &gitc,
        );
        assert_eq!(requests, 1, "{name}");
    }
}
