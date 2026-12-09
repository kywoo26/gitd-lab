//! `gitc` through the daemon has to be indistinguishable from the real git:
//! same stdout, same stderr, same exit code.
//!
//! Every test uses its own socket, so `gitc` starts a daemon of its own. That
//! daemon is the `gitd` next to `gitc`; `cargo test --workspace` builds both.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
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
        assert_eq!(gitc.status.code(), git.status.code(), "exit code");
        for (name, ours, theirs) in [
            ("stdout", &gitc.stdout, &git.stdout),
            ("stderr", &gitc.stderr, &git.stderr),
        ] {
            let sizes = (ours.len(), theirs.len());
            assert!(ours == theirs, "{name} differs (gitc, git) = {sizes:?}");
        }
        git
    }
}

#[test]
fn successful_command_matches_git() {
    let git = Fixture::new("ok").assert_same(&["log", "--format=%H %s"]);
    assert_eq!(git.status.code(), Some(0));
    assert!(git.stdout.ends_with(b" one\n"));
}

#[test]
fn failing_command_matches_git() {
    let git = Fixture::new("fail").assert_same(&["rev-parse", "--verify", "no-such-ref"]);
    assert_eq!(git.status.code(), Some(128));
    assert!(git.stderr.starts_with(b"fatal:"));
}

#[test]
fn output_over_one_mebibyte_matches_git() {
    let git = Fixture::new("big").assert_same(&["show", "HEAD:big.txt"]);
    assert!(git.stdout.len() > 1 << 20);
}

/// The shell alias fills stderr before it writes to stdout. A daemon that
/// drained one pipe after the other would never get past this.
#[test]
fn large_stderr_and_stdout_match_git() {
    let alias = "alias.noisy=!cat big.txt >&2; cat big.txt";
    let git = Fixture::new("noisy").assert_same(&["-c", alias, "noisy"]);
    assert!(git.stderr.len() > 1 << 20 && git.stdout.len() > 1 << 20);
}

#[test]
fn starts_the_daemon_when_none_is_running() {
    let fixture = Fixture::new("start");
    assert!(gitd::socket::connect(&fixture.socket).is_err());
    // `output()` reads until every holder of the pipes has closed them, so it
    // returns while the daemon is up only if the daemon did not inherit them.
    fixture.assert_same(&["status", "--porcelain=v2", "--branch"]);
    assert!(gitd::socket::connect(&fixture.socket).is_ok());
}
