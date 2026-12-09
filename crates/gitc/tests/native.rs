//! The calls the daemon answers in-process, against the real git.
//!
//! For every fixture and every argument line: `gitc`'s output is git's, and
//! the daemon's own answer is either the native one with git's exact bytes
//! or a fallback, as the table expects. To cover a case, add a line.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use gitd_proto::client::{self, Outcome};
use gitd_proto::env;
use gitd_proto::frame::Route;
use gitd_proto::request::Request;
use gitd_proto::socket;
use testkit::{Fixture, Repo, assert_git_eq};

/// What the daemon does with a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Native,
    Fallback,
}
use Expect::{Fallback, Native};

/// Argument lines, and whether they are `rev-parse HEAD`, a `log` form, or
/// not a form at all.
#[derive(Clone, Copy)]
enum Kind {
    RevParse,
    Log,
    Other,
}

const ARGS: &[(Kind, &[&str])] = &[
    (Kind::RevParse, &["rev-parse", "HEAD"]),
    (Kind::Log, &["log", "-n", "3", "--format=%H"]),
    (Kind::Log, &["log", "-n", "100", "--format=%H"]),
    (Kind::Log, &["log", "-n", "0", "--format=%H"]),
    (Kind::Log, &["log", "-n1", "--format=%H"]),
    (Kind::Log, &["log", "-2", "--format=%H"]),
    (Kind::Log, &["log", "--max-count=2", "--format=%H"]),
    (Kind::Log, &["log", "--max-count", "2", "--format=%H"]),
    (Kind::Log, &["log", "--format=%H", "-n", "4"]),
    (Kind::Log, &["log", "-n", "5", "--format=tformat:%H"]),
    (Kind::Log, &["log", "-n", "5", "--pretty=%H"]),
    (Kind::Log, &["log", "-n", "5", "--pretty=tformat:%H"]),
    (Kind::Log, &["log", "-n", "5", "--format=format:%H"]),
    (Kind::Log, &["log", "-n", "5", "--pretty=format:%H"]),
    // Not forms. git also accepts these; the daemon hands them back.
    (Kind::Other, &["rev-parse", "--verify", "HEAD"]),
    (Kind::Other, &["log", "-n", "3", "--format=%h"]),
    (Kind::Other, &["log", "-n", "-1", "--format=%H"]),
    (Kind::Other, &["log", "-n", " 1", "--format=%H"]),
];

/// Every fixture, and what the daemon does with `rev-parse HEAD` and with
/// the `log` forms there.
const FIXTURES: &[(Fixture, Expect, Expect)] = &[
    (Fixture::Clean, Native, Native),
    (Fixture::Modified, Native, Native),
    (Fixture::Staged, Native, Native),
    (Fixture::Untracked, Native, Native),
    (Fixture::Deleted, Native, Native),
    (Fixture::Renamed, Native, Native),
    (Fixture::DetachedHead, Native, Native),
    (Fixture::AheadBehind, Native, Native),
    (Fixture::MergeConflict, Native, Native),
    (Fixture::SpecialPaths, Native, Native),
    (Fixture::SubmoduleClean, Native, Native),
    (Fixture::SubmoduleModified, Native, Native),
    (Fixture::SparseIndex, Native, Native),
    (Fixture::Merges, Native, Native),
    (Fixture::PackedRefs, Native, Native),
    (Fixture::LinkedWorktree, Native, Native),
    // HEAD has no commit: git fails with a message.
    (Fixture::Unborn, Fallback, Fallback),
    // gix cannot read reftable.
    (Fixture::Reftable, Fallback, Fallback),
    // git warns on stderr that HEAD is ambiguous.
    (Fixture::AmbiguousHead, Fallback, Fallback),
    // HEAD is HEAD, but log sees a different history.
    (Fixture::Shallow, Native, Fallback),
    (Fixture::Replaced, Native, Fallback),
];

/// How long the daemons started here linger after their last request.
const IDLE_MS: &str = "5000";

/// A fixture with a socket of its own, so that its daemon is started by a
/// `gitc` with this fixture's environment.
struct Harness {
    name: String,
    repo: Repo,
    socket: PathBuf,
    _socket_dir: tempfile::TempDir,
}

impl Harness {
    fn new(fixture: Fixture) -> Self {
        let name = format!("{fixture:?}");
        let socket_dir = tempfile::tempdir().unwrap();
        // Tests run at once and may use the same fixture, so the pipe name
        // takes the unique name of this harness's directory.
        let socket = if cfg!(windows) {
            let unique = socket_dir.path().file_name().unwrap().to_str().unwrap();
            PathBuf::from(format!(r"\\.\pipe\gitc-native-{unique}"))
        } else {
            socket_dir.path().join("gitd.sock")
        };
        let repo = Repo::new(fixture).unwrap();
        Self {
            name,
            repo,
            socket,
            _socket_dir: socket_dir,
        }
    }

