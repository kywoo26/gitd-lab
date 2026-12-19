//! A repository with a daemon of its own, for comparing what the daemon
//! answers in-process with what git prints.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use gitd_proto::client::Outcome;
use gitd_proto::env;
use gitd_proto::frame::Route;
use gitd_proto::request::Request;
use gitd_proto::socket;
use testkit::{Fixture, Repo, assert_git_eq};

mod exchange;
pub(crate) use exchange::Exchange;

/// What the daemon does with a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expect {
    Native,
    Fallback,
}

/// How long the daemons started here linger after their last request.
const IDLE_MS: &str = "5000";

/// A fixture with a socket of its own. Callers run in `cwd` with the
/// fixture's environment and `env` on top.
pub(crate) struct Harness {
    pub(crate) name: String,
    /// A state transition within the same fixture, also while a probe borrows it.
    pub(crate) case: RefCell<String>,
    pub(crate) repo: Repo,
    pub(crate) cwd: PathBuf,
    /// Extra variables for each caller and for the daemon at first launch.
    pub(crate) env: Vec<(String, String)>,
    socket: PathBuf,
    _socket_dir: tempfile::TempDir,
    daemon: RefCell<Daemon>,
}

#[derive(Default)]
struct Daemon {
    // Some tests change the caller's environment after starting the daemon.
    // Reuse the first launch's environment even after an idle exit.
    command: Option<Command>,
    child: Option<Child>,
}

impl Daemon {
    fn reap_if_exited(&mut self, started_here: bool) -> bool {
        let Some(child) = &mut self.child else {
            return false;
        };
        let Some(status) = child.try_wait().unwrap() else {
            return false;
        };
        assert!(
            !started_here,
            "gitd exited before the first connection: {status}"
        );
        assert!(status.success(), "gitd exited abnormally: {status}");
        self.child = None;
        true
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(daemon) = self.daemon_child() {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
    }
}

impl Harness {
    pub(crate) fn new(fixture: Fixture) -> Self {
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
            name: format!("{fixture:?}"),
            case: RefCell::default(),
            cwd: repo.path().to_owned(),
            repo,
            env: Vec::new(),
            socket,
            _socket_dir: socket_dir,
            daemon: RefCell::default(),
        }
    }

    pub(crate) fn context(&self) -> impl std::fmt::Debug {
        let cwd = self.cwd.strip_prefix(self.repo.path()).unwrap_or(&self.cwd);
        (cwd, &self.env, self.case.borrow())
    }

    /// `program` in `cwd` with this harness's environment and socket.
    pub(crate) fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = self.repo.command(program);
        command.current_dir(&self.cwd);
        command.env("GITD_SOCKET", &self.socket);
        command.env("GITD_IDLE_MS", IDLE_MS);
        for (name, value) in &self.env {
            command.env(name, value);
        }
        command
    }

    pub(crate) fn git(&self, args: &[&str]) -> Output {
        let mut git = self.command("git");
        git.arg("--no-pager").args(args).output().unwrap()
    }

    /// `gitc` as a caller would run it: no switches.
    pub(crate) fn gitc(&self, args: &[&str]) -> Output {
        let mut gitc = self.command(env!("CARGO_BIN_EXE_gitc"));
        gitc.arg("--no-pager").args(args).output().unwrap()
    }

    /// The request this harness's caller sends.
    pub(crate) fn request(&self, args: &[&str]) -> Request {
        let all = std::iter::once("--no-pager").chain(args.iter().copied());
        Request {
            cwd: self.cwd.to_str().unwrap().to_owned(),
            argv: all.map(str::to_owned).collect(),
            env: env::compared(environment(&self.command("git"))),
        }
    }

    /// git and `gitc` print the same, and the daemon, asked directly, gives
    /// git's bytes and exit code in-process or hands the call back, as
    /// `expect` says.
    pub(crate) fn assert(&self, args: &[&str], expect: Expect) {
        let git = self.git(args);
        self.assert_route(args, expect, Some(git));
    }

    /// Check the route before the Git oracle can refresh an index.
    pub(crate) fn assert_route(&self, args: &[&str], expect: Expect, oracle: Option<Output>) {
        let conn = self.connect();
        self.assert_connected(conn, args, expect, oracle);
    }

    pub(crate) fn assert_connected(
        &self,
        conn: socket::Conn,
        args: &[&str],
        expect: Expect,
        oracle: Option<Output>,
    ) {
        let Exchange {
            outcome,
            stdout,
            stderr,
            ..
        } = self.exchange(conn, &self.request(args));
        let outcome = outcome.unwrap();
        let git = oracle.unwrap_or_else(|| self.git(args));
        assert_git_eq(
            ("gitc", expect, self.context()),
            &self.name,
            args,
            &git,
            &self.gitc(args),
        );
        let what = format!("{} git {args:?}", self.name);
        match expect {
            Expect::Native => {
                let (code, route) = (git.status.code().unwrap(), Route::Native);
                assert_eq!(outcome, Outcome::Exit { code, route }, "{what}");
                let native = Output {
                    status: git.status,
                    stdout,
                    stderr,
                };
                assert_git_eq(("socket", self.context()), &self.name, args, &git, &native);
            }
            Expect::Fallback => {
                assert_eq!(outcome, Outcome::Fallback, "{what}");
                assert!(
                    stdout.is_empty() && stderr.is_empty(),
                    "{what}: output before fallback"
                );
            }
        }
    }
}

impl Harness {
    /// Only the child started by this harness, never one started by `gitc`.
    pub(crate) fn daemon_child(&mut self) -> Option<&mut Child> {
        self.daemon.get_mut().child.as_mut()
    }

    /// Use an existing listener first. Start at most one child per connection
    /// attempt, including when our previous daemon has exited normally.
    pub(crate) fn connect(&self) -> socket::Conn {
        let mut daemon = self.daemon.borrow_mut();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut started_here = false;
        loop {
            // The socket can disappear before the idle child's exit is visible.
            daemon.reap_if_exited(started_here);
            match socket::connect(&self.socket) {
                Ok(conn) => return conn,
                Err(error) => assert!(Instant::now() < deadline, "no daemon: {error}"),
            }
            if daemon.child.is_none() {
                let command = daemon.command.get_or_insert_with(|| {
                    let mut command = self.command(gitd());
                    command.stdin(Stdio::null()).stdout(Stdio::null());
                    command
                });
                // The fixture may have moved or removed the first directory.
                daemon.child = Some(command.current_dir(&self.cwd).spawn().unwrap());
                started_here = true;
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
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

/// The `gitd` next to `gitc`; `cargo test --workspace` builds both.
pub(crate) fn gitd() -> PathBuf {
    let client = Path::new(env!("CARGO_BIN_EXE_gitc"));
    let daemon = client.with_file_name(format!("gitd{}", std::env::consts::EXE_SUFFIX));
    assert!(
        daemon.exists(),
        "{} is missing: build the gitd crate",
        daemon.display()
    );
    daemon
}
