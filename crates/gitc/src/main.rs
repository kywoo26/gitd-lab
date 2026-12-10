//! `gitc <git arguments...>`: a thin stand-in for `git`.
//!
//! What the daemon answers in-process goes to the daemon. Everything else
//! becomes the real git right here, because a detour through the daemon would
//! cost a second process.

mod git;

use std::ffi::OsString;
use std::io::{self, BufReader, IsTerminal as _, Write as _};

use gitd_proto::client::{self, Outcome};
use gitd_proto::policy::{self, Plan};
use gitd_proto::request::Request;
use gitd_proto::{launch, socket};

/// Exit code for failures of `gitc` itself.
const EXIT_FAILURE: i32 = 255;

fn main() {
    let code = run().unwrap_or_else(|error| {
        let _ = writeln!(io::stderr().lock(), "gitc: {error}");
        EXIT_FAILURE
    });
    std::process::exit(code);
}

fn run() -> io::Result<i32> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some((request, plan)) = daemon_request(&args) else {
        return git::run(&args);
    };
    let conn = match launch::connect_or_start(&socket::path()?) {
        Ok(conn) => conn,
        Err(error) if plan == Plan::DaemonOrFail => return Err(error),
        Err(_) => return git::run(&args),
    };
    run_connected(&args, &request, plan, &conn)
}

fn run_connected(
    args: &[OsString],
    request: &Request,
    plan: Plan,
    conn: &socket::Conn,
) -> io::Result<i32> {
    let (mut stdout, mut stderr) = (io::stdout().lock(), io::stderr().lock());
    let mut from_daemon = BufReader::new(conn);
    match client::exchange(
        &mut &*conn,
        &mut from_daemon,
        request,
        &mut stdout,
        &mut stderr,
    )? {
        Outcome::Exit { code, .. } => Ok(code),
        Outcome::Unsent if plan == Plan::DaemonOrFail => Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "connection to gitd closed before sending the request",
        )),
        Outcome::Unsent | Outcome::Fallback | Outcome::Refused(_) => git::run(args),
    }
}

/// The request for the daemon, or `None` if this call is for the real git.
fn daemon_request(raw: &[OsString]) -> Option<(Request, Plan)> {
    // A request is JSON, so arguments and paths that are not Unicode stay
    // with git.
    let argv = raw.iter().map(|arg| arg.to_str().map(str::to_owned));
    let argv = argv.collect::<Option<Vec<_>>>()?;
    let lossy = |text: OsString| text.to_string_lossy().into_owned();
    let env = std::env::vars_os().map(|(key, value)| (lossy(key), lossy(value)));
    let plan = policy::plan(&argv, env);
    if plan == Plan::Git {
        return None;
    }
    // The daemon answers in-process only for a caller whose environment is
    // the same as its own. Output to a terminal may go through git's pager,
    // which only git starts.
    let env = gitd_proto::env::compared(std::env::vars_os());
    if plan == Plan::Daemon && (env.is_none() || io::stdout().is_terminal()) {
        return None;
    }
    let cwd = std::env::current_dir().ok()?.into_os_string();
    let cwd = cwd.into_string().ok()?;
    Some((Request { cwd, argv, env }, plan))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::process::Command;

    #[test]
    fn gitc_runs_git_if_the_connection_closes_before_the_first_write() {
        // Run the connected path in a subprocess because Unix fallback execs git.
        const RUN_CONNECTED: &str = "GITC_TEST_RUN_CLOSED_CONNECTION";
        if std::env::var_os(RUN_CONNECTED).is_some() {
            let (conn, daemon) = UnixStream::pair().unwrap();
            drop(daemon);
            let request = Request {
                cwd: std::env::current_dir()
                    .unwrap()
                    .into_os_string()
                    .into_string()
                    .unwrap(),
                argv: vec!["--version".to_owned()],
                env: None,
            };
            let args = [OsString::from("--version")];
            assert!(run_connected(&args, &request, Plan::DaemonOrFail, &conn).is_err());
            let _ = run_connected(&args, &request, Plan::Daemon, &conn);
            std::process::exit(255);
        }

        let git = Command::new("git").arg("--version").output().unwrap();
        assert!(git.status.success() && !git.stdout.is_empty());
        let fallback = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::gitc_runs_git_if_the_connection_closes_before_the_first_write",
                "--nocapture",
            ])
            .env(RUN_CONNECTED, "1")
            .output()
            .unwrap();
        assert!(fallback.status.success(), "{fallback:?}");
        assert!(fallback.stdout.ends_with(&git.stdout), "{fallback:?}");
        assert_eq!(fallback.stderr, git.stderr);
    }
}