    /// `program` with git's test environment and this harness's socket.
    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = self.repo.command(program);
        command.env("GITD_SOCKET", &self.socket);
        command.env("GITD_IDLE_MS", IDLE_MS);
        command
    }

    /// `gitc` as a caller would run it: no switches.
    fn gitc(&self, args: &[&str]) -> Output {
        let mut gitc = self.command(env!("CARGO_BIN_EXE_gitc"));
        gitc.arg("--no-pager").args(args).output().unwrap()
    }

    /// The request a caller with git's test environment sends.
    fn request(&self, args: &[&str]) -> Request {
        let all = std::iter::once("--no-pager").chain(args.iter().copied());
        Request {
            cwd: self.repo.path().to_str().unwrap().to_owned(),
            argv: all.map(str::to_owned).collect(),
            env: env::compared(environment(&self.repo.command("git"))),
        }
    }

    /// Asks the running daemon directly and checks its answer against git.
    fn assert_daemon(&self, args: &[&str], expect: Expect, git: &Output) {
        let conn = socket::connect(&self.socket).unwrap();
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let request = self.request(args);
        let mut from_daemon = BufReader::new(&conn);
        let outcome = client::exchange(
            &mut &conn,
            &mut from_daemon,
            &request,
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        let what = format!("{} git {args:?}", self.name);
        match expect {
            Native => {
                let (code, route) = (0, Route::Native);
                assert_eq!(outcome, Outcome::Exit { code, route }, "{what}");
                let native = Output {
                    status: git.status,
                    stdout,
                    stderr,
                };
                assert_git_eq(&self.name, args, git, &native);
            }
            Fallback => assert_eq!(outcome, Outcome::Fallback, "{what}"),
        }
    }
}

/// The environment `command` will run with.
fn environment(command: &Command) -> Vec<(OsString, OsString)> {
    let mut vars: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => vars.insert(name.to_owned(), value.to_owned()),
            None => vars.remove(name),
        };
    }
    vars.into_iter().collect()
}

#[test]
fn forms_match_git_in_every_fixture() {
    for &(fixture, rev_parse, log) in FIXTURES {
        if let Some(reason) = fixture.skip_reason() {
            let mut stderr = std::io::stderr().lock();
            writeln!(stderr, "skipping {fixture:?}: {reason}").unwrap();
            continue;
        }
        let harness = Harness::new(fixture);
        for &(kind, args) in ARGS {
            let git = harness.repo.git(args).unwrap();
            assert_git_eq(&harness.name, args, &git, &harness.gitc(args));
            let expect = match kind {
                Kind::RevParse => rev_parse,
                Kind::Log => log,
                Kind::Other => Fallback,
            };
            // The first `gitc` call above started the daemon.
            harness.assert_daemon(args, expect, &git);
        }
    }
}

/// The daemon reads the repository afresh for every request.
#[test]
fn a_commit_by_git_shows_at_once() {
    let harness = Harness::new(Fixture::Clean);
    let forms: [&[&str]; 2] = [&["rev-parse", "HEAD"], &["log", "-n", "5", "--format=%H"]];
    let before = harness.repo.git(forms[0]).unwrap();
    for _ in 0..2 {
        let commit = ["commit", "--allow-empty", "--no-gpg-sign", "-qm", "next"];
        assert!(harness.repo.git(&commit).unwrap().status.success());
        for args in forms {
            let git = harness.repo.git(args).unwrap();
            assert_git_eq(&harness.name, args, &git, &harness.gitc(args));
            harness.assert_daemon(args, Native, &git);
        }
    }
    let after = harness.repo.git(forms[0]).unwrap();
    assert_ne!(before.stdout, after.stdout);
}

/// The helper answers in-process through the same function as the socket.
#[test]
fn the_stdio_helper_answers_in_process() {
    let harness = Harness::new(Fixture::Merges);
    let args = ["log", "-n", "10", "--format=%H"];
    let mut helper = harness.command(gitd());
    helper
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut helper = helper.spawn().unwrap();
    let mut stdin = helper.stdin.take().unwrap();
    let mut from_helper = BufReader::new(helper.stdout.take().unwrap());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let request = harness.request(&args);
    let outcome = client::exchange(
        &mut stdin,
        &mut from_helper,
        &request,
        &mut stdout,
        &mut stderr,
    );
    let (code, route) = (0, Route::Native);
    assert_eq!(outcome.unwrap(), Outcome::Exit { code, route });
    drop(stdin);
    assert!(helper.wait().unwrap().success());
    let git = harness.repo.git(&args).unwrap();
    let native = Output {
        status: git.status,
        stdout,
        stderr,
    };
    assert_git_eq(&harness.name, &args, &git, &native);
}

/// `gitd repeat` answers in-process without a transport and prints what
/// git prints.
#[test]
fn repeat_runs_the_same_answer_in_process() {
    let harness = Harness::new(Fixture::Merges);
    let args = ["log", "-n", "3", "--format=%H"];
    let mut repeat = harness.command(gitd());
    let repeated = repeat.arg("repeat").arg("5").args(args).output().unwrap();
    let git = harness.repo.git(&args).unwrap();
    assert!(repeated.status.success(), "{repeated:?}");
    assert_eq!(repeated.stdout, git.stdout);
    let timing = String::from_utf8(repeated.stderr).unwrap();
    assert!(
        timing.starts_with("{\"calls\":5,\"native\":5,\"elapsed_ns\":"),
        "{timing}"
    );

    // A call that is not answered in-process is reported as a failure.
    let mut repeat = harness.command(gitd());
    let repeated = repeat.args(["repeat", "2", "status"]).output().unwrap();
    assert!(!repeated.status.success());
    assert_eq!(repeated.stdout, b"");
}

/// The `gitd` next to `gitc`; `cargo test --workspace` builds both.
fn gitd() -> PathBuf {
    let client = Path::new(env!("CARGO_BIN_EXE_gitc"));
    let daemon = client.with_file_name(format!("gitd{}", std::env::consts::EXE_SUFFIX));
    assert!(
        daemon.exists(),
        "{} is missing: build the gitd crate",
        daemon.display()
    );
    daemon
}
