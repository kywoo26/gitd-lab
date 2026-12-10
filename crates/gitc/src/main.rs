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
    let trace = std::env::var_os("GITC_PROBE_ROUTE").is_some_and(|value| value == "1");
    let Some((request, plan)) = daemon_request(&args) else {
        report_route(trace, "git");
        return git::run(&args);
    };
    let conn = match launch::connect_or_start(&socket::path()?) {
        Ok(conn) => conn,
        Err(error) if plan == Plan::DaemonOrFail => return Err(error),
        Err(_) => {
            report_route(trace, "fallback");
            return git::run(&args);
        }
    };

    let answer = client::exchange(
        &mut &conn,
        &mut BufReader::new(&conn),
        &request,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    );
    drop(conn);
    match answer {
        Ok(Outcome::Exit { code, route }) => {
            let route = match route {
                gitd_proto::frame::Route::Native => "native",
                gitd_proto::frame::Route::Git => "daemon git",
            };
            report_route(trace, route);
            return Ok(code);
        }
        Ok(Outcome::Fallback | Outcome::Refused(_)) => {}
        Err(failure) if failure.can_fallback && plan == Plan::Daemon => {}
        Err(failure) => return Err(failure.error),
    }
    report_route(trace, "fallback");
    git::run(&args)
}

fn report_route(enabled: bool, route: &str) {
    if enabled {
        let _ = writeln!(io::stderr().lock(), "gitc-probe: {route}");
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
