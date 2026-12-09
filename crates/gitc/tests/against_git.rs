//! `gitc` through the daemon has to be indistinguishable from the real git:
//! same stdout, same stderr, same exit code.
//!
//! Every test uses its own socket, so `gitc` starts a daemon of its own. That
//! daemon is the `gitd` next to `gitc`; `cargo test --workspace` builds both.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Stdio;
use std::process::{Command, Output};

/// How long the daemons started here linger after their last request.
const IDLE_MS: &str = "5000";

struct Fixture {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Fixture {
    /// A repository with one commit that holds a file larger than 1 MiB.
    fn new(test: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = if cfg!(windows) {
            PathBuf::from(format!(r"\\.\pipe\gitc-{}-{test}", std::process::id()))
        } else {
            dir.path().join("gitd.sock")
        };
        let fixture = Self { dir, socket };
        std::fs::create_dir(fixture.repo()).unwrap();
        std::fs::write(fixture.dir.path().join("gitconfig"), "").unwrap();
        let mut big = String::new();
        for line in 0..150_000 {
            writeln!(big, "line {line}").unwrap();
        }
        std::fs::write(fixture.repo().join("big.txt"), big).unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &["commit", "-qm", "one"],
        ] {
            let done = fixture.git().args(args).output().unwrap();
            assert!(done.status.success(), "git {args:?}: {done:?}");
        }
        fixture
    }

    fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    /// The real git, in the repository, cut off from the machine's git config.
    fn git(&self) -> Command {
        self.command(Path::new("git"))
    }

    /// `gitc` with the same setup, made to go through this fixture's daemon.
    fn gitc(&self) -> Command {
        let gitc = Path::new(env!("CARGO_BIN_EXE_gitc"));
        let daemon = gitc.with_file_name(format!("gitd{}", std::env::consts::EXE_SUFFIX));
        let missing = format!("{} is missing: build the gitd crate", daemon.display());
        assert!(daemon.exists(), "{missing}");
        let mut command = self.command(gitc);
        command.env("GITC_FORCE_DAEMON", "1");
        command.env("GITD_SOCKET", &self.socket);
        command.env("GITD_IDLE_MS", IDLE_MS);
        command
    }

    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command.current_dir(self.repo());
        command.env("GIT_CONFIG_GLOBAL", self.dir.path().join("gitconfig"));
        command.env("GIT_CONFIG_NOSYSTEM", "1");
        for role in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{role}_NAME"), "Test");
            command.env(format!("GIT_{role}_EMAIL"), "test@example.com");
        }
        command
    }

    /// Runs `args` with git and with `gitc`, checks that the results are the
    /// same, and returns git's.
    fn assert_same(&self, args: &[&str]) -> Output {
        let git = self.git().args(args).output().unwrap();
        let gitc = self.gitc().args(args).output().unwrap();
        assert_eq!(gitc.status.code(), git.status.code(), "{args:?}: exit code");
        for (name, ours, theirs) in [
            ("stdout", &gitc.stdout, &git.stdout),
            ("stderr", &gitc.stderr, &git.stderr),
        ] {
            let sizes = (ours.len(), theirs.len());
            assert!(ours == theirs, "{args:?}: {name} differs, sizes {sizes:?}");
        }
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
    let fixture = Fixture::new("cases");
    for &(args, code, stdout, stderr) in CASES {
        let git = fixture.assert_same(args);
        assert_eq!(git.status.code(), Some(code), "{args:?}");
        assert!(git.stdout.len() >= stdout, "{args:?}: stdout is too short");
        assert!(git.stderr.len() >= stderr, "{args:?}: stderr is too short");
    }
}

#[test]
fn starts_the_daemon_when_none_is_running() {
    let fixture = Fixture::new("start");
    assert!(gitd_proto::socket::connect(&fixture.socket).is_err());
    // `output()` reads until every holder of the pipes has closed them, so it
    // returns while the daemon is up only if the daemon did not inherit them.
    fixture.assert_same(&["status", "--porcelain=v2", "--branch"]);
    assert!(gitd_proto::socket::connect(&fixture.socket).is_ok());
}

/// With the off switch nothing may touch the daemon, forced or not.
#[test]
fn disabled_means_real_git_and_no_daemon() {
    let fixture = Fixture::new("off");
    let args = ["log", "--format=%s"];
    let git = fixture.git().args(args).output().unwrap();
    let gitc = fixture
        .gitc()
        .env("GITD_DISABLE", "1")
        .args(args)
        .output()
        .unwrap();
    assert_eq!((gitc.status.code(), &gitc.stdout), (Some(0), &git.stdout));
    assert!(gitd_proto::socket::connect(&fixture.socket).is_err());
}

/// A stand-in daemon answers each connection with `response` and hangs up.
/// Returns what `gitc log` did and how many requests the stand-in received.
#[cfg(unix)]
fn gitc_against(test: &str, response: &'static [u8]) -> (Output, usize) {
    use std::io::{BufRead as _, BufReader, Write as _};

    let fixture = Fixture::new(test);
    let listener = std::os::unix::net::UnixListener::bind(&fixture.socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut gitc = fixture.gitc();
    gitc.args(["log", "--format=%s"]);
    gitc.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut gitc = gitc.spawn().unwrap();
    let mut requests = 0;
    let mut serve = |conn: std::os::unix::net::UnixStream| {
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
    (gitc.wait_with_output().unwrap(), requests)
}

/// The command may have run, so `gitc` must neither repeat the request nor
/// run git itself.
#[cfg(unix)]
#[test]
fn a_cut_connection_fails_without_a_second_try() {
    let cut = b"{\"stream\":\"stdout\",\"len\":8}\npartial\n";
    let (gitc, requests) = gitc_against("cut", cut);
    assert_eq!(gitc.status.code(), Some(255));
    assert_eq!(gitc.stdout, b"partial\n");
    assert_eq!(requests, 1);
}

/// A daemon of another protocol version refuses before it runs anything, so
/// `gitc` runs git itself. `{"fallback":true}` is handled the same way.
#[cfg(unix)]
#[test]
fn a_refusal_hands_the_command_to_real_git() {
    let refusal = b"{\"error\":\"unsupported-version\",\"message\":\"\"}\n";
    for (test, response) in [
        ("refuse", &refusal[..]),
        ("fallback", b"{\"fallback\":true}\n"),
    ] {
        let (gitc, requests) = gitc_against(test, response);
        assert_eq!((gitc.status.code(), requests), (Some(0), 1), "{test}");
        assert_eq!(gitc.stdout, b"one\n", "{test}");
    }
}
